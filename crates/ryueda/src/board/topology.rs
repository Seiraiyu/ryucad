//! Routing topology (ryueda 16.F, design 1360 phase 10): the order a net's
//! pads are visited in, and whether its routed copper keeps to its
//! `topology` rule's kind — a daisy chain, one driven from its middle, a
//! star, a fly-by ending in its terminator, or the shortest tree.
//!
//! The order is the rule's `schedule` (pad references) when given;
//! otherwise the net's one driver (a pin of type output, bidirectional or
//! power_out) first, then its loads by their routed distance from it. A
//! net with no single driver and no schedule isn't judged, and the check
//! says so in its notes. A net is judged once its pads all meet through
//! its tracks and vias (`length::graph_of`), on that graph: each pad's
//! place on the main path is where its branch leaves it.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

use serde::{Deserialize, Serialize};
use serde_json::json;

use super::drc::{Finding, finding};
use super::length::{NetGraph, graph_of};
use super::rules::Rules;
use super::shapes::BoardShapes;
use super::stackup::Stackup;
use crate::error::Code;
use crate::fault::Severity;

/// A topology's kind (ryueda 16.F).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Shortest,
    DaisyChain,
    DaisyMidDriven,
    Star,
    FlyBy,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Shortest => "shortest",
            Kind::DaisyChain => "daisy_chain",
            Kind::DaisyMidDriven => "daisy_mid_driven",
            Kind::Star => "star",
            Kind::FlyBy => "fly_by",
        }
    }
}

/// A net's topology: its kind and, optionally, its pads' order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TopologyRule {
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Vec<String>>,
}

/// What the schematic says of a board's pads (ryueda 16.F), by their
/// references (`<board>:REF/PAD`): which drive their net, and which are
/// a resistor's (a fly-by's terminator).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Roles {
    pub drivers: BTreeSet<String>,
    pub terminators: BTreeSet<String>,
}

/// The [`Roles`] of `board`'s pads from its design's netlist.
pub fn roles(p: &crate::project::Project, nl: &crate::netlist::Netlist, board: &str) -> Roles {
    use crate::symbol::PinType;
    let mut r = Roles::default();
    for o in &nl.occurrences {
        let Some(refdes) = &o.refdes else { continue };
        let resistor = crate::erc::placed_libcomp(p, &o.of)
            .and_then(|l| l.item.as_ref().ok())
            .is_some_and(|lc| lc.category().0 == crate::libcomp::Category::Resistor);
        for pin in &o.pins {
            let drives = matches!(
                pin.ty,
                Some(PinType::Output | PinType::Bidirectional | PinType::PowerOut)
            );
            for pad in &pin.pads {
                let reference = format!("{board}:{refdes}/{pad}");
                if drives {
                    r.drivers.insert(reference.clone());
                }
                if resistor {
                    r.terminators.insert(reference);
                }
            }
        }
    }
    r
}

/// A net's graph read for its order: adjacency, and its pads' nodes and
/// references.
struct Net<'a> {
    adj: Vec<Vec<(usize, f64)>>,
    pads: Vec<(usize, &'a str)>,
}

impl<'a> Net<'a> {
    fn of(g: &NetGraph, s: &'a BoardShapes) -> Net<'a> {
        let mut adj = vec![Vec::new(); g.g.len()];
        for (&(a, b), (_, len)) in &g.links {
            adj[a].push((b, *len));
            adj[b].push((a, *len));
        }
        let pads = g
            .pads
            .iter()
            .map(|&(node, i)| (node, s.pads[i].reference.as_str()))
            .collect();
        Net { adj, pads }
    }

    /// Shortest distances from `src` and each node's predecessor, ties
    /// broken by node index (the same everywhere).
    fn from(&self, src: usize) -> (Vec<Option<f64>>, Vec<Option<usize>>) {
        let n = self.adj.len();
        let mut dist: Vec<Option<f64>> = vec![None; n];
        let mut pred = vec![None; n];
        let mut heap = BinaryHeap::new();
        dist[src] = Some(0.0);
        heap.push(Reverse((Ord(0.0), src)));
        while let Some(Reverse((Ord(d), u))) = heap.pop() {
            if dist[u].is_some_and(|x| d > x) {
                continue;
            }
            for &(v, w) in &self.adj[u] {
                let nd = d + w;
                if dist[v].is_none_or(|x| nd < x) {
                    dist[v] = Some(nd);
                    pred[v] = Some(u);
                    heap.push(Reverse((Ord(nd), v)));
                }
            }
        }
        (dist, pred)
    }
}

/// An f64 ordered totally, for the heap.
#[derive(Clone, Copy, PartialEq)]
struct Ord(f64);
impl Eq for Ord {}
impl PartialOrd for Ord {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(std::cmp::Ord::cmp(self, o))
    }
}
impl std::cmp::Ord for Ord {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0)
    }
}

