//! A net's routed length on the board (design 1036, ryueda 8.C): its
//! pads, tracks and vias as a graph (`ryu_route::length::Graph`), every
//! pad-to-pad path, and the longest of them. Tracks are measured along
//! their centrelines; a track ending on another's straight segment joins
//! it at the nearest point, one ending on an arc at the arc's vertex
//! (stated); a via adds its barrel between the layers' centres; a pad's
//! path starts where a track ends in its copper, or where a track passes
//! its anchor (#1364). A net whose pads meet only
//! through a pour has no length (`through_pour`); an open one has none
//! either (it is judged as `net_open`).

use std::collections::BTreeMap;

use ryu_board::geom::{Edge, Point};
use ryu_copper::measure::{Body, BodyOptions, Verdict, contains};
use ryu_route::length::{Graph, barrel, depths, edges_f};

use super::drc::{Finding, finding};
use super::rules::{Resolved, Rules};
use super::shapes::BoardShapes;
use super::stackup::{StackLayer, Stackup};
use crate::error::Code;
use crate::fault::Severity;
use serde_json::json;

#[derive(Clone, Debug, PartialEq)]
pub struct NetLength {
    pub net: String,
    /// The longest pad-to-pad path, rounded once; `None` when some pads
    /// don't meet through tracks and vias.
    pub length_nm: Option<i64>,
    /// Its pads meet only through a pour.
    pub through_pour: bool,
    /// The longest path among the pads its tracks reach, the others left
    /// out: a pair's half's length, whatever else its net joins (a pour,
    /// pads not routed yet).
    pub reached_nm: Option<i64>,
    /// Each layer's tracks, summed.
    pub per_layer: BTreeMap<String, i64>,
    /// Every via's barrel over its span, summed.
    pub vias_nm: i64,
    /// Each pad pair's path, by the pads' references.
    pub pairs: Vec<(String, String, Option<i64>)>,
}

pub(crate) fn depths_of(s: &Stackup) -> Vec<f64> {
    let (mut c, mut d) = (Vec::new(), Vec::new());
    for l in &s.layers {
        match l {
            StackLayer::Copper { thickness_nm, .. } => c.push(*thickness_nm),
            StackLayer::Dielectric { thickness_nm, .. } => d.push(*thickness_nm),
        }
    }
    depths(&c, &d)
}

/// The nearest point of segment `a→b` to `q`, if within `half` (exact on
/// integers).
fn on_segment(a: Point, b: Point, q: Point, half: i64) -> Option<Point> {
    let m = ryu_route::leg::nearest_on(a, b, q);
    let (dx, dy) = ((q.x - m.x) as i128, (q.y - m.y) as i128);
    (dx * dx + dy * dy <= (half as i128) * (half as i128)).then_some(m)
}

/// What an edge of a net's graph is (ryueda 12.D): a piece of a track,
/// a via's barrel between two neighbouring layers, or a joint of no
/// length (a tee, a track's end in a pad or a via's disc).
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Track {
        id: crate::id::Id,
        layer: usize,
        width_nm: i64,
    },
    Barrel {
        id: crate::id::Id,
        from: usize,
        to: usize,
    },
    Joint,
}

/// A net's copper as a graph: its nodes and edges, each edge's link and
/// length by its two nodes (the shortest where two join the same nodes),
/// and its pads' nodes with each pad's index in the shapes.
pub struct NetGraph {
    pub g: Graph,
    pub links: BTreeMap<(usize, usize), (Link, f64)>,
    pub pads: Vec<(usize, usize)>,
    per_layer: BTreeMap<String, i64>,
    vias_nm: f64,
}

/// Joints: each point (and layer) a track vertex or via stands on.
struct Joints {
    g: Graph,
    at: BTreeMap<(i64, i64, usize), usize>,
    links: BTreeMap<(usize, usize), (Link, f64)>,
}

