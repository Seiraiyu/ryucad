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

use std::collections::{BTreeMap, BTreeSet};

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
    /// Each node's point and layer; `None` for a pad's own node (ryueda
    /// 16.F's phase).
    pub at: Vec<Option<(Point, usize)>>,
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

/// The speed of light in vacuum, metres a second.
pub const C_M_S: f64 = 299_792_458.0;

/// A net's delay (ryueda 16.F).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Delay {
    /// Its longest pad-to-pad delay, femtoseconds, rounded once.
    Known(i64),
    /// Some pads don't meet through its tracks and vias.
    Unrouted,
    /// A layer or dielectric its copper crosses has no line (no
    /// `er_ppm`): never guessed (7.B's rule).
    Uncertain(String),
}

/// Femtoseconds a nanometre takes at effective permittivity `eeff`.
fn fs_per_nm(eeff: f64) -> f64 {
    ryu_math::sqrt(eeff) * 1e6 / C_M_S
}

/// `net`'s delay: its graph's links weighted by time, each track's
/// length over its layer's phase velocity at its width (the stackup's
/// line, `mask` over the outer layers), each barrel's over the light
/// speed in the dielectric it crosses; the longest of its pad pairs'
/// quickest paths, rounded once to whole femtoseconds, as `of_net`'s
/// length is the longest of their shortest.
pub fn delay_of_net(
    s: &BoardShapes,
    stackup: &Stackup,
    mask: Option<super::preset::SolderMask>,
    net: &str,
) -> Delay {
    let ng = graph_of(s, stackup, net, false);
    let t = match timed(s.n(), stackup, mask, &ng) {
        Ok(t) => t,
        Err(at) => return Delay::Uncertain(at),
    };
    let nodes: Vec<usize> = ng.pads.iter().map(|x| x.0).collect();
    if nodes.len() < 2 {
        return Delay::Unrouted;
    }
    let pairs = t.pad_pairs(&nodes);
    if pairs.iter().any(|(_, d)| d.is_none()) {
        return Delay::Unrouted;
    }
    Delay::Known(pairs.iter().filter_map(|x| x.1).max().unwrap_or(0))
}

/// A net's graph weighted by time, femtoseconds (ryueda 16.F): each
/// track's link over its layer's phase velocity at its width, each
/// barrel's over the εr it crosses; the layer or pair of layers with no
/// line when one has none.
pub(crate) fn timed(
    n: usize,
    stackup: &Stackup,
    mask: Option<super::preset::SolderMask>,
    ng: &NetGraph,
) -> Result<Graph, String> {
    let names = super::stackup::names(n);
    // The εr between copper layers l and l+1: the thickness-weighted mean
    // of the dielectrics there (stackup::line's approximation), None when
    // one of them has none.
    let mut ers: Vec<Option<f64>> = Vec::new();
    let mut gap: Option<(f64, f64, bool)> = None;
    for x in &stackup.layers {
        match x {
            StackLayer::Copper { .. } => {
                if let Some((sum, th, known)) = gap.take() {
                    ers.push((known && th > 0.0).then(|| sum / th));
                }
                gap = Some((0.0, 0.0, true));
            }
            StackLayer::Dielectric {
                thickness_nm,
                er_ppm,
                ..
            } => {
                if let Some((sum, th, known)) = gap.as_mut() {
                    match er_ppm {
                        Some(e) => {
                            *sum += *e as f64 / 1e6 * *thickness_nm as f64;
                            *th += *thickness_nm as f64;
                        }
                        None => *known = false,
                    }
                }
            }
        }
    }
    let mut t = Graph::new(ng.g.len());
    for (&(a, b), (link, len)) in &ng.links {
        let w = match link {
            Link::Track {
                layer, width_nm, ..
            } => {
                let Ok(geo) = super::stackup::line(stackup, *layer, mask) else {
                    return Err(names[*layer].clone());
                };
                let (_, line) = geo.single_line(*width_nm as f64);
                len * fs_per_nm(line.eeff)
            }
            Link::Barrel { from, to, .. } => {
                let Some(Some(er)) = ers.get((*from).min(*to)) else {
                    return Err(format!("{}-{}", names[*from], names[*to]));
                };
                len * fs_per_nm(*er)
            }
            Link::Joint => 0.0,
        };
        t.edge(a, b, w);
    }
    Ok(t)
}