/// The nodes from `src` to `dst` along `pred`.
fn path(pred: &[Option<usize>], src: usize, dst: usize) -> Vec<usize> {
    let mut out = vec![dst];
    let mut at = dst;
    while at != src {
        match pred[at] {
            Some(p) => {
                out.push(p);
                at = p;
            }
            None => return Vec::new(),
        }
    }
    out.reverse();
    out
}

/// Why a net with a topology isn't judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unjudged {
    /// No schedule, and not exactly one driving pin among its pads.
    NoDriver(usize),
}

/// A net's order: pad indices into `net.pads`, the first the driver.
fn order(rule: &TopologyRule, net: &Net, roles: &Roles) -> Result<Vec<usize>, Unjudged> {
    if let Some(sched) = &rule.schedule {
        let mut out = Vec::new();
        for want in sched {
            if let Some(i) = net
                .pads
                .iter()
                .position(|(_, r)| *r == want || r.split_once(':').is_some_and(|(_, x)| x == want))
                && !out.contains(&i)
            {
                out.push(i);
            }
        }
        return Ok(out);
    }
    let drivers: Vec<usize> = (0..net.pads.len())
        .filter(|&i| roles.drivers.contains(net.pads[i].1))
        .collect();
    let [d] = drivers.as_slice() else {
        return Err(Unjudged::NoDriver(drivers.len()));
    };
    let (dist, _) = net.from(net.pads[*d].0);
    let mut loads: Vec<(f64, &str, usize)> = (0..net.pads.len())
        .filter(|i| i != d)
        .filter_map(|i| dist[net.pads[i].0].map(|x| (x, net.pads[i].1, i)))
        .collect();
    loads.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(b.1)));
    Ok(std::iter::once(*d)
        .chain(loads.into_iter().map(|x| x.2))
        .collect())
}

/// Each pad's place on the path from `ends.0` to `ends.1`: the distance
/// along it to the node its branch leaves from, and the branch's length.
fn places(net: &Net, ends: (usize, usize)) -> Option<Vec<(f64, f64)>> {
    let (from_a, pred) = net.from(ends.0);
    let main = path(&pred, ends.0, ends.1);
    if main.is_empty() {
        return None;
    }
    let on: BTreeMap<usize, f64> = main
        .iter()
        .map(|&k| (k, from_a[k].unwrap_or(0.0)))
        .collect();
    let mut out = Vec::new();
    for &(node, _) in &net.pads {
        let (d, _) = net.from(node);
        // The main path's node nearest the pad (the first by distance
        // along the path on a tie).
        let best = on
            .iter()
            .filter_map(|(&k, &along)| d[k].map(|x| (x, along)))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)))?;
        out.push((best.1, best.0));
    }
    Some(out)
}

/// How a net breaks its topology: what was wanted and what was found.
#[derive(Clone, Debug, PartialEq)]
pub struct Broken {
    pub expected: Vec<String>,
    pub found: Vec<String>,
    pub why: &'static str,
}