impl Joints {
    fn link(&mut self, a: usize, b: usize, len: f64, l: Link) {
        self.g.edge(a, b, len);
        let k = (a.min(b), a.max(b));
        if self.links.get(&k).is_none_or(|(_, x)| len < *x) {
            self.links.insert(k, (l, len));
        }
    }

    fn node(&mut self, p: Point, l: usize) -> usize {
        if let Some(i) = self.at.get(&(p.x, p.y, l)) {
            return *i;
        }
        let i = self.g.add_node();
        self.at.insert((p.x, p.y, l), i);
        i
    }
}

pub fn of_net(s: &BoardShapes, stackup: &Stackup, net: &str) -> NetLength {
    let NetGraph {
        g,
        pads: pad_at,
        per_layer,
        vias_nm,
        ..
    } = graph_of(s, stackup, net, false);
    let pad_nodes: Vec<usize> = pad_at.iter().map(|x| x.0).collect();
    let pads: Vec<_> = pad_at.iter().map(|x| &s.pads[x.1]).collect();
    let pairs: Vec<(String, String, Option<i64>)> = g
        .pad_pairs(&pad_nodes)
        .into_iter()
        .map(|((a, b), d)| {
            let ia = pad_nodes.iter().position(|x| *x == a).expect("a pad");
            let ib = pad_nodes.iter().position(|x| *x == b).expect("a pad");
            (pads[ia].reference.clone(), pads[ib].reference.clone(), d)
        })
        .collect();
    let all = pairs.iter().all(|(_, _, d)| d.is_some());
    let length_nm = if pads.len() < 2 || !all {
        None
    } else {
        pairs.iter().filter_map(|x| x.2).max()
    };
    let through_pour = pads.len() >= 2 && !all && s.pours.iter().any(|p| p.net == net);
    let reached_nm = pairs.iter().filter_map(|x| x.2).max();
    NetLength {
        net: net.to_owned(),
        length_nm,
        through_pour,
        reached_nm,
        per_layer,
        vias_nm: (vias_nm + 0.5) as i64,
        pairs,
    }
}

