//! Board lint's routing rules (ryueda 16.H). Detours and corners turn on
//! one net's copper alone, so an edit judges only the nets it changed
//! (`drc::Keep::Netwise`).

use super::super::angle::{self, Turn, mdeg, travel_in, travel_out, turn};
use super::super::drc::{Ctx, Finding};
use super::super::length::{NetGraph, NetItems, graph_with};
use super::super::pad_frame::{self, Side};
use super::super::pairs;
use super::super::rules::Rules;
use super::super::shapes::{BoardShapes, PadInfo, TrackInfo};
use super::super::smd;
use super::super::stackup::Stackup;
use crate::error::Code;
use rayon::prelude::*;
use ryu_board::geom::{Edge, Point, V};
use serde_json::json;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};

/// Every routing rule's findings on the check's board.
pub(crate) fn run(c: &Ctx) -> Vec<Finding> {
    let nets = super::timed("pcb.nets", || items_of(c.shapes, |n| c.scope.net(n)));
    let mut out: Vec<Finding> = nets
        .par_iter()
        .flat_map_iter(|(net, of)| {
            let asked = tuned(c.rules, net);
            let mut v = corners(c, net, of, asked);
            if !asked {
                v.extend(detours(c, net, of));
            }
            v
        })
        .collect();
    let (a, (b, d)) = rayon::join(
        || super::timed("pcb.entries", || entries(c)),
        || {
            rayon::join(
                || super::timed("pcb.currents", || super::currents::run(c)),
                || super::timed("pcb.unreferenced", || super::reference::run(c)),
            )
        },
    );
    out.extend(a);
    out.extend(b);
    out.extend(d);
    out
}

/// The routed nets `keep` names, each with its copper, in order.
fn items_of(s: &BoardShapes, keep: impl Fn(&str) -> bool) -> Vec<(&str, NetItems<'_>)> {
    let mut by: BTreeMap<&str, NetItems> = BTreeMap::new();
    for t in s.tracks.iter().filter(|t| keep(&t.net)) {
        by.entry(&t.net).or_default().tracks.push(t);
    }
    if by.is_empty() {
        return Vec::new();
    }
    for v in &s.vias {
        if let Some(n) = by.get_mut(v.net.as_str()) {
            n.vias.push(v);
        }
    }
    for (i, p) in s.pads.iter().enumerate() {
        if let Some(n) = p.net.as_deref().and_then(|n| by.get_mut(n)) {
            n.pads.push(i);
        }
    }
    by.into_iter().collect()
}

/// Whether a rule asks for the net's length: its class's, or a match
/// group's, by its name or its pair's. Its detours and meanders are wanted.
fn tuned(r: &Rules, net: &str) -> bool {
    let other = r.pair_of.get(net).map(|(q, _)| q.as_str());
    let lengths = |l: crate::board::rules::LengthRule| {
        let vias = crate::board::rules::LengthRule {
            vias_match: l.vias_match,
            ..Default::default()
        };
        l != vias
    };
    r.length_of(net).is_some_and(|(_, l)| lengths(l))
        || r.file.match_groups.values().any(|g| {
            (g.tolerance_nm.is_some() || g.tolerance_ps.is_some())
                && (g
                    .nets
                    .iter()
                    .any(|p| crate::rulelang::pattern::matches(p, net))
                    || g.pairs
                        .iter()
                        .any(|p| p == net || Some(p.as_str()) == other))
        })
}

/// A connection: two of the graph's pads (by their place in its `pads`)
/// and the routed length between them.
type Connection = (usize, usize, f64);