/// Whether `net` keeps `rule` (its pads' order `ord`), on its graph.
fn judge_net(rule: &TopologyRule, net: &Net, ord: &[usize], roles: &Roles) -> Option<Broken> {
    let refs =
        |v: &[usize]| -> Vec<String> { v.iter().map(|&i| net.pads[i].1.to_owned()).collect() };
    if ord.len() < 2 {
        return None;
    }
    match rule.kind {
        Kind::DaisyChain | Kind::FlyBy => {
            let (first, last) = (ord[0], *ord.last().expect("two pads"));
            if rule.kind == Kind::FlyBy && !roles.terminators.contains(net.pads[last].1) {
                return Some(Broken {
                    expected: refs(ord),
                    found: refs(ord),
                    why: "no terminator last",
                });
            }
            let at = places(net, (net.pads[first].0, net.pads[last].0))?;
            // By where each branch leaves the path, then by the branch's
            // length (a pad hanging off another's place comes after it).
            let mut found: Vec<usize> = ord.to_vec();
            found.sort_by(|&a, &b| {
                at[a]
                    .0
                    .total_cmp(&at[b].0)
                    .then(at[a].1.total_cmp(&at[b].1))
                    .then(a.cmp(&b))
            });
            (found != ord).then(|| Broken {
                expected: refs(ord),
                found: refs(&found),
                why: "out of order",
            })
        }
        Kind::DaisyMidDriven => {
            // The chain's ends: the two loads farthest apart.
            let loads = &ord[1..];
            let mut ends: Option<(f64, usize, usize)> = None;
            for (k, &a) in loads.iter().enumerate() {
                let (d, _) = net.from(net.pads[a].0);
                for &b in &loads[k + 1..] {
                    if let Some(x) = d[net.pads[b].0]
                        && ends.is_none_or(|e| x > e.0)
                    {
                        ends = Some((x, a, b));
                    }
                }
            }
            let (_, a, b) = ends?;
            let at = places(net, (net.pads[a].0, net.pads[b].0))?;
            let p = at[ord[0]].0;
            let before = loads.iter().any(|&l| at[l].0 < p);
            let after = loads.iter().any(|&l| at[l].0 > p);
            let mut found: Vec<usize> = ord.to_vec();
            found.sort_by(|&x, &y| at[x].0.total_cmp(&at[y].0).then(x.cmp(&y)));
            (!(before && after)).then(|| Broken {
                expected: refs(ord),
                found: refs(&found),
                why: "driven from an end",
            })
        }
        Kind::Star => {
            let (_, pred) = net.from(net.pads[ord[0]].0);
            let paths: Vec<Vec<usize>> = ord[1..]
                .iter()
                .map(|&l| path(&pred, net.pads[ord[0]].0, net.pads[l].0))
                .collect();
            if paths.iter().any(Vec::is_empty) {
                return None;
            }
            // A load whose path runs through another load's pad hangs
            // off its branch.
            for (k, p) in paths.iter().enumerate() {
                for (j, &other) in ord[1..].iter().enumerate() {
                    // A pad's node and the track vertices it joins.
                    let node = net.pads[other].0;
                    let joined = |x: &usize| {
                        *x == node || net.adj[node].iter().any(|&(y, w)| y == *x && w == 0.0)
                    };
                    if j != k && p.iter().any(joined) {
                        return Some(Broken {
                            expected: refs(ord),
                            found: refs(&[ord[0], other, ord[k + 1]]),
                            why: "two loads on one branch",
                        });
                    }
                }
            }
            // The hub: where the paths from the driver part.
            let mut hub = 0;
            while paths.iter().all(|p| p.len() > hub + 1)
                && paths.iter().all(|p| p[hub + 1] == paths[0][hub + 1])
            {
                hub += 1;
            }
            // Past it, no two loads share an edge.
            let mut seen: BTreeMap<(usize, usize), usize> = BTreeMap::new();
            for (k, p) in paths.iter().enumerate() {
                for w in p[hub..].windows(2) {
                    let e = (w[0].min(w[1]), w[0].max(w[1]));
                    if let Some(&other) = seen.get(&e) {
                        return Some(Broken {
                            expected: refs(ord),
                            found: refs(&[ord[0], ord[other + 1], ord[k + 1]]),
                            why: "two loads on one branch",
                        });
                    }
                    seen.insert(e, k);
                }
            }
            None
        }
        Kind::Shortest => None,
    }
}

/// The shortest topology: the routed copper's length against the pads'
/// Euclidean minimum spanning tree, within [`SHORTEST_MARGIN_PCT`].
pub const SHORTEST_MARGIN_PCT: i64 = 10;