/// `drc_pair_phase` (ryueda 16.F), a warning: each pair with
/// `phase_max_ps` timed from its start (P's first pad, and N's pad
/// nearest it), and at each node of P's copper the other half's nearest
/// node on its layer within two pitches, where both halves turn; the
/// worst difference of their delays from the start, over the maximum, is
/// one finding there. The static phase is the end-to-end skew
/// (`skew_max_nm`); this is the dynamic one. A pair whose delays are
/// uncertain is `drc_delay`'s to say, not judged here.
fn phases(s: &BoardShapes, stackup: &Stackup, board: &str, rules: &Rules) -> Vec<Finding> {
    let mut out = Vec::new();
    let mask = rules.preset.solder_mask;
    let d2 = |a: Point, b: Point| {
        let (dx, dy) = ((a.x - b.x) as i128, (a.y - b.y) as i128);
        dx * dx + dy * dy
    };
    for (p, (q, pol)) in &rules.pair_of {
        if *pol != crate::conn::Polarity::P {
            continue;
        }
        let r = rules.pair_on(p, 0);
        let Some(max) = r.phase_max else {
            continue;
        };
        let reach = 2 * (r.gap.value + r.width.value) as i128;
        let (gp, gq) = (
            graph_of(s, stackup, p, false),
            graph_of(s, stackup, q, false),
        );
        let (Ok(tp), Ok(tq)) = (
            timed(s.n(), stackup, mask, &gp),
            timed(s.n(), stackup, mask, &gq),
        ) else {
            continue;
        };
        let Some(&(sp, pi)) = gp.pads.first() else {
            continue;
        };
        let start = s.pads[pi].at;
        let Some(&(sq, _)) = gq
            .pads
            .iter()
            .min_by_key(|(node, i)| (d2(s.pads[*i].at, start), *node))
        else {
            continue;
        };
        let (dp, dq) = (tp.from(sp), tq.from(sq));
        let mut worst: Option<(i64, Point)> = None;
        for (u, at) in gp.at.iter().enumerate() {
            let (Some((pt, l)), Some(t1)) = (at, dp[u]) else {
                continue;
            };
            let near = gq
                .at
                .iter()
                .enumerate()
                .filter_map(|(v, x)| {
                    let (qp, ql) = x.as_ref()?;
                    let t2 = dq[v]?;
                    let d = d2(*qp, *pt);
                    (ql == l && d <= reach * reach).then_some((d, v, t2))
                })
                .min_by_key(|x| (x.0, x.1));
            let Some((_, _, t2)) = near else {
                continue;
            };
            let fs = (t1 - t2).abs().round() as i64;
            if worst.is_none_or(|w| fs > w.0) {
                worst = Some((fs, *pt));
            }
        }
        if let Some((fs, at)) = worst
            && fs > max.value * 1000
        {
            out.push(finding(
                Code::DrcPairPhase,
                Severity::Warning,
                board,
                vec![format!("{board}:net:{p}"), format!("{board}:net:{q}")],
                format!(
                    "pair {p}/{q} is {:.3} ps out of phase at ({}, {}) mm, over its {} ps",
                    fs as f64 / 1000.0,
                    at.x as f64 / 1e6,
                    at.y as f64 / 1e6,
                    max.value
                ),
                json!({"pair": format!("{p}/{q}"), "nets": [p, q], "phase_ps": fs as f64 / 1000.0,
                       "max_ps": max.value, "at": [at.x, at.y], "rule": max.source}),
            ));
        }
    }
    out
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
    let of = NetItems {
        tracks: s.tracks.iter().filter(|t| t.net == net).collect(),
        vias: s.vias.iter().filter(|v| v.net == net).collect(),
        pads: (0..s.pads.len())
            .filter(|i| s.pads[*i].net.as_deref() == Some(net))
            .collect(),
    };
    graph_with(s, stackup, &of, vias_on_segments)
}

/// A net's copper in the shapes' order, its pads by index: gathered once
/// for every net judged, where a rule asks about them all (ryueda 16.H).
#[derive(Default)]
pub(crate) struct NetItems<'a> {
    pub tracks: Vec<&'a super::shapes::TrackInfo>,
    pub vias: Vec<&'a super::shapes::ViaInfo>,
    pub pads: Vec<usize>,
}