/// A net's connections: the shortest way to join each group of pads its
/// copper joins (a pad reached past another is connected to that one, not
/// to every pad beyond). The spanning tree of the pads' routed distances,
/// found from each joint's nearest pad.
fn connections(g: &NetGraph) -> Vec<Connection> {
    #[derive(PartialEq)]
    struct Far(f64);
    impl Eq for Far {}
    impl PartialOrd for Far {
        fn partial_cmp(&self, o: &Far) -> Option<std::cmp::Ordering> {
            Some(self.cmp(o))
        }
    }
    impl Ord for Far {
        fn cmp(&self, o: &Far) -> std::cmp::Ordering {
            self.0.total_cmp(&o.0)
        }
    }
    let mut next: Vec<Vec<(usize, f64)>> = vec![Vec::new(); g.g.len()];
    for (&(a, b), (_, len)) in &g.links {
        next[a].push((b, *len));
        next[b].push((a, *len));
    }
    // Each node's nearest pad and how far it is; ties to the lower pad.
    let mut near: Vec<Option<(f64, usize)>> = vec![None; g.g.len()];
    let mut heap: BinaryHeap<Reverse<(Far, usize, usize)>> = g
        .pads
        .iter()
        .enumerate()
        .map(|(p, (node, _))| Reverse((Far(0.0), p, *node)))
        .collect();
    while let Some(Reverse((Far(d), p, u))) = heap.pop() {
        if near[u].is_some() {
            continue;
        }
        near[u] = Some((d, p));
        for &(v, len) in &next[u] {
            if near[v].is_none() {
                heap.push(Reverse((Far(d + len), p, v)));
            }
        }
    }
    let mut ways: Vec<Connection> = g
        .links
        .iter()
        .filter_map(|(&(a, b), (_, len))| {
            let ((da, pa), (db, pb)) = (near[a]?, near[b]?);
            (pa != pb).then(|| (pa.min(pb), pa.max(pb), da + len + db))
        })
        .collect();
    ways.sort_by(|x, y| x.2.total_cmp(&y.2).then((x.0, x.1).cmp(&(y.0, y.1))));
    let mut group: Vec<usize> = (0..g.pads.len()).collect();
    fn root(group: &mut [usize], mut i: usize) -> usize {
        while group[i] != i {
            group[i] = group[group[i]];
            i = group[i];
        }
        i
    }
    ways.retain(|(a, b, _)| {
        let (a, b) = (root(&mut group, *a), root(&mut group, *b));
        group[a.max(b)] = a.min(b);
        a != b
    });
    ways
}

pub(super) fn far(a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy)
}

/// A reference without its board.
fn short<'a>(c: &Ctx, r: &'a str) -> &'a str {
    r.strip_prefix(c.board)
        .and_then(|x| x.strip_prefix(':'))
        .unwrap_or(r)
}

/// Two pads the copper joins, and how: the routed length between them and
/// the straight line between their centres.
struct Way<'a> {
    from: &'a PadInfo,
    to: &'a PadInfo,
    routed: i64,
    direct: i64,
}

impl Way<'_> {
    /// Whether it is past `max` per mille of the straight line.
    fn past(&self, max: i64) -> bool {
        i128::from(self.routed) * 1000 > i128::from(self.direct) * i128::from(max)
    }
}

/// How long a way is, per mille of the straight one.
fn per_mille(routed: i64, direct: i64) -> i64 {
    i64::try_from(i128::from(routed) * 1000 / i128::from(direct.max(1))).unwrap_or(i64::MAX)
}

/// A net's connections, measured: what `pcb_detour` and a rule's
/// `length_ratio` judge.
fn ways<'a>(s: &'a BoardShapes, stackup: &Stackup, of: &NetItems) -> Vec<Way<'a>> {
    if of.pads.len() < 2 {
        return Vec::new();
    }
    let g = graph_with(s, stackup, of, false);
    (connections(&g).into_iter())
        .map(|(a, b, routed)| {
            let (from, to) = (&s.pads[g.pads[a].1], &s.pads[g.pads[b].1]);
            Way {
                from,
                to,
                routed: (routed + 0.5) as i64,
                direct: (far(from.at, to.at) + 0.5) as i64,
            }
        })
        .collect()
}

/// A net's connection farthest past its straight line.
pub(crate) struct Longest {
    pub from: String,
    pub to: String,
    pub routed: i64,
    pub direct: i64,
}

impl Longest {
    /// Rounded up, so that what is past a limit measures past it.
    pub fn per_mille(&self) -> i64 {
        let (routed, direct) = (i128::from(self.routed), i128::from(self.direct.max(1)));
        i64::try_from((routed * 1000 + direct - 1) / direct).unwrap_or(i64::MAX)
    }
}

/// Each of `nets`' longest connection by its ratio, as `pcb_detour` would
/// judge it by default: none of a net a rule tunes to a length, nor one
/// shorter than its `min_nm` (ryueda 16.I's `length_ratio`).
pub(crate) fn ratios<'a>(
    s: &'a BoardShapes,
    stackup: &Stackup,
    rules: &Rules,
    nets: &BTreeSet<&str>,
) -> BTreeMap<&'a str, Longest> {
    let least =
        (super::rule("pcb_detour").and_then(|r| r.param("min_nm"))).map_or(0, |p| p.default);
    (items_of(s, |n| nets.contains(n) && !tuned(rules, n)).par_iter())
        .filter_map(|(net, of)| {
            let w = (ways(s, stackup, of).into_iter())
                .filter(|w| w.routed > least)
                .max_by(|a, b| {
                    let (p, q) = (
                        i128::from(a.routed) * i128::from(b.direct),
                        i128::from(b.routed) * i128::from(a.direct),
                    );
                    p.cmp(&q)
                })?;
            Some((
                *net,
                Longest {
                    from: w.from.reference.clone(),
                    to: w.to.reference.clone(),
                    routed: w.routed,
                    direct: w.direct,
                },
            ))
        })
        .collect()
}