/// A net's graph: its tracks split where another's end tees into them,
/// its vias' barrels, and its pads joined to the track ends inside them.
/// With `vias_on_segments` (a channel's path, ryueda 12.D), a via standing
/// on a straight segment splits it too; 8.C's lengths never take that, so
/// no routed length moves.
pub fn graph_of(s: &BoardShapes, stackup: &Stackup, net: &str, vias_on_segments: bool) -> NetGraph {
    let n = s.n();
    let z = depths_of(stackup);
    let mut j = Joints {
        g: Graph::new(0),
        at: BTreeMap::new(),
        links: BTreeMap::new(),
    };
    let tracks: Vec<_> = s.tracks.iter().filter(|t| t.net == net).collect();
    let edges: Vec<Vec<Edge>> = tracks.iter().map(|t| super::pairs::edges(t)).collect();
    let layer = |i: usize| tracks[i].layer.index(n).unwrap_or(0);
    // T-joins: a track's end on another track's straight segment splits
    // that segment at the nearest point.
    let mut splits: BTreeMap<(usize, usize), Vec<Point>> = BTreeMap::new();
    let mut tees: Vec<(Point, Point, usize)> = Vec::new();
    for i in 0..tracks.len() {
        let ends = [
            edges[i].first().map(Edge::start),
            edges[i].last().map(Edge::end),
        ];
        for q in ends.into_iter().flatten() {
            for (k, u) in tracks.iter().enumerate() {
                if i == k || layer(k) != layer(i) {
                    continue;
                }
                for (e, f) in edges[k].iter().enumerate() {
                    if let Edge::Segment(sg) = f
                        && let Some(m) = on_segment(sg.a, sg.b, q, u.width_nm / 2)
                        && m != sg.a
                        && m != sg.b
                    {
                        splits.entry((k, e)).or_default().push(m);
                        tees.push((q, m, layer(i)));
                    }
                }
            }
        }
    }
    // A via standing on a track's straight segment (not at its end) splits
    // it there, the via joined at the nearest point (ryueda 12.D: a via
    // dropped on a run is a stub; DRC's connectivity already joins them).
    for v in s.vias.iter().filter(|v| vias_on_segments && v.net == net) {
        for (k, u) in tracks.iter().enumerate() {
            let l = layer(k);
            if !(v.from..=v.to).contains(&l) {
                continue;
            }
            for (e, f) in edges[k].iter().enumerate() {
                if let Edge::Segment(sg) = f
                    && let Some(m) = on_segment(sg.a, sg.b, v.at, (u.width_nm + v.diameter_nm) / 2)
                    && m != sg.a
                    && m != sg.b
                {
                    splits.entry((k, e)).or_default().push(m);
                    tees.push((v.at, m, l));
                }
            }
        }
    }
    // Where tracks end: only these join pads and vias (a meander's or a
    // corner's vertex inside a pad is not a way into it).
    let mut ends: std::collections::BTreeSet<(i64, i64, usize)> = Default::default();
    for (i, e) in edges.iter().enumerate() {
        for q in [e.first().map(Edge::start), e.last().map(Edge::end)]
            .into_iter()
            .flatten()
        {
            ends.insert((q.x, q.y, layer(i)));
        }
    }
    // Every vertex of the net's tracks: a track routed through a pad
    // (`--path U1/5 R9/2 R8/1`) has one at the pad's anchor, and enters
    // the pad there (#1364).
    let mut verts: std::collections::BTreeSet<(i64, i64, usize)> = Default::default();
    for (i, e) in edges.iter().enumerate() {
        for x in e {
            for q in [x.start(), x.end()] {
                verts.insert((q.x, q.y, layer(i)));
            }
        }
    }
    let mut per_layer: BTreeMap<String, i64> = BTreeMap::new();
    for (i, track_edges) in edges.iter().enumerate() {
        let l = layer(i);
        let piece = || Link::Track {
            id: tracks[i].id.clone(),
            layer: l,
            width_nm: tracks[i].width_nm,
        };
        *per_layer
            .entry(super::file::CopperLayer::at(l, n).short())
            .or_default() += ryu_route::length::edges(track_edges);
        for (k, x) in track_edges.iter().enumerate() {
            match (x, splits.get(&(i, k))) {
                (Edge::Segment(sg), Some(ms)) => {
                    let mut pts = ms.clone();
                    let d2 = |p: &Point| {
                        let (dx, dy) = ((p.x - sg.a.x) as i128, (p.y - sg.a.y) as i128);
                        dx * dx + dy * dy
                    };
                    pts.sort_by_key(|p| (d2(p), p.x, p.y));
                    let chain: Vec<Point> = std::iter::once(sg.a)
                        .chain(pts)
                        .chain(std::iter::once(sg.b))
                        .collect();
                    for w in chain.windows(2) {
                        let (a, b) = (j.node(w[0], l), j.node(w[1], l));
                        j.link(a, b, edges_f(&[Edge::line(w[0], w[1])]), piece());
                    }
                }
                _ => {
                    let (a, b) = (j.node(x.start(), l), j.node(x.end(), l));
                    j.link(a, b, edges_f(std::slice::from_ref(x)), piece());
                }
            }
        }
    }
    for (q, m, l) in tees {
        let (a, b) = (j.node(q, l), j.node(m, l));
        if a != b {
            j.link(a, b, 0.0, Link::Joint);
        }
    }
    // Vias: a node on each layer of the span, barrels between, joined to
    // any track vertex inside the disc on that layer.
    let mut vias_nm = 0.0;
    for v in s.vias.iter().filter(|v| v.net == net) {
        for l in v.from..v.to {
            let (a, b) = (j.node(v.at, l), j.node(v.at, l + 1));
            let link = Link::Barrel {
                id: v.id.clone(),
                from: l,
                to: l + 1,
            };
            j.link(a, b, barrel(&z, l, l + 1), link);
        }
        vias_nm += barrel(&z, v.from, v.to);
        let r2 = (v.diameter_nm as i128 / 2).pow(2);
        let near: Vec<(Point, usize)> = ends
            .iter()
            .filter(|(x, y, l)| {
                (v.from..=v.to).contains(l)
                    && ((x - v.at.x) as i128).pow(2) + ((y - v.at.y) as i128).pow(2) <= r2
            })
            .map(|(x, y, l)| (Point::new(*x, *y), *l))
            .collect();
        for (p, l) in near {
            if p != v.at {
                let (a, b) = (j.node(p, l), j.node(v.at, l));
                j.link(a, b, 0.0, Link::Joint);
            }
        }
    }
    // Pads: a node each, joined to every track end inside its copper on a
    // layer it is on, and to a track vertex on its anchor (#1364).
    let opts = BodyOptions::default();
    let pads: Vec<usize> = (0..s.pads.len())
        .filter(|i| s.pads[*i].net.as_deref() == Some(net))
        .collect();
    let mut pad_nodes = Vec::new();
    for &pi in &pads {
        let p = &s.pads[pi];
        let body = Body::of_shape(&p.copper, &opts);
        let mut inside: Vec<usize> = ends
            .iter()
            .filter(|(x, y, l)| p.on(*l, n) && contains(&body, Point::new(*x, *y)) != Verdict::No)
            .map(|(x, y, l)| j.at[&(*x, *y, *l)])
            .collect();
        // A track passing through the pad: a vertex on its anchor. A
        // meander's or corner's vertex elsewhere in the pad still isn't
        // a way in.
        for k in verts
            .range((p.at.x, p.at.y, 0)..=(p.at.x, p.at.y, usize::MAX))
            .filter(|(_, _, l)| p.on(*l, n))
        {
            let i = j.at[k];
            if !inside.contains(&i) {
                inside.push(i);
            }
        }
        let me = j.g.add_node();
        pad_nodes.push((me, pi));
        for i in inside {
            j.link(me, i, 0.0, Link::Joint);
        }
    }
    NetGraph {
        g: j.g,
        links: j.links,
        pads: pad_nodes,
        per_layer,
        vias_nm,
    }
}