fn shortest(s: &BoardShapes, g: &NetGraph) -> Option<Broken> {
    let pts: Vec<ryu_board::geom::Point> = g.pads.iter().map(|&(_, i)| s.pads[i].at).collect();
    // Prim's tree over the pads, by squared lengths compared exactly.
    let n = pts.len();
    if n < 2 {
        return None;
    }
    let d2 = |a: usize, b: usize| {
        let (dx, dy) = ((pts[a].x - pts[b].x) as i128, (pts[a].y - pts[b].y) as i128);
        dx * dx + dy * dy
    };
    let mut inside = vec![false; n];
    let mut best: Vec<i128> = vec![i128::MAX; n];
    best[0] = 0;
    let mut tree = 0.0;
    for _ in 0..n {
        let u = (0..n)
            .filter(|&i| !inside[i])
            .min_by_key(|&i| (best[i], i))
            .expect("a pad left");
        inside[u] = true;
        tree += ryu_math::sqrt(best[u] as f64);
        for v in 0..n {
            if !inside[v] {
                best[v] = best[v].min(d2(u, v));
            }
        }
    }
    let routed: f64 = g.links.values().map(|(_, l)| *l).sum();
    (routed * 100.0 > tree * (100 + SHORTEST_MARGIN_PCT) as f64).then(|| Broken {
        expected: vec![format!("{}", tree.round() as i64)],
        found: vec![format!("{}", routed.round() as i64)],
        why: "longer than the shortest tree",
    })
}

/// The nets a topology rule names, with the rule and its source.
fn ruled<'a>(s: &'a BoardShapes, rules: &Rules) -> Vec<(&'a str, TopologyRule, String)> {
    let nets: BTreeSet<&str> = s.pads.iter().filter_map(|p| p.net.as_deref()).collect();
    nets.into_iter()
        .filter_map(|net| {
            rules
                .topology_of(&rules.subject_net(Some(net)))
                .map(|(r, src)| (net, r, src))
        })
        .collect()
}