/// Each of `nets`' most bends in one run and where it starts, as
/// `pcb_bends` counts them: none of a net a rule tunes to a length.
pub(crate) fn most_bends<'a>(
    s: &'a BoardShapes,
    rules: &Rules,
    nets: &BTreeSet<&str>,
) -> BTreeMap<&'a str, (i64, Point)> {
    (items_of(s, |n| nets.contains(n) && !tuned(rules, n)).par_iter())
        .filter_map(|(net, of)| {
            (runs(s, of).iter())
                .map(|run| (bent(&turns(run)), run[0].from))
                .max_by_key(|(n, at)| (*n, std::cmp::Reverse((at.x, at.y))))
                .map(|most| (*net, most))
        })
        .collect()
}

/// `pcb_detour`: a connection longer than `min_nm` and than `ratio_max`
/// of the straight line between its pads' centres.
fn detours(c: &Ctx, net: &str, of: &NetItems) -> Vec<Finding> {
    let code = super::name(Code::PcbDetour);
    let ratio = c
        .lint
        .param(&code, "ratio_max")
        .value(|| c.subjects.net(net));
    let least = c.lint.param(&code, "min_nm").value(|| c.subjects.net(net));
    let mut out = Vec::new();
    for w in ways(c.shapes, &c.stackup, of) {
        let (p, q, routed, direct) = (w.from, w.to, w.routed, w.direct);
        if routed <= least || !w.past(ratio) {
            continue;
        }
        let per = per_mille(routed, direct);
        out.push(super::found(
            c,
            Code::PcbDetour,
            vec![
                format!("{}:net:{net}", c.board),
                p.reference.clone(),
                q.reference.clone(),
            ],
            format!(
                "net {net} runs {:.2} mm from {} to {}, {:.2} mm apart: past lint's {:.2} times",
                routed as f64 / 1e6,
                short(c, &p.reference),
                short(c, &q.reference),
                direct as f64 / 1e6,
                ratio as f64 / 1e3
            ),
            1,
            per,
            ratio,
            "per_mille",
            json!({
                "net": net,
                "from": p.reference,
                "to": q.reference,
                "routed_nm": routed,
                "direct_nm": direct,
                "ratio_per_mille": per,
            }),
        ));
    }
    out
}

/// One edge of a run, travelled forward: its track (by place in the
/// net's), its ends, the way it leaves the first and arrives at the
/// second, and whether it is an arc.
#[derive(Clone, Copy, Debug)]
pub(super) struct Step {
    pub(super) track: usize,
    pub(super) from: Point,
    pub(super) to: Point,
    leaves: V,
    arrives: V,
    arc: bool,
}

impl Step {
    fn back(self) -> Step {
        let not = |v: V| V(-v.0, -v.1);
        Step {
            from: self.to,
            to: self.from,
            leaves: not(self.arrives),
            arrives: not(self.leaves),
            ..self
        }
    }
}

/// A track's edges as steps, those of no length left out.
fn steps(track: usize, t: &TrackInfo) -> Vec<Step> {
    pairs::edges(t)
        .iter()
        .filter(|e| matches!(e, Edge::Arc(_)) || e.start() != e.end())
        .map(|e| Step {
            track,
            from: e.start(),
            to: e.end(),
            leaves: travel_out(e),
            arrives: travel_in(e),
            arc: matches!(e, Edge::Arc(_)),
        })
        .collect()
}