/// `drc_length` per class with a length rule, and `drc_pair_skew` per
/// pair with a skew rule. A board with neither judges nothing and costs
/// nothing (the buck's rule-change bar).
pub fn judge(s: &BoardShapes, stackup: &Stackup, board: &str, rules: &Rules) -> Vec<Finding> {
    let skews: Vec<(&String, &String, Resolved)> = rules
        .pair_of
        .iter()
        .filter(|(_, (_, pol))| *pol == crate::conn::Polarity::P)
        .filter_map(|(p, (q, _))| rules.pair_on(p, 0).skew_max.map(|r| (p, q, r)))
        .collect();
    if !rules.has_length_rules() && skews.is_empty() {
        return Vec::new();
    }
    let _stage = crate::profile::stage("drc.length");
    let mut out = Vec::new();
    let mut all: BTreeMap<String, NetLength> = BTreeMap::new();
    let mut got = |net: &str| -> NetLength {
        all.entry(net.to_owned())
            .or_insert_with(|| of_net(s, stackup, net))
            .clone()
    };
    // Classes with a length rule, in order; their nets in order.
    let mut by_class: BTreeMap<crate::id::Id, Vec<String>> = BTreeMap::new();
    for (net, c) in &rules.class_of {
        if rules
            .file
            .classes
            .get(c)
            .is_some_and(|x| x.length.is_some())
        {
            by_class.entry(c.clone()).or_default().push(net.clone());
        }
    }
    for (class, nets) in by_class {
        let rule = rules.file.classes[&class].length.expect("a length rule");
        let source = format!("class:{class}");
        let lens: Vec<(String, i64)> = nets
            .iter()
            .filter_map(|n| got(n).length_nm.map(|l| (n.clone(), l)))
            .collect();
        let longest = lens.iter().map(|x| x.1).max();
        for (net, l) in &lens {
            let mut hit = |bound: &str, target: i64| {
                out.push(finding(
                    Code::DrcLength,
                    Severity::Error,
                    board,
                    vec![format!("{board}:net:{net}")],
                    format!("net {net} is {l} nm long, {bound} {target} nm by class {class}"),
                    json!({"net": net, "length_nm": l, "bound": bound, "target_nm": target,
                           "gap_nm": (l - target).abs(), "rule": source}),
                ));
            };
            if let Some(max) = rule.max_nm
                && *l > max
            {
                hit("max", max);
            }
            if let Some(min) = rule.min_nm
                && *l < min
            {
                hit("min", min);
            }
            if let (Some(m), Some(top)) = (rule.match_nm, longest)
                && top - l > m
            {
                hit("match", top - m);
            }
        }
    }
    for (p, q, r) in skews {
        if let (Some(a), Some(b)) = (got(p).reached_nm, got(q).reached_nm)
            && (a - b).abs() > r.value
        {
            out.push(finding(
                Code::DrcPairSkew,
                Severity::Error,
                board,
                vec![format!("{board}:net:{p}"), format!("{board}:net:{q}")],
                format!(
                    "pair {p}/{q} differs in length by {} nm, over its {} nm",
                    (a - b).abs(),
                    r.value
                ),
                json!({"nets": [p, q], "skew_nm": (a - b).abs(), "rule_nm": r.value, "rule": r.source}),
            ));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::pairs::tests::track;
    use crate::board::shapes::{PadInfo, ViaInfo};

    fn square(at: [i64; 2]) -> ryu_board::shape::Shape {
        crate::board::controlled::tests::rect(
            at[0] - 300_000,
            at[1] - 300_000,
            at[0] + 300_000,
            at[1] + 300_000,
        )
    }

    pub(crate) fn pad_on(r: &str, net: &str, at: [i64; 2], top: bool, bottom: bool) -> PadInfo {
        PadInfo {
            joined: None,
            reference: r.into(),
            occurrence: String::new(),
            number: None,
            pad: String::new(),
            at: Point::new(at[0], at[1]),
            rotation_mdeg: 0,
            size: [600_000, 600_000],
            top,
            bottom,
            inner: false,
            net: Some(net.into()),
            copper: std::sync::Arc::new(square(at)),
            mask: [None, None],
            openings: Default::default(),
            connect: None,
            thermal: None,
            layers: Vec::new(),
            unused: Default::default(),
            hole: None,
        }
    }

    fn pad(r: &str, net: &str, at: [i64; 2]) -> PadInfo {
        pad_on(r, net, at, true, false)
    }

    pub(crate) fn via(id: &str, net: &str, at: [i64; 2], from: usize, to: usize) -> ViaInfo {
        ViaInfo {
            id: crate::id::Id::parse(id, "via").unwrap(),
            from,
            to,
            net: net.into(),
            at: Point::new(at[0], at[1]),
            drill_nm: 300_000,
            diameter_nm: 600_000,
            shape: std::sync::Arc::new(ryu_board::shape::Shape::default()),
            locked: false,
            layers: Vec::new(),
            diameters: Vec::new(),
            unused: Default::default(),
            mask: Default::default(),
        }
    }

    pub(crate) fn shapes(
        pads: Vec<PadInfo>,
        tracks: Vec<crate::board::shapes::TrackInfo>,
        vias: Vec<ViaInfo>,
    ) -> BoardShapes {
        let mut s = BoardShapes {
            pads,
            tracks,
            vias,
            copper_layers: 4,
            ..Default::default()
        };
        s.relayer();
        s
    }

    pub(crate) fn st() -> Stackup {
        crate::board::preset::jlc_4l_stackup()
    }

    /// Two-pad nets along y = 0, 2, 4 … mm, each `len` long.
    fn nets(lens: &[(&str, i64)]) -> BoardShapes {
        let mut pads = Vec::new();
        let mut tracks = Vec::new();
        for (k, (net, len)) in lens.iter().enumerate() {
            let y = 2_000_000 * k as i64;
            pads.push(pad(&format!("b:r{k}/1"), net, [0, y]));
            pads.push(pad(&format!("b:r{k}/2"), net, [*len, y]));
            tracks.push(track(
                &format!("t{k}"),
                net,
                0,
                &[[0, y], [*len, y]],
                200_000,
            ));
        }
        shapes(pads, tracks, vec![])
    }

    fn classed(lens: &[(&str, i64)], rule: crate::board::rules::LengthRule) -> Rules {
        let q = crate::id::Id::parse("qspi", "t").unwrap();
        let mut file = crate::board::rules::RulesFile::default();
        file.classes.insert(
            q.clone(),
            crate::board::rules::RuleSet {
                length: Some(rule),
                ..Default::default()
            },
        );
        Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(file),
            lens.iter()
                .map(|(n, _)| (n.to_string(), q.clone()))
                .collect(),
        )
    }

    #[test]
    fn a_class_matched_to_a_millimetre() {
        let lens = [("a", 7_000_000), ("b", 5_500_000)];
        let rule = crate::board::rules::LengthRule {
            match_nm: Some(1_000_000),
            ..Default::default()
        };
        let f = judge(&nets(&lens), &st(), "b", &classed(&lens, rule));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcLength);
        assert_eq!(f[0].details["bound"], "match");
        assert_eq!(f[0].details["target_nm"], 6_000_000);
        assert_eq!(f[0].details["gap_nm"], 500_000);
    }

    #[test]
    fn under_min_and_over_max() {
        let lens = [("a", 7_000_000), ("b", 1_000_000)];
        let rule = crate::board::rules::LengthRule {
            min_nm: Some(2_000_000),
            max_nm: Some(6_000_000),
            ..Default::default()
        };
        let f = judge(&nets(&lens), &st(), "b", &classed(&lens, rule));
        let bounds: Vec<_> = f
            .iter()
            .map(|x| x.details["bound"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(bounds, ["max", "min"]);
    }

    #[test]
    fn a_pairs_skew_over_its_rule() {
        let mut r = crate::board::pairs::tests::paired(crate::board::rules::RuleSet {
            pair: Some(crate::board::rules::PairRule {
                skew_max_nm: Some(100_000),
                ..Default::default()
            }),
            ..Default::default()
        });
        r.target_of.clear();
        let f = judge(
            &nets(&[("dp", 7_000_000), ("dn", 6_800_000)]),
            &st(),
            "b",
            &r,
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcPairSkew);
        assert_eq!(f[0].details["skew_nm"], 200_000);
    }

    #[test]
    fn a_board_without_length_rules_judges_nothing() {
        let r = Rules::plain(&crate::board::preset::JLC_4L);
        assert!(judge(&nets(&[("a", 1_000_000)]), &st(), "b", &r).is_empty());
    }

    #[test]
    fn a_two_pad_net_is_its_track() {
        let s = shapes(
            vec![
                pad("b:r1/1", "a", [0, 0]),
                pad("b:r2/1", "a", [5_000_000, 0]),
            ],
            vec![track(
                "t",
                "a",
                0,
                &[
                    [0, 0],
                    [2_000_000, 2_000_000],
                    [5_000_000, 2_000_000],
                    [5_000_000, 0],
                ],
                200_000,
            )],
            vec![],
        );
        let l = of_net(&s, &st(), "a");
        // 2·√2 mm + 3 mm + 2 mm.
        assert_eq!(l.length_nm, Some(7_828_427));
        assert!(!l.through_pour);
        assert_eq!(l.pairs.len(), 1);
    }

    #[test]
    fn a_via_adds_its_barrel() {
        let s = shapes(
            vec![
                pad_on("b:r1/1", "a", [0, 0], true, false),
                pad_on("b:r2/1", "a", [5_000_000, 0], false, true),
            ],
            vec![
                track("t1", "a", 0, &[[0, 0], [2_000_000, 0]], 200_000),
                track("t2", "a", 3, &[[2_000_000, 0], [5_000_000, 0]], 200_000),
            ],
            vec![via("v", "a", [2_000_000, 0], 0, 3)],
        );
        let l = of_net(&s, &st(), "a");
        assert_eq!(l.length_nm, Some(5_000_000 + 1_551_200));
        assert_eq!(l.vias_nm, 1_551_200);
    }

    #[test]
    fn a_tee_joins_where_a_track_ends_on_another() {
        let s = shapes(
            vec![
                pad("b:r1/1", "a", [0, 0]),
                pad("b:r2/1", "a", [4_000_000, 0]),
                pad("b:r3/1", "a", [1_000_000, 3_000_000]),
            ],
            vec![
                track("t", "a", 0, &[[0, 0], [4_000_000, 0]], 200_000),
                track(
                    "u",
                    "a",
                    0,
                    &[[1_000_000, 3_000_000], [1_000_000, 0]],
                    200_000,
                ),
            ],
            vec![],
        );
        let l = of_net(&s, &st(), "a");
        assert_eq!(l.length_nm, Some(6_000_000), "r3 to r2: 3 + 3 mm");
        assert_eq!(l.pairs.len(), 3);
    }

    #[test]
    fn an_unjoined_net_has_no_length() {
        let s = shapes(
            vec![
                pad("b:r1/1", "a", [0, 0]),
                pad("b:r2/1", "a", [5_000_000, 0]),
            ],
            vec![],
            vec![],
        );
        let l = of_net(&s, &st(), "a");
        assert_eq!(l.length_nm, None);
        assert!(!l.through_pour);
    }

    /// #1364: a track routed through a pad (a vertex on its anchor, as
    /// `--path U1/5 R9/2 R8/1` makes) enters it there: the net has a
    /// length, each pair its stretch.
    #[test]
    fn a_pad_met_mid_track_is_a_node_of_its_path() {
        let s = shapes(
            vec![
                pad("b:r1/1", "a", [0, 0]),
                pad("b:r2/1", "a", [3_000_000, 0]),
                pad("b:r3/1", "a", [3_000_000, 4_000_000]),
            ],
            vec![track(
                "t",
                "a",
                0,
                &[[0, 0], [3_000_000, 0], [3_000_000, 4_000_000]],
                200_000,
            )],
            vec![],
        );
        let l = of_net(&s, &st(), "a");
        assert_eq!(l.length_nm, Some(7_000_000), "{l:?}");
        let d: Vec<Option<i64>> = l.pairs.iter().map(|x| x.2).collect();
        // r1-r2, r1-r3, r2-r3.
        assert_eq!(
            d,
            [Some(3_000_000), Some(7_000_000), Some(4_000_000)],
            "{l:?}"
        );
    }

    /// A corner inside a pad but off its anchor is still no way in (a
    /// meander's vertex shortened the buck's path, ryueda 8.C).
    #[test]
    fn a_corner_off_a_pads_anchor_is_no_way_in() {
        let s = shapes(
            vec![
                pad("b:r1/1", "a", [0, 0]),
                pad("b:r2/1", "a", [3_000_000, 100_000]),
                pad("b:r3/1", "a", [3_000_000, 4_000_000]),
            ],
            vec![track(
                "t",
                "a",
                0,
                &[[0, 0], [3_000_000, 0], [3_000_000, 4_000_000]],
                200_000,
            )],
            vec![],
        );
        assert_eq!(of_net(&s, &st(), "a").length_nm, None);
    }
}