/// `route_topology`: one warning a net that breaks its topology.
pub fn findings(s: &BoardShapes, stackup: &Stackup, board: &str, rules: &Rules) -> Vec<Finding> {
    if !rules.sets(|x| x.topology.is_some()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (net, rule, source) in ruled(s, rules) {
        let g = graph_of(s, stackup, net, false);
        let n = Net::of(&g, s);
        // Judged once its pads all meet through tracks and vias.
        let Some(&(first, _)) = n.pads.first() else {
            continue;
        };
        let (d, _) = n.from(first);
        if n.pads.len() < 2 || n.pads.iter().any(|(k, _)| d[*k].is_none()) {
            continue;
        }
        let ord = match rule.kind {
            Kind::Shortest => None,
            _ => order(&rule, &n, &rules.roles).ok(),
        };
        let broken = match &ord {
            None if rule.kind == Kind::Shortest => shortest(s, &g),
            None => None,
            Some(ord) => judge_net(&rule, &n, ord, &rules.roles),
        };
        // A chain's stubs (Task 11): each pad's branch off the path from
        // its first pad to its last.
        if matches!(rule.kind, Kind::DaisyChain | Kind::FlyBy)
            && let Some(ord) = &ord
            && ord.len() >= 2
            && let Some((max, src)) = rules.stub_max_of(&rules.subject_net(Some(net)))
            && let Some(at) = places(&n, (n.pads[ord[0]].0, n.pads[ord[ord.len() - 1]].0))
        {
            for &i in ord {
                let len = at[i].1;
                if len > max as f64 {
                    let pad = n.pads[i].1;
                    out.push(finding(
                        Code::RouteStub,
                        Severity::Warning,
                        board,
                        vec![pad.to_owned()],
                        format!(
                            "{pad}'s stub off {net}'s chain is {:.3} mm, over the {:.3} mm {src} allows",
                            len / 1e6,
                            max as f64 / 1e6
                        ),
                        json!({
                            "net": net, "pad": pad, "length_nm": len.round() as i64,
                            "max_nm": max, "rule": src, "rule_kind": "stub_max_nm",
                        }),
                    ));
                }
            }
        }
        let Some(b) = broken else { continue };
        let mut refs: Vec<String> = n.pads.iter().map(|(_, r)| (*r).to_owned()).collect();
        refs.sort();
        out.push(finding(
            Code::RouteTopology,
            Severity::Warning,
            board,
            refs,
            format!(
                "{net} isn't a {} ({}): {source} wants {}, routed {}",
                rule.kind.name(),
                b.why,
                b.expected.join(" → "),
                b.found.join(" → ")
            ),
            json!({
                "net": net, "kind": rule.kind.name(), "why": b.why,
                "expected": b.expected, "found": b.found,
                "rule": source, "rule_kind": "topology",
            }),
        ));
    }
    out
}

/// A net's planned order for its ratsnest (ryueda 16.F): its kind and
/// its pads' references in order, the driver first. The schedule when
/// given; otherwise the one driver, then the loads by their straight
/// distance from it (the copper may not join them yet), ties by
/// reference. `None` for a net without a topology rule, a `shortest`
/// one, or one with no single driver and no schedule.
pub fn planned(s: &BoardShapes, rules: &Rules, net: &str) -> Option<(Kind, Vec<String>)> {
    if !rules.sets(|x| x.topology.is_some()) {
        return None;
    }
    let (rule, _) = rules.topology_of(&rules.subject_net(Some(net)))?;
    if rule.kind == Kind::Shortest {
        return None;
    }
    let pads: Vec<&super::shapes::PadInfo> = s
        .pads
        .iter()
        .filter(|p| p.net.as_deref() == Some(net))
        .collect();
    if let Some(sched) = &rule.schedule {
        let mut out: Vec<String> = Vec::new();
        for want in sched {
            if let Some(p) = pads.iter().find(|p| {
                p.reference == *want || p.reference.split_once(':').is_some_and(|(_, x)| x == want)
            }) && !out.contains(&p.reference)
            {
                out.push(p.reference.clone());
            }
        }
        return Some((rule.kind, out));
    }
    let drivers: Vec<&&super::shapes::PadInfo> = pads
        .iter()
        .filter(|p| rules.roles.drivers.contains(&p.reference))
        .collect();
    let [d] = drivers.as_slice() else {
        return None;
    };
    let d2 = |p: &super::shapes::PadInfo| {
        let (dx, dy) = ((p.at.x - d.at.x) as i128, (p.at.y - d.at.y) as i128);
        dx * dx + dy * dy
    };
    let mut loads: Vec<&&super::shapes::PadInfo> =
        pads.iter().filter(|p| p.reference != d.reference).collect();
    loads.sort_by(|a, b| d2(a).cmp(&d2(b)).then(a.reference.cmp(&b.reference)));
    loads.dedup_by(|a, b| a.reference == b.reference);
    Some((
        rule.kind,
        std::iter::once(d.reference.clone())
            .chain(loads.into_iter().map(|p| p.reference.clone()))
            .collect(),
    ))
}

/// The check's notes on nets whose topology can't be judged: no
/// schedule and not exactly one driver (Q2383).
pub fn notes(s: &BoardShapes, rules: &Rules) -> Vec<String> {
    if !rules.sets(|x| x.topology.is_some()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for (net, rule, source) in ruled(s, rules) {
        if rule.schedule.is_some() || rule.kind == Kind::Shortest {
            continue;
        }
        let drivers = s
            .pads
            .iter()
            .filter(|p| p.net.as_deref() == Some(net) && rules.roles.drivers.contains(&p.reference))
            .count();
        if drivers != 1 {
            out.push(format!(
                "{net}'s {} topology ({source}) isn't judged: it has {drivers} driving pins and no schedule; give topology.schedule",
                rule.kind.name()
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::length::tests::{pad_on, shapes, st};
    use crate::board::shapes::TrackInfo;

    const MM: i64 = 1_000_000;

    fn track(id: &str, net: &str, pts: &[(i64, i64)]) -> TrackInfo {
        let t = crate::board::file::Track::straight(
            net.into(),
            CopperLayer::Top,
            200_000,
            pts.iter().map(|p| [p.0, p.1]).collect(),
        );
        TrackInfo {
            id: crate::id::Id::parse(id, "track").unwrap(),
            net: net.into(),
            layer: CopperLayer::Top,
            width_nm: 200_000,
            shape: std::sync::Arc::new(crate::board::shapes::track_shape(&t).unwrap()),
            locked: false,
        }
    }

    fn pad(r: &str, x: i64, y: i64) -> crate::board::shapes::PadInfo {
        pad_on(r, "d", [x, y], true, false)
    }

    fn rules(rule: serde_json::Value, roles: Roles) -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(serde_json::from_value(json!({"defaults": {"topology": rule}})).unwrap()),
            Default::default(),
        );
        r.roles = std::sync::Arc::new(roles);
        r
    }

    fn driver(r: &str) -> Roles {
        Roles {
            drivers: [r.to_owned()].into(),
            terminators: BTreeSet::new(),
        }
    }

    fn run(s: &BoardShapes, r: &Rules) -> Vec<Finding> {
        findings(s, &st(), "b", r)
    }

    /// A chain along y = 0: U1 at 0, R1 at 10, R2 at 20 mm, routed
    /// U1 → R1 → R2; and the same pads routed U1 → R2 → R1 (R1 last).
    fn chain(r1_last: bool) -> BoardShapes {
        let pads = vec![
            pad("b:U1/1", 0, 0),
            pad("b:R1/1", 10 * MM, 0),
            pad("b:R2/1", 20 * MM, 0),
        ];
        let tracks = if r1_last {
            vec![
                track(
                    "t1",
                    "d",
                    &[(0, 0), (0, 5 * MM), (20 * MM, 5 * MM), (20 * MM, 0)],
                ),
                track(
                    "t2",
                    "d",
                    &[
                        (20 * MM, 0),
                        (20 * MM, -5 * MM),
                        (10 * MM, -5 * MM),
                        (10 * MM, 0),
                    ],
                ),
            ]
        } else {
            vec![
                track("t1", "d", &[(0, 0), (10 * MM, 0)]),
                track("t2", "d", &[(10 * MM, 0), (20 * MM, 0)]),
            ]
        };
        shapes(pads, tracks, vec![])
    }

    #[test]
    fn a_daisy_chain_out_of_schedule_order() {
        let r = rules(
            json!({"kind": "daisy_chain", "schedule": ["U1/1", "R1/1", "R2/1"]}),
            Roles::default(),
        );
        assert!(run(&chain(false), &r).is_empty());
        let f = run(&chain(true), &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::RouteTopology);
        assert_eq!(
            f[0].details["expected"],
            json!(["b:U1/1", "b:R1/1", "b:R2/1"])
        );
        assert_eq!(f[0].details["found"], json!(["b:U1/1", "b:R2/1", "b:R1/1"]));
        // Without a schedule, by the driver: the loads by routed distance.
        let r = rules(json!({"kind": "daisy_chain"}), driver("b:U1/1"));
        assert!(
            run(&chain(true), &r).is_empty(),
            "R2 then R1 is the routed order"
        );
    }

    #[test]
    fn a_star_with_two_loads_on_one_branch() {
        // A hub at (10, 0): branches to R1 (10, 10) and R2 (10, -10).
        let pads = vec![
            pad("b:U1/1", 0, 0),
            pad("b:R1/1", 10 * MM, 10 * MM),
            pad("b:R2/1", 10 * MM, -10 * MM),
        ];
        let star = shapes(
            pads.clone(),
            vec![
                track("t1", "d", &[(0, 0), (10 * MM, 0)]),
                track("t2", "d", &[(10 * MM, 0), (10 * MM, 10 * MM)]),
                track("t3", "d", &[(10 * MM, 0), (10 * MM, -10 * MM)]),
            ],
            vec![],
        );
        let r = rules(json!({"kind": "star"}), driver("b:U1/1"));
        assert!(run(&star, &r).is_empty());
        // R2 hangs off R1's branch.
        let bad = shapes(
            pads,
            vec![
                track("t1", "d", &[(0, 0), (10 * MM, 0)]),
                track("t2", "d", &[(10 * MM, 0), (10 * MM, 10 * MM)]),
                track(
                    "t3",
                    "d",
                    &[
                        (10 * MM, 10 * MM),
                        (20 * MM, 10 * MM),
                        (20 * MM, -10 * MM),
                        (10 * MM, -10 * MM),
                    ],
                ),
            ],
            vec![],
        );
        let f = run(&bad, &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["why"], "two loads on one branch");
    }

    #[test]
    fn a_mid_driven_chain_driven_from_its_end() {
        // R1 at 0, U1 at 10, R2 at 20 mm, routed straight: U1 mid.
        let mid = shapes(
            vec![
                pad("b:R1/1", 0, 0),
                pad("b:U1/1", 10 * MM, 0),
                pad("b:R2/1", 20 * MM, 0),
            ],
            vec![track("t1", "d", &[(0, 0), (20 * MM, 0)])],
            vec![],
        );
        let r = rules(json!({"kind": "daisy_mid_driven"}), driver("b:U1/1"));
        // The track passes U1's anchor, which joins it (#1364).
        assert!(run(&mid, &r).is_empty(), "{:#?}", run(&mid, &r));
        let f = run(&chain(false), &r);
        assert_eq!(f.len(), 1, "U1 at the chain's end: {f:#?}");
        assert_eq!(f[0].details["why"], "driven from an end");
    }

    #[test]
    fn fly_by_needs_its_terminator_last() {
        let mut roles = driver("b:U1/1");
        roles.terminators.insert("b:R2/1".into());
        let r = rules(json!({"kind": "fly_by"}), roles.clone());
        assert!(run(&chain(false), &r).is_empty());
        // R1 last by the routing: not the terminator.
        let f = run(&chain(true), &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["why"], "no terminator last");
    }

    #[test]
    fn shortest_within_its_margin() {
        let r = rules(json!({"kind": "shortest"}), Roles::default());
        // 20 mm routed for a 20 mm tree: clean.
        assert!(run(&chain(false), &r).is_empty());
        // The detour: 25 + 15 + ... well past 10 %.
        let f = run(&chain(true), &r);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["expected"], json!(["20000000"]));
    }

    /// ryueda 16.F Task 11: a load's branch off its chain longer than
    /// `stub_max_nm` is `route_stub`; a micron either side.
    #[test]
    fn a_branch_over_stub_max_is_route_stub() {
        // U1 at 0 and R2 at 20 mm on the chain; R1 3 mm off it at 10 mm.
        let s = shapes(
            vec![
                pad("b:U1/1", 0, 0),
                pad("b:R1/1", 10 * MM, 3 * MM),
                pad("b:R2/1", 20 * MM, 0),
            ],
            vec![
                track("t1", "d", &[(0, 0), (10 * MM, 0), (20 * MM, 0)]),
                track("t2", "d", &[(10 * MM, 0), (10 * MM, 3 * MM)]),
            ],
            vec![],
        );
        let with = |max: i64| {
            let mut r = Rules::from_parts(
                std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
                Some(
                    serde_json::from_value(json!({"defaults": {
                        "topology": {"kind": "daisy_chain", "schedule": ["U1/1", "R1/1", "R2/1"]},
                        "stub_max_nm": max,
                    }}))
                    .unwrap(),
                ),
                Default::default(),
            );
            r.roles = std::sync::Arc::new(Roles::default());
            run(&s, &r)
        };
        let f = with(3 * MM - 1_000);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::RouteStub);
        assert_eq!(f[0].details["pad"], "b:R1/1");
        assert_eq!(f[0].details["length_nm"], 3 * MM);
        assert!(with(3 * MM + 1_000).is_empty());
    }

    #[test]
    fn no_driver_and_no_schedule_is_not_judged() {
        let r = rules(json!({"kind": "daisy_chain"}), Roles::default());
        assert!(run(&chain(true), &r).is_empty());
        let n = notes(&chain(true), &r);
        assert_eq!(n.len(), 1, "{n:?}");
        assert!(n[0].contains("0 driving pins"), "{n:?}");
        // One driver: judged, and no note.
        assert!(
            notes(
                &chain(true),
                &rules(json!({"kind": "daisy_chain"}), driver("b:U1/1"))
            )
            .is_empty()
        );
    }
}