/// A net's runs: its tracks end to end through each place where exactly
/// two of them end on a layer (an import makes a track of every segment),
/// cut where a pad or a via holds the copper. A track teeing into
/// another's middle ends there; the other runs on.
pub(super) fn runs(s: &BoardShapes, of: &NetItems) -> Vec<Vec<Step>> {
    let n = s.n();
    let layer = |k: usize| of.tracks[k].layer.index(n).unwrap_or(0);
    let mut paths: Vec<Vec<Step>> = of
        .tracks
        .iter()
        .enumerate()
        .map(|(k, t)| steps(k, t))
        .collect();
    let frames: Vec<_> = of
        .pads
        .iter()
        .map(|&i| (&s.pads[i], pad_frame::frame(&s.pads[i])))
        .collect();
    let held = |l: usize, at: Point| {
        of.vias.iter().any(|v| {
            let r = i128::from(v.diameter_nm / 2);
            (v.from..=v.to).contains(&l) && at.minus(v.at).len2() <= r * r
        }) || frames.iter().any(|(p, f)| {
            let r = f.half[0] + f.half[1] + 2;
            (at.x - p.at.x).abs() <= r
                && (at.y - p.at.y).abs() <= r
                && p.on(l, n)
                && pad_frame::holds(f, at)
        })
    };
    // Each place tracks end, with the tracks ending there.
    let mut ends: BTreeMap<(usize, i64, i64), Vec<usize>> = BTreeMap::new();
    for (k, p) in paths.iter().enumerate() {
        if let (Some(a), Some(b)) = (p.first(), p.last()) {
            for q in [a.from, b.to] {
                ends.entry((layer(k), q.x, q.y)).or_default().push(k);
            }
        }
    }
    ends.retain(|(l, x, y), at| at.len() == 2 && at[0] != at[1] && !held(*l, Point::new(*x, *y)));
    let onward = |k: usize, q: Point| {
        let at = ends.get(&(layer(k), q.x, q.y))?;
        Some(if at[0] == k { at[1] } else { at[0] })
    };
    let mut done = vec![false; paths.len()];
    let mut out: Vec<Vec<Step>> = Vec::new();
    // Runs with an end first, from it; then the closed ones, from any track.
    for closed in [false, true] {
        for k in 0..paths.len() {
            let (Some(a), Some(b)) = (paths[k].first(), paths[k].last()) else {
                continue;
            };
            let (a, b) = (a.from, b.to);
            if done[k] || (!closed && onward(k, a).is_some() && onward(k, b).is_some()) {
                continue;
            }
            // From its free end.
            if !closed && onward(k, a).is_some() {
                paths[k] = paths[k].iter().rev().map(|s| s.back()).collect();
            }
            done[k] = true;
            let mut run = std::mem::take(&mut paths[k]);
            let mut at = k;
            while let Some(j) = run.last().and_then(|s| onward(at, s.to)) {
                if done[j] {
                    break;
                }
                done[j] = true;
                let end = run[run.len() - 1].to;
                let mut p = std::mem::take(&mut paths[j]);
                if p[0].from != end {
                    p = p.iter().rev().map(|s| s.back()).collect();
                }
                run.extend(p);
                at = j;
            }
            // Cut where a pad or a via holds a vertex.
            let l = layer(k);
            let mut part: Vec<Step> = Vec::new();
            for st in run {
                if !part.is_empty() && held(l, st.from) {
                    out.push(std::mem::take(&mut part));
                }
                part.push(st);
            }
            out.push(part);
        }
    }
    out
}

/// Whether a run bends between two of its steps, and how: an arc that
/// meets its neighbour within a degree of on runs smoothly on (its centre
/// is rounded to the nanometre).
fn bend(a: &Step, b: &Step) -> Turn {
    let t = turn(a.arrives, b.leaves);
    if (a.arc || b.arc) && mdeg(a.arrives, b.leaves) < 1000 {
        return Turn::Straight;
    }
    t
}

/// How a run turns between each of its steps and the next.
fn turns(run: &[Step]) -> Vec<Turn> {
    run.windows(2).map(|w| bend(&w[0], &w[1])).collect()
}

/// How many of them are bends.
fn bent(turns: &[Turn]) -> i64 {
    turns.iter().filter(|t| **t != Turn::Straight).count() as i64
}

/// What a corner rule gathers on one set of tracks: how many units, the
/// worst one's measure, and where it is.
#[derive(Clone, Copy)]
struct Hit {
    units: i64,
    measured: i64,
    at: Point,
}