/// [`graph_of`] the net whose copper is `of`.
pub(crate) fn graph_with(
    s: &BoardShapes,
    stackup: &Stackup,
    of: &NetItems,
    vias_on_segments: bool,
) -> NetGraph {
    let n = s.n();
    let z = depths_of(stackup);
    let mut j = Joints {
        g: Graph::new(0),
        at: BTreeMap::new(),
        links: BTreeMap::new(),
    };
    let tracks = &of.tracks;
    // Each track's box: an end outside it is on none of its segments.
    let boxes: Vec<_> = tracks.iter().map(|t| t.shape.bounds()).collect();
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
                let off = boxes[k].is_some_and(|b| {
                    q.x < b.min.x || q.x > b.max.x || q.y < b.min.y || q.y > b.max.y
                });
                if i == k || off || layer(k) != layer(i) {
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
    for v in of.vias.iter().filter(|_| vias_on_segments) {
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
    for v in &of.vias {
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
    let mut pad_nodes = Vec::new();
    for &pi in &of.pads {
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
    let mut at = vec![None; j.g.len()];
    for (&(x, y, l), &i) in &j.at {
        at[i] = Some((Point::new(x, y), l));
    }
    NetGraph {
        g: j.g,
        links: j.links,
        pads: pad_nodes,
        at,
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
    if !rules.has_length_rules()
        && skews.is_empty()
        && rules.file.match_groups.is_empty()
        && !rules.sets(|x| x.pair.is_some_and(|p| p.phase_max_ps.is_some()))
    {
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
    out.extend(delays(s, stackup, board, rules));
    out.extend(groups(s, stackup, board, rules, &mut got));
    out.extend(phases(s, stackup, board, rules));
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

/// Match groups (ryueda 16.F): each member within its group's tolerance
/// of the group's longest, by length (`drc_length`) and by delay
/// (`drc_delay`), each finding with its `group`; a pair counts its longer
/// half. Members are the board's nets the group names; what the design
/// lacks is the rules file's fault (`rules::members`), not a finding.
fn groups(
    s: &BoardShapes,
    stackup: &Stackup,
    board: &str,
    rules: &Rules,
    got: &mut dyn FnMut(&str) -> NetLength,
) -> Vec<Finding> {
    use super::rules::Member;
    let mut out = Vec::new();
    if rules.file.match_groups.is_empty() {
        return out;
    }
    let nets = nets_of(s);
    let mask = rules.preset.solder_mask;
    for (id, g) in &rules.file.match_groups {
        let at = format!("/match_groups/{id}");
        let (members, _) = super::rules::members(g, &nets, &rules.pair_of, &at);
        let source = format!("group:{id}");
        // (the net reported, its objects, the value)
        let judge = |code: Code, vals: Vec<(String, Vec<String>, i64)>, tol: i64| {
            let mut found = Vec::new();
            let Some(top) = vals.iter().map(|x| x.2).max() else {
                return found;
            };
            for (net, objects, v) in vals {
                if top - v <= tol {
                    continue;
                }
                let (message, details) = if code == Code::DrcLength {
                    (
                        format!(
                            "net {net} is {v} nm long, {} nm short of match group {id}'s longest, over its {tol} nm",
                            top - v
                        ),
                        json!({"net": net, "length_nm": v, "bound": "match", "target_nm": top - tol,
                               "gap_nm": top - tol - v, "rule": source, "group": id}),
                    )
                } else {
                    let ps = |fs: i64| fs as f64 / 1000.0;
                    (
                        format!(
                            "net {net}'s delay is {:.3} ps, {:.3} ps quicker than match group {id}'s slowest, over its {} ps",
                            ps(v),
                            ps(top - v),
                            tol / 1000
                        ),
                        json!({"net": net, "delay_ps": ps(v), "bound": "match", "match_ps": tol / 1000,
                               "rule": source, "group": id}),
                    )
                };
                found.push(finding(
                    code,
                    Severity::Error,
                    board,
                    objects,
                    message,
                    details,
                ));
            }
            found
        };
        let objects = |nets: &[&String]| -> Vec<String> {
            nets.iter().map(|n| format!("{board}:net:{n}")).collect()
        };
        if let Some(tol) = g.tolerance_nm {
            let mut vals = Vec::new();
            for m in &members {
                match m {
                    Member::Net(n) => {
                        if let Some(l) = got(n).length_nm {
                            vals.push((n.clone(), objects(&[n]), l));
                        }
                    }
                    Member::Pair(p, q) => {
                        let (a, b) = (got(p).length_nm, got(q).length_nm);
                        if let (Some(a), Some(b)) = (a, b) {
                            let n = if a >= b { p } else { q };
                            vals.push((n.clone(), objects(&[p, q]), a.max(b)));
                        }
                    }
                }
            }
            out.extend(judge(Code::DrcLength, vals, tol));
        }
        if let Some(tol) = g.tolerance_ps {
            let mut vals = Vec::new();
            for m in &members {
                let halves: Vec<&String> = match m {
                    Member::Net(n) => vec![n],
                    Member::Pair(p, q) => vec![p, q],
                };
                let mut best: Option<(&String, i64)> = None;
                let mut whole = true;
                for n in &halves {
                    match delay_of_net(s, stackup, mask, n) {
                        Delay::Known(fs) => {
                            if best.is_none_or(|b| fs > b.1) {
                                best = Some((n, fs));
                            }
                        }
                        Delay::Unrouted => whole = false,
                        Delay::Uncertain(at) => {
                            whole = false;
                            out.push(finding(
                                Code::DrcDelay,
                                Severity::Error,
                                board,
                                vec![format!("{board}:net:{n}")],
                                format!("net {n}'s delay is uncertain: {at} has no line (give its dielectric er_ppm)"),
                                json!({"net": n, "uncertain": true, "at": at, "rule": source, "group": id}),
                            ));
                        }
                    }
                }
                if whole && let Some((n, fs)) = best {
                    vals.push((n.clone(), objects(&halves), fs));
                }
            }
            out.extend(judge(Code::DrcDelay, vals, tol * 1000));
        }
    }
    out
}

/// The nets `s` has any pad, track or via of.
fn nets_of(s: &BoardShapes) -> BTreeSet<String> {
    s.pads
        .iter()
        .filter_map(|p| p.net.clone())
        .chain(s.tracks.iter().map(|t| t.net.clone()))
        .chain(s.vias.iter().map(|v| v.net.clone()))
        .collect()
}

/// `route_via_match` (ryueda 16.K, #2384): the routed nets of a match
/// group or of a class whose rule says `vias_match` hold the same number
/// of vias, a pair's halves counting as a net each; one warning a group
/// or class, naming every net's count. A net in `open`, or one with
/// fewer than two pads, isn't routed yet and isn't judged. Whole-board,
/// as `drc::via_counts` is.
pub(crate) fn via_match(
    s: &BoardShapes,
    open: &BTreeSet<&str>,
    board: &str,
    rules: &Rules,
) -> Vec<Finding> {
    let mut sets: Vec<(String, String, BTreeSet<String>)> = Vec::new();
    let asks = |g: Option<bool>| g == Some(true);
    if rules.file.match_groups.values().any(|g| asks(g.vias_match)) {
        let nets = nets_of(s);
        for (id, g) in &rules.file.match_groups {
            if !asks(g.vias_match) {
                continue;
            }
            let at = format!("/match_groups/{id}");
            let (members, _) = super::rules::members(g, &nets, &rules.pair_of, &at);
            let of = members
                .into_iter()
                .flat_map(|m| match m {
                    super::rules::Member::Net(n) => vec![n],
                    super::rules::Member::Pair(p, q) => vec![p, q],
                })
                .collect();
            sets.push((format!("match group {id}"), format!("group:{id}"), of));
        }
    }
    for (id, c) in &rules.file.classes {
        if asks(c.length.and_then(|l| l.vias_match)) {
            let of = rules.class_of.iter().filter(|(_, c)| *c == id);
            let of = of.map(|(n, _)| n.clone()).collect();
            sets.push((format!("class {id}"), format!("class:{id}"), of));
        }
    }
    if sets.is_empty() {
        return Vec::new();
    }
    let (mut pads, mut vias) = (BTreeMap::new(), BTreeMap::new());
    for net in s.pads.iter().filter_map(|p| p.net.as_deref()) {
        *pads.entry(net).or_insert(0usize) += 1;
    }
    for v in &s.vias {
        *vias.entry(v.net.as_str()).or_insert(0usize) += 1;
    }
    let mut out = Vec::new();
    for (what, source, nets) in sets {
        let counts: Vec<(&str, usize)> = nets
            .iter()
            .map(String::as_str)
            .filter(|n| !open.contains(n) && pads.get(n).is_some_and(|k| *k >= 2))
            .map(|n| (n, vias.get(n).copied().unwrap_or(0)))
            .collect();
        if counts.windows(2).all(|w| w[0].1 == w[1].1) {
            continue;
        }
        let said: Vec<String> = counts.iter().map(|(n, k)| format!("{n} {k}")).collect();
        let by_net: serde_json::Map<String, serde_json::Value> = counts
            .iter()
            .map(|(n, k)| ((*n).to_owned(), json!(k)))
            .collect();
        out.push(finding(
            Code::RouteViaMatch,
            Severity::Warning,
            board,
            counts
                .iter()
                .map(|(n, _)| format!("{board}:net:{n}"))
                .collect(),
            format!(
                "{what}'s nets hold different numbers of vias: {}",
                said.join(", ")
            ),
            json!({"vias": by_net, "rule": source, "rule_kind": "vias_match"}),
        ));
    }
    out
}

/// `drc_delay` (ryueda 16.F): each class's length rule's delays, judged
/// as its lengths are, in whole femtoseconds; a net whose delay is
/// uncertain is a finding saying so (`uncertain: true`), never guessed.
fn delays(s: &BoardShapes, stackup: &Stackup, board: &str, rules: &Rules) -> Vec<Finding> {
    let mut by_class: BTreeMap<crate::id::Id, Vec<String>> = BTreeMap::new();
    for (net, c) in &rules.class_of {
        if rules
            .file
            .classes
            .get(c)
            .and_then(|x| x.length)
            .is_some_and(|l| l.has_delay())
        {
            by_class.entry(c.clone()).or_default().push(net.clone());
        }
    }
    let mask = rules.preset.solder_mask;
    let mut out = Vec::new();
    for (class, nets) in by_class {
        let rule = rules.file.classes[&class].length.expect("a length rule");
        let source = format!("class:{class}");
        let mut known: Vec<(String, i64)> = Vec::new();
        for net in &nets {
            match delay_of_net(s, stackup, mask, net) {
                Delay::Known(fs) => known.push((net.clone(), fs)),
                Delay::Unrouted => {}
                Delay::Uncertain(at) => out.push(finding(
                    Code::DrcDelay,
                    Severity::Error,
                    board,
                    vec![format!("{board}:net:{net}")],
                    format!("net {net}'s delay is uncertain: {at} has no line (give its dielectric er_ppm)"),
                    json!({"net": net, "uncertain": true, "at": at, "rule": source}),
                )),
            }
        }
        let slowest = known.iter().map(|x| x.1).max();
        let ps = |fs: i64| fs as f64 / 1000.0;
        for (net, fs) in &known {
            let mut hit = |bound: &str, key: &str, target_ps: i64| {
                out.push(finding(
                    Code::DrcDelay,
                    Severity::Error,
                    board,
                    vec![format!("{board}:net:{net}")],
                    format!(
                        "net {net}'s delay is {:.3} ps, {bound} {target_ps} ps by class {class}",
                        ps(*fs)
                    ),
                    json!({"net": net, "delay_ps": ps(*fs), "bound": bound, key: target_ps, "rule": source}),
                ));
            };
            if let Some(max) = rule.delay_max_ps
                && *fs > max * 1000
            {
                hit("max", "max_ps", max);
            }
            if let Some(min) = rule.delay_min_ps
                && *fs < min * 1000
            {
                hit("min", "min_ps", min);
            }
            if let (Some(m), Some(top)) = (rule.delay_match_ps, slowest)
                && top - fs > m * 1000
            {
                hit("match", "match_ps", m);
            }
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
            testpoint: None,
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

    /// ryueda 16.F: a net's delay is its tracks' lengths over their
    /// layers' phase velocities and its barrels' over the dielectric's,
    /// rounded once to femtoseconds.
    #[test]
    fn a_nets_delay_sums_its_layers_and_vias() {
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
        let mask = crate::board::preset::JLC_4L.solder_mask;
        let eeff = |l: usize| {
            crate::board::stackup::line(&st(), l, mask)
                .unwrap()
                .single_line(200_000.0)
                .1
                .eeff
        };
        let z = depths_of(&st());
        let want = 2_000_000.0 * fs_per_nm(eeff(0))
            + barrel(&z, 0, 1) * fs_per_nm(4.4)
            + barrel(&z, 1, 2) * fs_per_nm(4.6)
            + barrel(&z, 2, 3) * fs_per_nm(4.4)
            + 3_000_000.0 * fs_per_nm(eeff(3));
        let Delay::Known(fs) = delay_of_net(&s, &st(), mask, "a") else {
            panic!("a routed net has a delay")
        };
        assert!((fs as f64 - want).abs() <= 1.0, "{fs} against {want}");
        // About 6 ps a millimetre on FR-4: 6.55 mm of copper.
        assert!((35_000..45_000).contains(&fs), "{fs}");
        let open = shapes(
            vec![
                pad("b:r1/1", "a", [0, 0]),
                pad("b:r2/1", "a", [5_000_000, 0]),
            ],
            vec![],
            vec![],
        );
        assert_eq!(delay_of_net(&open, &st(), mask, "a"), Delay::Unrouted);
    }

    /// A class's delay bound, a picosecond either side of a net's delay.
    #[test]
    fn a_net_over_its_delay_is_drc_delay() {
        let lens = [("a", 10_000_000)];
        let mask = crate::board::preset::JLC_4L.solder_mask;
        let Delay::Known(fs) = delay_of_net(&nets(&lens), &st(), mask, "a") else {
            panic!("routed")
        };
        let ps = fs / 1000;
        let judged = |rule| judge(&nets(&lens), &st(), "b", &classed(&lens, rule));
        let under = judged(crate::board::rules::LengthRule {
            delay_max_ps: Some(ps - 1),
            ..Default::default()
        });
        assert_eq!(under.len(), 1, "{under:?}");
        assert_eq!(under[0].code, Code::DrcDelay);
        assert_eq!(under[0].details["bound"], "max");
        assert_eq!(under[0].details["max_ps"], ps - 1);
        assert_eq!(under[0].details["rule"], "class:qspi");
        assert!(
            judged(crate::board::rules::LengthRule {
                delay_max_ps: Some(ps + 1),
                ..Default::default()
            })
            .is_empty()
        );
        let short = judged(crate::board::rules::LengthRule {
            delay_min_ps: Some(ps + 2),
            ..Default::default()
        });
        assert_eq!(short.len(), 1, "{short:?}");
        assert_eq!(short[0].details["bound"], "min");
    }

    fn grouped(lens: &[(&str, i64)], g: crate::board::rules::MatchGroup) -> Rules {
        let mut file = crate::board::rules::RulesFile::default();
        file.match_groups
            .insert(crate::id::Id::parse("dq", "group").unwrap(), g);
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(file),
            Default::default(),
        );
        // Each net its own class: the group spans them.
        for (k, (n, _)) in lens.iter().enumerate() {
            r.class_of.insert(
                n.to_string(),
                crate::id::Id::parse(&format!("c{k}"), "class").unwrap(),
            );
        }
        r
    }

    /// #2384: a group's, a pair's and a class's nets with as many vias
    /// each are clean; one more on any is one warning naming every count;
    /// an open net and one with a single pad aren't judged.
    #[test]
    fn a_groups_nets_have_the_same_vias() {
        let lens = [("a", 5_000_000), ("b", 5_000_000), ("c", 5_000_000)];
        let board = |vias: &[&str]| {
            let mut s = nets(&lens);
            for (k, n) in vias.iter().enumerate() {
                s.vias.push(via(&format!("v{k}"), n, [1_000_000, 0], 0, 1));
            }
            s
        };
        let of = |s: &BoardShapes, open: &[&str], r: &Rules| {
            let f = via_match(s, &open.iter().copied().collect(), "b", r);
            f.iter()
                .map(|f| (f.details["vias"].clone(), f.refs.clone()))
                .collect::<Vec<_>>()
        };
        let every = |on: Option<bool>| {
            grouped(
                &lens,
                crate::board::rules::MatchGroup {
                    nets: vec!["a".into(), "b".into(), "c".into()],
                    tolerance_nm: Some(0),
                    vias_match: on,
                    ..Default::default()
                },
            )
        };
        let r = every(Some(true));
        assert!(of(&board(&[]), &[], &r).is_empty());
        assert!(of(&board(&["a", "b", "c"]), &[], &r).is_empty());
        let one = board(&["a", "b", "c", "b"]);
        let f = via_match(&one, &BTreeSet::new(), "b", &r);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::RouteViaMatch);
        assert_eq!(f[0].severity, Severity::Warning);
        assert_eq!(f[0].refs, ["b:net:a", "b:net:b", "b:net:c"]);
        assert_eq!(f[0].details["vias"], json!({"a": 1, "b": 2, "c": 1}));
        assert_eq!(f[0].details["rule"], "group:dq");
        // Off, and never said: nothing.
        for on in [None, Some(false)] {
            assert!(of(&one, &[], &every(on)).is_empty());
        }
        // The odd one open, or with one pad so far.
        assert!(of(&one, &["b"], &r).is_empty());
        let mut single = one.clone();
        let at = single
            .pads
            .iter()
            .position(|p| p.net.as_deref() == Some("b"));
        single.pads.remove(at.unwrap());
        assert!(of(&single, &[], &r).is_empty());
        // A pair by one name: each half a net.
        let mut r = grouped(
            &lens,
            crate::board::rules::MatchGroup {
                pairs: vec!["a".into()],
                vias_match: Some(true),
                ..Default::default()
            },
        );
        r.pair_of
            .insert("a".into(), ("b".into(), crate::conn::Polarity::P));
        r.pair_of
            .insert("b".into(), ("a".into(), crate::conn::Polarity::N));
        assert_eq!(of(&one, &[], &r)[0].0, json!({"a": 1, "b": 2}));
        assert!(of(&board(&["a", "b", "c", "c"]), &[], &r).is_empty());
        // A class.
        let r = classed(
            &lens,
            crate::board::rules::LengthRule {
                vias_match: Some(true),
                ..Default::default()
            },
        );
        let f = via_match(&one, &BTreeSet::new(), "b", &r);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["rule"], "class:qspi");
        assert!(of(&board(&["a", "b", "c"]), &[], &r).is_empty());
    }

    /// ryueda 16.F: a match group spans classes; a micron over its
    /// tolerance is a finding, by length and by delay.
    #[test]
    fn a_match_group_spans_classes() {
        let lens = [("a", 5_000_000), ("b", 6_000_001), ("c", 5_000_001)];
        let g = crate::board::rules::MatchGroup {
            nets: vec!["a".into(), "b".into(), "c".into()],
            tolerance_nm: Some(1_000_000),
            ..Default::default()
        };
        let f = judge(&nets(&lens), &st(), "b", &grouped(&lens, g.clone()));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcLength);
        assert_eq!(f[0].details["net"], "a");
        assert_eq!(f[0].details["group"], "dq");
        assert_eq!(f[0].details["gap_nm"], 1);
        assert_eq!(f[0].details["rule"], "group:dq");
        // By delay: 1 mm of top copper is about 6 ps, so 1 ps holds
        // neither a nor c to b.
        let by_delay = crate::board::rules::MatchGroup {
            tolerance_nm: None,
            tolerance_ps: Some(1),
            ..g
        };
        let f = judge(&nets(&lens), &st(), "b", &grouped(&lens, by_delay));
        let late: Vec<_> = f.iter().map(|x| x.details["net"].clone()).collect();
        assert_eq!(late, ["a", "c"], "{f:?}");
        assert!(
            f.iter()
                .all(|x| x.code == Code::DrcDelay && x.details["group"] == "dq")
        );
    }

    /// ryueda 16.F: a pair in a match group counts its longer half.
    #[test]
    fn a_pair_in_a_group_counts_its_longer_half() {
        let lens = [("dp", 7_000_000), ("dn", 6_800_000), ("c", 6_850_000)];
        let mut r = grouped(
            &lens,
            crate::board::rules::MatchGroup {
                nets: vec!["c".into()],
                pairs: vec!["dn".into()],
                tolerance_nm: Some(100_000),
                ..Default::default()
            },
        );
        r.pair_of
            .insert("dp".into(), ("dn".into(), crate::conn::Polarity::P));
        r.pair_of
            .insert("dn".into(), ("dp".into(), crate::conn::Polarity::N));
        let f = judge(&nets(&lens), &st(), "b", &r);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["net"], "c");
        assert_eq!(f[0].details["target_nm"], 6_900_000, "dp's 7 mm less 0.1");
    }

    /// ryueda 16.F: a match group naming a pair the design doesn't pair,
    /// a pattern matching nothing, or a net twice is a fault of the file
    /// at its pointer.
    #[test]
    fn a_group_naming_a_missing_pair_is_a_fault() {
        let nets: std::collections::BTreeSet<String> = ["d0", "d1", "dp", "dn"]
            .iter()
            .map(|x| x.to_string())
            .collect();
        let mut pair_of = BTreeMap::new();
        pair_of.insert("dp".to_owned(), ("dn".to_owned(), crate::conn::Polarity::P));
        pair_of.insert("dn".to_owned(), ("dp".to_owned(), crate::conn::Polarity::N));
        let g = crate::board::rules::MatchGroup {
            nets: vec!["d*".into(), "d0".into(), "clk*".into()],
            pairs: vec!["usb".into(), "dn".into()],
            tolerance_nm: Some(1),
            ..Default::default()
        };
        let (members, faults) =
            crate::board::rules::members(&g, &nets, &pair_of, "/match_groups/dq");
        let got: Vec<(Code, String)> = faults
            .iter()
            .map(|f| {
                (
                    f.error.code,
                    f.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                (Code::InvalidDocument, "/match_groups/dq/nets/1".to_owned()),
                (Code::BoardNetNotFound, "/match_groups/dq/nets/2".to_owned()),
                (
                    Code::BoardNetNotFound,
                    "/match_groups/dq/pairs/0".to_owned()
                ),
                (Code::InvalidDocument, "/match_groups/dq/pairs/1".to_owned()),
                (Code::InvalidDocument, "/match_groups/dq/pairs/1".to_owned()),
            ]
        );
        use crate::board::rules::Member;
        assert_eq!(
            members,
            ["d0", "d1", "dn", "dp"].map(|n| Member::Net(n.to_owned()))
        );
        // A pair alone is P first.
        let alone = crate::board::rules::MatchGroup {
            pairs: vec!["dn".into()],
            tolerance_nm: Some(1),
            ..Default::default()
        };
        let (m, f) = crate::board::rules::members(&alone, &nets, &pair_of, "/g");
        assert!(f.is_empty());
        assert_eq!(m, [Member::Pair("dp".into(), "dn".into())]);
    }

    /// ryueda 16.F: a pair turning left then right, each half on the
    /// inside of one turn, is matched at its ends but 0.3 mm apart in
    /// length at each turn: out of phase there.
    #[test]
    fn a_pair_out_of_phase_mid_route_but_matched_at_its_ends_is_drc_pair_phase() {
        let s = shapes(
            vec![
                pad("b:j1/1", "dp", [0, 300_000]),
                pad("b:j2/1", "dp", [10_000_000, 5_300_000]),
                pad("b:j1/2", "dn", [0, 0]),
                pad("b:j2/2", "dn", [10_000_000, 5_000_000]),
            ],
            vec![
                track(
                    "p",
                    "dp",
                    0,
                    &[
                        [0, 300_000],
                        [4_700_000, 300_000],
                        [4_700_000, 5_300_000],
                        [10_000_000, 5_300_000],
                    ],
                    100_000,
                ),
                track(
                    "n",
                    "dn",
                    0,
                    &[
                        [0, 0],
                        [5_000_000, 0],
                        [5_000_000, 5_000_000],
                        [10_000_000, 5_000_000],
                    ],
                    100_000,
                ),
            ],
            vec![],
        );
        let rules = |phase_max_ps| {
            let mut r = crate::board::pairs::tests::paired(crate::board::rules::RuleSet {
                pair: Some(crate::board::rules::PairRule {
                    gap_nm: Some(200_000),
                    width_nm: Some(100_000),
                    phase_max_ps: Some(phase_max_ps),
                    ..Default::default()
                }),
                ..Default::default()
            });
            r.target_of.clear();
            r
        };
        // Both 15 mm: no skew, but 0.3 mm (about 1.8 ps) apart at a turn.
        assert_eq!(of_net(&s, &st(), "dp").length_nm, Some(15_000_000));
        assert_eq!(of_net(&s, &st(), "dn").length_nm, Some(15_000_000));
        let f = judge(&s, &st(), "b", &rules(1));
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcPairPhase);
        assert_eq!(f[0].severity, Severity::Warning);
        let ps = f[0].details["phase_ps"].as_f64().unwrap();
        assert!((1.5..2.2).contains(&ps), "{ps}");
        let at = &f[0].details["at"];
        assert!(
            at == &json!([4_700_000, 300_000]) || at == &json!([4_700_000, 5_300_000]),
            "{at}"
        );
        assert!(judge(&s, &st(), "b", &rules(2)).is_empty());
    }

    /// A dielectric without εr leaves the delay uncertain: a finding
    /// saying so, never a guess.
    #[test]
    fn a_layer_without_er_is_uncertain() {
        let lens = [("a", 10_000_000)];
        let mut stack = st();
        for l in &mut stack.layers {
            if let StackLayer::Dielectric { er_ppm, .. } = l {
                *er_ppm = None;
                break;
            }
        }
        assert_eq!(
            delay_of_net(&nets(&lens), &stack, None, "a"),
            Delay::Uncertain("copper.top".to_owned())
        );
        let f = judge(
            &nets(&lens),
            &stack,
            "b",
            &classed(
                &lens,
                crate::board::rules::LengthRule {
                    delay_max_ps: Some(1_000),
                    ..Default::default()
                },
            ),
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcDelay);
        assert_eq!(f[0].details["uncertain"], true);
        assert_eq!(f[0].details["at"], "copper.top");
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