/// `pcb_right_angle`, `pcb_bends` and `pcb_jog`: a net's corners, run by
/// run. A curve is no bend. The bends of a net tuned to a length are asked
/// for, and aren't counted.
fn corners(c: &Ctx, net: &str, of: &NetItems, asked: bool) -> Vec<Finding> {
    let most =
        (c.lint.param(&super::name(Code::PcbBends), "bends_max")).value(|| c.subjects.net(net));
    let short_nm =
        (c.lint.param(&super::name(Code::PcbJog), "jog_max_nm")).value(|| c.subjects.net(net));
    let mut right: BTreeMap<BTreeSet<usize>, Hit> = BTreeMap::new();
    let mut bends = right.clone();
    let mut jogs = right.clone();
    // The worst unit is the one with the largest (`up`) or least measure.
    let add = |m: &mut BTreeMap<BTreeSet<usize>, Hit>, on: BTreeSet<usize>, h: Hit, up: bool| {
        m.entry(on)
            .and_modify(|x| {
                x.units += h.units;
                if h.measured != x.measured && (h.measured > x.measured) == up {
                    (x.measured, x.at) = (h.measured, h.at);
                }
            })
            .or_insert(h);
    };
    for run in runs(c.shapes, of) {
        let turns = turns(&run);
        for (w, t) in run.windows(2).zip(&turns) {
            if *t == Turn::Right {
                let h = Hit {
                    units: 1,
                    measured: 90_000,
                    at: w[0].to,
                };
                add(&mut right, w.iter().map(|s| s.track).collect(), h, true);
            }
        }
        let count = bent(&turns);
        if count > most && !asked {
            let h = Hit {
                units: count - most,
                measured: count,
                at: run[0].from,
            };
            add(&mut bends, run.iter().map(|s| s.track).collect(), h, true);
        }
        // The straights between bends: `(from, to, first step, last step)`,
        // each held by a bend at both ends.
        let at: Vec<usize> = (0..turns.len())
            .filter(|&k| turns[k] != Turn::Straight)
            .collect();
        for w in at.windows(2) {
            let (i, j) = (w[0], w[1]);
            let mid = &run[i + 1..=j];
            if mid.iter().any(|s| s.arc) || run[i].arc || run[j + 1].arc {
                continue;
            }
            let (a, b) = (mid[0].from, mid[mid.len() - 1].to);
            let sense = |k: usize| run[k].arrives.cross(run[k + 1].leaves).signum();
            let len2 = b.minus(a).len2();
            if sense(i) * sense(j) < 0 && len2 < i128::from(short_nm) * i128::from(short_nm) {
                let h = Hit {
                    units: 1,
                    measured: (far(a, b) + 0.5) as i64,
                    at: Point::new((a.x + b.x) / 2, (a.y + b.y) / 2),
                };
                let on = run[i..=j + 1].iter().map(|s| s.track).collect();
                add(&mut jogs, on, h, false);
            }
        }
    }
    let refs = |on: &BTreeSet<usize>| -> Vec<String> {
        on.iter()
            .map(|k| format!("{}:track/{}", c.board, of.tracks[*k].id))
            .collect()
    };
    let place = |p: Point| {
        format!(
            "({}, {})",
            crate::textconv::mm(p.x),
            crate::textconv::mm(p.y)
        )
    };
    let s = |n: i64| if n == 1 { "" } else { "s" };
    let mut out = Vec::new();
    for (on, h) in &right {
        out.push(super::found(
            c,
            Code::PcbRightAngle,
            refs(on),
            format!(
                "net {net} turns {} right angle{}, the first at {}",
                h.units,
                s(h.units),
                place(h.at)
            ),
            h.units,
            h.measured,
            45_000,
            "mdeg",
            json!({"net": net, "at": [h.at.x, h.at.y]}),
        ));
    }
    for (on, h) in &bends {
        out.push(super::found(
            c,
            Code::PcbBends,
            refs(on),
            format!(
                "net {net} bends {} times in a run from {}, past lint's {most}",
                h.measured,
                place(h.at)
            ),
            h.units,
            h.measured,
            most,
            "count",
            json!({"net": net, "turns": h.measured, "bends_max": most}),
        ));
    }
    for (on, h) in &jogs {
        out.push(super::found(
            c,
            Code::PcbJog,
            refs(on),
            format!(
                "net {net} jogs over {:.3} mm at {}, under lint's {:.2} mm",
                h.measured as f64 / 1e6,
                place(h.at),
                short_nm as f64 / 1e6
            ),
            h.units,
            h.measured,
            short_nm,
            "nm",
            json!({"net": net, "at": [h.at.x, h.at.y], "length_nm": h.measured}),
        ));
    }
    out
}

/// `pcb_offaxis_entry` (scoped): a track entering an SMD pad off its
/// edge's normal by more than `off_max_mdeg`, where `smd_entry` allows it.
fn entries(c: &Ctx) -> Vec<Finding> {
    let offs = c
        .lint
        .param(&super::name(Code::PcbOffaxisEntry), "off_max_mdeg");
    let mut out = Vec::new();
    smd::entries(c.shapes, c.board, &c.scope, |pd, t, e, refs| {
        let most = offs.value(|| c.rules.subject_pad(pd));
        if e.off_mdeg <= most || smd::entry_ruled(c.rules, pd, t, e) {
            return;
        }
        let side = match e.side {
            Side::End => "end",
            Side::Side => "side",
            Side::Round => "round",
        };
        out.push(super::found(
            c,
            Code::PcbOffaxisEntry,
            refs.to_vec(),
            format!(
                "net {} enters pad {} by its {side} at {}° off its axis",
                t.net,
                short(c, &pd.reference),
                angle::deg(e.off_mdeg)
            ),
            1,
            e.off_mdeg,
            most,
            "mdeg",
            json!({
                "net": t.net,
                "pad": pd.reference,
                "side": side,
                "off_mdeg": e.off_mdeg,
            }),
        ));
    });
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::rules::RulesFile;
    use crate::board::shapes::tests::placed;
    use crate::board::shapes::{PadInfo, ViaInfo};
    use std::sync::Arc;

    const UM: i64 = 1000;

    /// What a test lays on the placed board, in micrometres: tracks of net
    /// `n` on top (their points), its square SMD pads of 1 mm, its vias.
    #[derive(Default)]
    pub(crate) struct Laid<'a> {
        pub(crate) tracks: &'a [&'a [(i64, i64)]],
        pub(crate) pads: &'a [(i64, i64)],
        pub(crate) vias: &'a [(i64, i64)],
        pub(crate) rules: Option<&'a str>,
        pub(crate) lint: Option<&'a str>,
    }

    pub(crate) fn found(l: Laid) -> Vec<Finding> {
        let (_d, mut p, id) = placed();
        let base = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let mut s = (*base.shapes).clone();
        let mut pad: PadInfo = s
            .pads
            .iter()
            .find(|p| p.top && !p.bottom)
            .expect("an SMD pad")
            .clone();
        s.pads.clear();
        s.tracks.clear();
        s.vias.clear();
        s.holes.clear();
        s.pours.clear();
        let at = |(x, y): (i64, i64)| Point::new(x * UM, y * UM);
        let square = |q: Point| {
            let r = 500 * UM;
            let c = [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(x, y)| Point::new(q.x + x, q.y + y));
            let e = (0..4).map(|i| Edge::line(c[i], c[(i + 1) % 4])).collect();
            ryu_board::shape::Shape::regions(
                ryu_board::model::Polarity::Positive,
                [ryu_board::geom::Region::solid(
                    ryu_board::geom::Contour::new(e).unwrap(),
                )],
            )
        };
        for (i, q) in l.pads.iter().enumerate() {
            pad.reference = format!("b:R{i}/1");
            pad.occurrence = format!("r{i}");
            pad.at = at(*q);
            pad.rotation_mdeg = 0;
            pad.size = [1000 * UM, 1000 * UM];
            pad.net = Some("n".into());
            pad.copper = Arc::new(square(pad.at));
            for x in pad.layers.iter_mut().flatten() {
                *x = pad.copper.clone();
            }
            s.pads.push(pad.clone());
        }
        for (i, points) in l.tracks.iter().enumerate() {
            let t: crate::board::file::Track = serde_json::from_value(json!({
                "net": "n", "layer": "top", "width_nm": 200 * UM,
                "points": points.iter().map(|q| at(*q)).map(|q| [q.x, q.y]).collect::<Vec<_>>(),
            }))
            .unwrap();
            s.tracks.push(TrackInfo::new(
                serde_json::from_value(json!(format!("t{i}"))).unwrap(),
                "n".into(),
                CopperLayer::Top,
                t.width_nm,
                Arc::new(crate::board::shapes::track_shape(&t).unwrap()),
                false,
            ));
        }
        for (i, q) in l.vias.iter().enumerate() {
            let disc = Arc::new(crate::board::shapes::disc(at(*q), 600 * UM));
            let n = s.n();
            s.vias.push(ViaInfo {
                id: serde_json::from_value(json!(format!("v{i}"))).unwrap(),
                from: 0,
                to: n - 1,
                net: "n".into(),
                at: at(*q),
                drill_nm: 300 * UM,
                diameter_nm: 600 * UM,
                shape: disc.clone(),
                locked: false,
                layers: vec![Some(disc); n],
                diameters: vec![600 * UM; n],
                unused: Default::default(),
                mask: crate::board::rules::ViaMask::Tented,
            });
        }
        let b = p.boards.get_mut(&id).unwrap();
        if let Some(r) = l.rules {
            let r: RulesFile = serde_json::from_str(r).unwrap();
            b.rules = Some(crate::library::Loaded {
                item: Ok(r),
                faults: vec![],
            });
        }
        if let Some(r) = l.lint {
            b.lint = Some(crate::library::Loaded {
                item: Ok(serde_json::from_str(r).unwrap()),
                faults: vec![],
            });
        }
        let b = &p.boards[&id];
        let conn = Arc::new(crate::board::connect::connect("b", &s));
        crate::board::drc::check_with(&p, b, s.into(), conn, None, None, None)
            .unwrap()
            .lint
            .iter()
            .map(|f| (**f).clone())
            .collect()
    }

    pub(crate) fn of(all: &[Finding], code: Code) -> Vec<(i64, i64)> {
        all.iter()
            .filter(|f| f.code == code)
            .map(|f| {
                let n = |k: &str| f.details[k].as_i64().unwrap();
                (n("units"), n("measured"))
            })
            .collect()
    }

    #[test]
    fn a_connection_past_twice_its_direct_length() {
        // Pads 4 mm apart, joined by a detour `h` up and back.
        let judge = |h: i64| {
            let t: &[(i64, i64)] = &[(0, 0), (0, h), (4000, h), (4000, 0)];
            of(
                &found(Laid {
                    tracks: &[t],
                    pads: &[(0, 0), (4000, 0)],
                    ..Laid::default()
                }),
                Code::PcbDetour,
            )
        };
        assert!(judge(2000).is_empty(), "twice is the limit");
        assert_eq!(judge(2001), [(1, 2000)]);
        assert_eq!(judge(4000), [(1, 3000)]);
        // Short connections are fanout: 5 mm routed over 1.2 mm.
        let short = |h: i64| {
            let t: &[(i64, i64)] = &[(0, 0), (0, h), (1200, h), (1200, 0)];
            of(
                &found(Laid {
                    tracks: &[t],
                    pads: &[(0, 0), (1200, 0)],
                    ..Laid::default()
                }),
                Code::PcbDetour,
            )
        };
        assert!(short(1900).is_empty(), "5 mm");
        assert_eq!(short(1901).len(), 1);
    }

    #[test]
    fn a_pad_reached_past_another_is_connected_to_that_one() {
        // A U of three pads: the ends are 4 mm apart and 24 mm of track.
        let f = found(Laid {
            tracks: &[
                &[(0, 0), (0, 10_000)],
                &[(0, 10_000), (4000, 10_000), (4000, 0)],
            ],
            pads: &[(0, 0), (0, 10_000), (4000, 0)],
            ..Laid::default()
        });
        assert!(of(&f, Code::PcbDetour).is_empty());
    }

    const TUNED: &str = r#"{"match_groups":{"g":{"nets":["n"],"tolerance_nm":1000}}}"#;

    #[test]
    fn a_tuned_net_keeps_its_detour_and_bends() {
        let t: &[(i64, i64)] = &[
            (0, 0),
            (0, 4000),
            (1000, 5000),
            (2000, 4000),
            (3000, 5000),
            (4000, 4000),
            (4000, 0),
        ];
        let judge = |rules| {
            let f = found(Laid {
                tracks: &[t],
                pads: &[(0, 0), (4000, 0)],
                rules,
                ..Laid::default()
            });
            (of(&f, Code::PcbDetour).len(), of(&f, Code::PcbBends))
        };
        assert_eq!(judge(None), (1, vec![(1, 5)]));
        assert_eq!(judge(Some(TUNED)), (0, vec![]));
    }

    #[test]
    fn right_angles_within_a_track_and_between_two() {
        let judge = |tracks: &[&[(i64, i64)]], pads: &[(i64, i64)], vias: &[(i64, i64)]| {
            of(
                &found(Laid {
                    tracks,
                    pads,
                    vias,
                    ..Laid::default()
                }),
                Code::PcbRightAngle,
            )
        };
        let l: &[(i64, i64)] = &[(0, 0), (5000, 0), (5000, 5000)];
        assert_eq!(judge(&[l], &[], &[]), [(1, 90_000)]);
        // As an import writes it: a track a segment, either way round.
        assert_eq!(
            judge(&[&l[..2], &[(5000, 5000), (5000, 0)]], &[], &[]),
            [(1, 90_000)]
        );
        // 45° corners, and corners a pad or a via covers, are none.
        let chamfered: &[(i64, i64)] = &[(0, 0), (4000, 0), (5000, 1000), (5000, 5000)];
        assert!(judge(&[chamfered], &[], &[]).is_empty());
        assert!(judge(&[l], &[(5000, 0)], &[]).is_empty());
        assert!(judge(&[l], &[], &[(5000, 0)]).is_empty());
        assert!(judge(&[&l[..2], &l[1..]], &[], &[(5000, 0)]).is_empty());
        // Three tracks at one place join none.
        assert!(judge(&[&l[..2], &l[1..], &[(5000, 0), (9000, 0)]], &[], &[]).is_empty());
        // Two on one track are one finding of two.
        let z: &[(i64, i64)] = &[(0, 0), (5000, 0), (5000, 5000), (9000, 5000)];
        assert_eq!(judge(&[z], &[], &[]), [(2, 90_000)]);
        // A closed ring of tracks is a run too: three of its joins.
        let ring: [&[(i64, i64)]; 4] = [
            &[(0, 0), (5000, 0)],
            &[(5000, 0), (5000, 5000)],
            &[(5000, 5000), (0, 5000)],
            &[(0, 5000), (0, 0)],
        ];
        assert_eq!(judge(&ring, &[], &[]).len(), 3);
    }

    #[test]
    fn bends_are_counted_along_the_whole_run() {
        // A staircase of `n` bends, a track a segment.
        let judge = |n: usize, pads: &[(i64, i64)]| {
            let p: Vec<(i64, i64)> = (0..n as i64 + 2)
                .map(|i| ((i + 1) / 2 * 2000, i / 2 * 2000))
                .collect();
            let t: Vec<&[(i64, i64)]> = p.windows(2).collect();
            of(
                &found(Laid {
                    tracks: &t,
                    pads,
                    ..Laid::default()
                }),
                Code::PcbBends,
            )
        };
        assert!(judge(4, &[]).is_empty());
        assert_eq!(judge(5, &[]), [(1, 5)]);
        assert_eq!(judge(7, &[]), [(3, 7)]);
        assert!(judge(7, &[(4000, 4000)]).is_empty(), "a pad ends a run");
    }

    #[test]
    fn a_jog_is_two_opposite_bends_close_together() {
        // 45° over `h` and back to the same way, or on round the corner.
        let judge = |h: i64, back: bool| {
            let end = if back { (9000, h) } else { (5000 + h, 9000) };
            let t: &[(i64, i64)] = &[(0, 0), (5000, 0), (5000 + h, h), end];
            of(
                &found(Laid {
                    tracks: &[t],
                    ..Laid::default()
                }),
                Code::PcbJog,
            )
        };
        // 353 µm each way is 499 µm; 354 is 501.
        assert_eq!(judge(353, true), [(1, 499_217)]);
        assert!(judge(354, true).is_empty());
        assert!(judge(353, false).is_empty(), "a chamfer");
    }

    #[test]
    fn a_via_near_its_nets_pad_where_drc_lets_it_be() {
        // The pad's edge is 0.5 mm out and the via's 0.3 mm in.
        let judge = |gap: i64, rules: &str, lint| {
            of(
                &found(Laid {
                    pads: &[(0, 0)],
                    vias: &[(800 + gap, 0)],
                    rules: Some(rules),
                    lint,
                    ..Laid::default()
                }),
                Code::PcbViaNearPad,
            )
        };
        let drc = r#"{"defaults":{"same_net":{"smd_pad/via":100000}}}"#;
        assert!(judge(250, drc, None).is_empty());
        assert_eq!(judge(249, drc, None), [(1, 249_000)]);
        assert_eq!(judge(100, drc, None), [(1, 100_000)]);
        // DRC's own finding, said once.
        assert!(judge(99, drc, None).is_empty());
        assert!(judge(-1, drc, None).is_empty(), "drc_via_in_pad's");
        let allowed = r#"{"defaults":{"via_in_pad":"allowed"}}"#;
        assert!(judge(200, allowed, None).is_empty());
        let lint = r#"{"params":{"pcb_via_near_pad":{"gap_min_nm":100000}}}"#;
        assert!(judge(100, drc, Some(lint)).is_empty());
    }

    #[test]
    fn an_entry_off_the_pads_axis() {
        let judge = |end: (i64, i64), rules, lint| {
            of(
                &found(Laid {
                    tracks: &[&[(0, 0), end]],
                    pads: &[(0, 0)],
                    rules,
                    lint,
                    ..Laid::default()
                }),
                Code::PcbOffaxisEntry,
            )
        };
        // DRC's entry rule finds it by default: once, not twice.
        assert!(judge((5000, 1000), None, None).is_empty());
        let any =
            Some(r#"{"defaults":{"smd_entry":{"sides":"any","corners":"allow","angle":"any"}}}"#);
        assert!(judge((5000, 0), any, None).is_empty());
        assert_eq!(judge((5000, 1000), any, None), [(1, 11_310)]);
        let lint =
            |v: i64| format!(r#"{{"params":{{"pcb_offaxis_entry":{{"off_max_mdeg":{v}}}}}}}"#);
        let (at, under) = (lint(11_310), lint(11_309));
        assert!(judge((5000, 1000), any, Some(at.as_str())).is_empty());
        assert_eq!(judge((5000, 1000), any, Some(under.as_str())).len(), 1);
    }
}
