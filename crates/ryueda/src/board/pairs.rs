//! Differential pairs judged (design 1036, ryueda 8.C): where a pair's
//! halves run side by side (coupled: their edges within twice the pair's
//! gap), their gap against the rules (`drc_pair_gap`, judged only where
//! a rule or a target sets the gap); the length where they don't,
//! against `uncoupled_max_nm` (`drc_pair_uncoupled`). Judged on the
//! routed copper whatever wrote it. A board with no pair intent judges
//! nothing and costs nothing (the buck's rule-change bar).

use ryu_board::geom::{Arc, Edge, Point};
use serde_json::json;

use super::drc::{Finding, finding};
use super::rules::Rules;
use super::shapes::{BoardShapes, TrackInfo};
use crate::error::Code;
use crate::fault::Severity;

/// Two halves' tracks running side by side on one layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    pub a: crate::id::Id,
    pub b: crate::id::Id,
    pub layer: usize,
    /// Edge to edge, nanometres, rounded once: the coupled stretch's gap
    /// furthest from the rule.
    pub gap_nm: i64,
    /// How far they run side by side, along the first.
    pub length_nm: i64,
}

/// A track's edges: its stroke's path.
pub fn edges(t: &TrackInfo) -> Vec<Edge> {
    t.shape
        .parts
        .iter()
        .filter_map(|p| match &p.piece {
            ryu_board::shape::Piece::Stroke(s) => Some(s.path.clone()),
            _ => None,
        })
        .flatten()
        .collect()
}

fn len(a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy)
}

/// Two segments' coupling: exactly parallel, overlapping along the
/// first; their edges' distance (centres less `half`) and the overlap.
fn segments(p1: Point, p2: Point, q1: Point, q2: Point, half: f64) -> Option<(f64, f64)> {
    let (dx, dy) = ((p2.x - p1.x) as i128, (p2.y - p1.y) as i128);
    let (ex, ey) = ((q2.x - q1.x) as i128, (q2.y - q1.y) as i128);
    if dx * ey - dy * ex != 0 {
        return None;
    }
    let l = len(p1, p2);
    if l == 0.0 {
        return None;
    }
    let cross = (dx * (q1.y - p1.y) as i128 - dy * (q1.x - p1.x) as i128) as f64;
    let centres = cross.abs() / l;
    let t = |q: Point| ((q.x - p1.x) as f64 * dx as f64 + (q.y - p1.y) as f64 * dy as f64) / l;
    let (t1, t2) = (t(q1), t(q2));
    let lo = t1.min(t2).max(0.0);
    let hi = t1.max(t2).min(l);
    (hi > lo).then_some((centres - half, hi - lo))
}

/// Two arcs' coupling: concentric (within 16 nm, as a pair's arcs through
/// rounded points are), overlapping in angle.
fn arcs(a: &Arc, b: &Arc, half: f64) -> Option<(f64, f64)> {
    if (a.centre.x - b.centre.x).abs() > 16 || (a.centre.y - b.centre.y).abs() > 16 {
        return None;
    }
    // Each as a counterclockwise interval of angle [s, s + |sweep|].
    let span = |x: &Arc| {
        let ang = |p: Point| ryu_math::atan2((p.y - x.centre.y) as f64, (p.x - x.centre.x) as f64);
        let sw = x.sweep();
        let s = if sw >= 0.0 { ang(x.start) } else { ang(x.end) };
        (s, s + sw.abs())
    };
    let tau = 2.0 * core::f64::consts::PI;
    let (sa, ea) = span(a);
    let (mut sb, mut eb) = span(b);
    while sb < sa {
        sb += tau;
        eb += tau;
    }
    while sb >= sa + tau {
        sb -= tau;
        eb -= tau;
    }
    let over = (ea.min(eb) - sa.max(sb)).max(0.0) + (ea.min(eb - tau) - sa).max(0.0);
    if over <= 0.0 {
        return None;
    }
    let (ra, rb) = (a.radius(), b.radius());
    Some(((ra - rb).abs() - half, over * (ra + rb) / 2.0))
}

/// Each stretch where two tracks' edges run side by side (segments
/// exactly parallel, arcs concentric) at most `within` apart, edge to
/// edge as seen from above, whatever their layers: its gap and length
/// (ryueda 16.F: a pair's halves' coupling and any two nets' parallel
/// runs alike).
pub fn stretches(x: &TrackInfo, y: &TrackInfo, within: f64) -> Vec<(f64, f64)> {
    let half = (x.width_nm + y.width_nm) as f64 / 2.0;
    let mut out = Vec::new();
    let ys = edges(y);
    for e in edges(x) {
        for f in &ys {
            let got = match (&e, f) {
                (Edge::Segment(s), Edge::Segment(t)) => segments(s.a, s.b, t.a, t.b, half),
                (Edge::Arc(s), Edge::Arc(t)) => arcs(s, t, half),
                _ => None,
            };
            if let Some((g, len)) = got
                && g <= within
            {
                out.push((g, len));
            }
        }
    }
    out
}

/// Every coupled run between `a`'s and `b`'s tracks on one layer, where
/// their edges are at most `2·gap` apart.
pub fn coupled(a: &[&TrackInfo], b: &[&TrackInfo], gap: i64, n: usize) -> Vec<Run> {
    let mut out = Vec::new();
    for x in a {
        let l = x.layer.index(n).unwrap_or(0);
        for y in b.iter().filter(|y| y.layer == x.layer) {
            let mut length = 0.0;
            let mut worst: Option<f64> = None;
            for (g, len) in stretches(x, y, 2.0 * gap as f64) {
                length += len;
                let off = (g - gap as f64).abs();
                if worst.is_none_or(|w| off > (w - gap as f64).abs()) {
                    worst = Some(g);
                }
            }
            if let Some(g) = worst {
                out.push(Run {
                    a: x.id.clone(),
                    b: y.id.clone(),
                    layer: l,
                    gap_nm: (g + 0.5) as i64,
                    length_nm: (length + 0.5) as i64,
                });
            }
        }
    }
    out
}

/// A box: min x, min y, max x, max y, nanometres.
type Box4 = (i64, i64, i64, i64);

/// A track's box, nanometres: its edges' ends and its arcs' circles,
/// grown by half its width.
fn bbox(t: &TrackInfo) -> Box4 {
    let mut b = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
    let mut add = |p: Point, r: i64| {
        b = (
            b.0.min(p.x - r),
            b.1.min(p.y - r),
            b.2.max(p.x + r),
            b.3.max(p.y + r),
        );
    };
    for e in edges(t) {
        match e {
            Edge::Segment(s) => {
                add(s.a, 0);
                add(s.b, 0);
            }
            Edge::Arc(a) => add(a.centre, a.radius().ceil() as i64),
        }
    }
    let h = t.width_nm / 2 + 1;
    (b.0 - h, b.1 - h, b.2 + h, b.3 + h)
}

/// One stretch of two nets' tracks side by side.
struct Side {
    gap: f64,
    len: f64,
    adjacent: bool,
    refs: (String, String),
    layer: String,
}

/// `route_parallel` (ryueda 16.F): two nets' tracks running side by side
/// longer than a parallel rule allows. Each pair of tracks of different
/// nets on one copper layer (or adjacent ones) whose boxes come within
/// the widest gap any rule judges gives its stretches; each net pair's
/// entries are judged on them, and the failing entry with the least
/// `length_max_nm` (then the least gap) is the one finding, at the
/// longest stretch. A pair's own halves are never judged against each
/// other. A whole-board rule; nothing without a parallel rule.
pub fn parallel(s: &BoardShapes, board: &str, rules: &Rules) -> Vec<Finding> {
    let Some(widest) = rules.widest_parallel_gap() else {
        return Vec::new();
    };
    let _stage = crate::profile::stage("drc.parallel");
    let n = s.n();
    let mut ts: Vec<(&TrackInfo, usize, Box4)> = s
        .tracks
        .iter()
        .filter_map(|t| t.layer.index(n).map(|l| (t, l, bbox(t))))
        .collect();
    ts.sort_by(|a, b| (a.2.0, a.0.id.as_str()).cmp(&(b.2.0, b.0.id.as_str())));
    let mut by_pair: std::collections::BTreeMap<(&str, &str), Vec<Side>> = Default::default();
    for i in 0..ts.len() {
        let (x, lx, bx) = ts[i];
        for &(y, ly, by) in &ts[i + 1..] {
            if by.0 > bx.2 + widest {
                break;
            }
            if x.net == y.net
                || lx.abs_diff(ly) > 1
                || by.1 > bx.3 + widest
                || bx.1 > by.3 + widest
                || rules.pair_of.get(&x.net).is_some_and(|(q, _)| *q == y.net)
            {
                continue;
            }
            let (x, y, lx, ly) = if x.net < y.net {
                (x, y, lx, ly)
            } else {
                (y, x, ly, lx)
            };
            let name = |l: usize| super::file::CopperLayer::at(l, n).short();
            let layer = if lx == ly {
                name(lx)
            } else {
                format!("{}+{}", name(lx.min(ly)), name(lx.max(ly)))
            };
            for (gap, len) in stretches(x, y, widest as f64) {
                by_pair
                    .entry((x.net.as_str(), y.net.as_str()))
                    .or_default()
                    .push(Side {
                        gap,
                        len,
                        adjacent: lx != ly,
                        refs: (
                            format!("{board}:track/{}", x.id),
                            format!("{board}:track/{}", y.id),
                        ),
                        layer: layer.clone(),
                    });
            }
        }
    }
    let mut out = Vec::new();
    for ((a, b), sides) in by_pair {
        let Some((entries, source)) = rules.parallel_of(a, b) else {
            continue;
        };
        let mut failing: Vec<(&super::rules::ParallelRule, f64, &Side)> = Vec::new();
        for e in &entries {
            let within: Vec<&Side> = sides
                .iter()
                .filter(|x| x.gap <= e.gap_nm as f64 && (!x.adjacent || e.layer_adjacent))
                .collect();
            let total: f64 = within.iter().map(|x| x.len).sum();
            if total > e.length_max_nm as f64
                && let Some(longest) = within
                    .iter()
                    .copied()
                    .max_by(|p, q| p.len.total_cmp(&q.len).then(q.refs.cmp(&p.refs)))
            {
                failing.push((e, total, longest));
            }
        }
        let Some(&(e, total, at)) = failing
            .iter()
            .min_by_key(|(e, _, _)| (e.length_max_nm, e.gap_nm))
        else {
            continue;
        };
        let mut refs = vec![at.refs.0.clone(), at.refs.1.clone()];
        refs.sort();
        out.push(finding(
            Code::RouteParallel,
            Severity::Warning,
            board,
            refs,
            format!(
                "{a} and {b} run {:.3} mm side by side within {:.3} mm; {source} allows {:.3} mm",
                total / 1e6,
                e.gap_nm as f64 / 1e6,
                e.length_max_nm as f64 / 1e6
            ),
            json!({
                "nets": [a, b],
                "layer": at.layer,
                "gap_nm": e.gap_nm,
                "length_nm": total.round() as i64,
                "max_nm": e.length_max_nm,
                "rule": source,
                "rule_kind": "parallel",
            }),
        ));
    }
    out
}

/// A pair with a neck's gaps (ryueda 16.F): each layer's worst stretch
/// off its rule by more than the grid (`(layer, run, neck_nm)`), a
/// stretch at the neck's gap excused while the neck's stretches come to
/// at most its length; and the pair's coupled length. Measured stretch by
/// stretch, as a run's single worst gap would count a whole track at its
/// neck.
fn necked(
    a: &[&TrackInfo],
    b: &[&TrackInfo],
    rules: &Rules,
    p: &str,
    n: usize,
    nk: &super::rules::PairNeck,
    grid: i64,
) -> (Vec<(usize, Run, i64)>, i64) {
    // (layer, x, y, gap, length) for every stretch.
    let mut all: Vec<(usize, &TrackInfo, &TrackInfo, i64, f64)> = Vec::new();
    for l in 0..n {
        let gap = rules.pair_on(p, l).gap.value;
        for x in a.iter().filter(|t| t.layer.index(n) == Some(l)) {
            for y in b.iter().filter(|t| t.layer == x.layer) {
                for (g, len) in stretches(x, y, 2.0 * gap.max(nk.gap_nm) as f64) {
                    all.push((l, x, y, (g + 0.5) as i64, len));
                }
            }
        }
    }
    let at_neck = |g: i64| (g - nk.gap_nm).abs() <= grid;
    let neck_len: f64 = all.iter().filter(|x| at_neck(x.3)).map(|x| x.4).sum();
    let neck_nm = (neck_len + 0.5) as i64;
    let excused = neck_nm <= nk.length_max_nm;
    let coupled_len = (all.iter().map(|x| x.4).sum::<f64>() + 0.5) as i64;
    let mut out = Vec::new();
    for l in 0..n {
        let r = rules.pair_on(p, l);
        if !r.judged_gap {
            continue;
        }
        let rule = r.gap.value;
        if let Some((_, x, y, g, len)) = all
            .iter()
            .filter(|s| s.0 == l && (s.3 - rule).abs() > grid)
            .filter(|s| !(excused && at_neck(s.3)))
            .max_by_key(|s| ((s.3 - rule).abs(), s.1.id.clone(), s.2.id.clone()))
        {
            out.push((
                l,
                Run {
                    a: x.id.clone(),
                    b: y.id.clone(),
                    layer: l,
                    gap_nm: *g,
                    length_nm: (len + 0.5) as i64,
                },
                neck_nm,
            ));
        }
    }
    (out, coupled_len)
}

/// The pair findings of a board: `drc_pair_gap` and `drc_pair_uncoupled`
/// (skew is `length::judge`'s: it needs routed lengths).
pub fn judge<'a>(s: &'a BoardShapes, board: &str, rules: &Rules) -> Vec<Finding> {
    if rules.pair_of.is_empty() {
        return Vec::new();
    }
    let _stage = crate::profile::stage("drc.pairs");
    let n = s.n();
    let grid = super::routecmd::ROUTING_GRID_NM;
    let mut out = Vec::new();
    for (p, (q, pol)) in &rules.pair_of {
        if *pol != crate::conn::Polarity::P {
            continue;
        }
        let of =
            |net: &str| -> Vec<&TrackInfo> { s.tracks.iter().filter(|t| t.net == net).collect() };
        let (a, b) = (of(p), of(q));
        if a.is_empty() || b.is_empty() {
            continue;
        }
        let nets = json!([p, q]);
        let mut coupled_len = 0i64;
        // ryueda 16.F: with a neck, its stretches (at its gap, to within
        // the grid) are allowed for its length in all, over every layer.
        let neck = rules.pair_on(p, 0).neck;
        if let Some((nk, _)) = &neck {
            let (gaps, length) = necked(&a, &b, rules, p, n, nk, grid);
            coupled_len = length;
            out.extend(gaps.into_iter().map(|(l, w, neck_nm)| {
                let r = rules.pair_on(p, l);
                let lname = super::file::CopperLayer::at(l, n).short();
                finding(
                    Code::DrcPairGap,
                    Severity::Error,
                    board,
                    vec![
                        format!("{board}:track/{}", w.a),
                        format!("{board}:track/{}", w.b),
                    ],
                    format!(
                        "pair {p}/{q} runs {} nm apart on {lname} where its rule asks {} nm (its neck {} nm for {} nm in all; it necks {neck_nm} nm)",
                        w.gap_nm, r.gap.value, nk.gap_nm, nk.length_max_nm
                    ),
                    json!({"nets": nets, "layer": lname, "gap_nm": w.gap_nm, "rule_nm": r.gap.value,
                           "wide": w.gap_nm > r.gap.value, "rule": r.gap.source, "neck_nm": neck_nm}),
                )
            }));
        }
        for l in (0..n).filter(|_| neck.is_none()) {
            let r = rules.pair_on(p, l);
            let on = |ts: &Vec<&'a TrackInfo>| -> Vec<&'a TrackInfo> {
                ts.iter()
                    .copied()
                    .filter(|t| t.layer.index(n) == Some(l))
                    .collect()
            };
            let (la, lb) = (on(&a), on(&b));
            if la.is_empty() || lb.is_empty() {
                continue;
            }
            let runs = coupled(&la, &lb, r.gap.value, n);
            coupled_len += runs.iter().map(|x| x.length_nm).sum::<i64>();
            if !r.judged_gap {
                continue;
            }
            if let Some(w) = runs
                .iter()
                .filter(|x| (x.gap_nm - r.gap.value).abs() > grid)
                .max_by_key(|x| ((x.gap_nm - r.gap.value).abs(), x.a.clone(), x.b.clone()))
            {
                let lname = super::file::CopperLayer::at(l, n).short();
                out.push(finding(
                    Code::DrcPairGap,
                    Severity::Error,
                    board,
                    vec![
                        format!("{board}:track/{}", w.a),
                        format!("{board}:track/{}", w.b),
                    ],
                    format!(
                        "pair {p}/{q} runs {} nm apart on {lname} where its rule asks {} nm",
                        w.gap_nm, r.gap.value
                    ),
                    json!({"nets": nets, "layer": lname, "gap_nm": w.gap_nm, "rule_nm": r.gap.value,
                           "wide": w.gap_nm > r.gap.value, "rule": r.gap.source}),
                ));
            }
        }
        let Some(max) = rules.pair_on(p, 0).uncoupled_max else {
            continue;
        };
        let total = |ts: &[&TrackInfo]| -> i64 {
            ts.iter().map(|t| ryu_route::length::edges(&edges(t))).sum()
        };
        let worst = (total(&a) - coupled_len)
            .max(total(&b) - coupled_len)
            .max(0);
        if worst > max.value {
            out.push(finding(
                Code::DrcPairUncoupled,
                Severity::Error,
                board,
                vec![format!("{board}:net:{p}"), format!("{board}:net:{q}")],
                format!(
                    "pair {p}/{q} runs {worst} nm uncoupled, over its {} nm",
                    max.value
                ),
                json!({"nets": nets, "uncoupled_nm": worst, "rule_nm": max.value, "rule": max.source}),
            ));
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::board::file::{CopperLayer, Track};
    use crate::board::rules::{PairRule, RuleSet};
    use std::collections::BTreeMap;

    pub(crate) fn track(id: &str, net: &str, layer: usize, pts: &[[i64; 2]], w: i64) -> TrackInfo {
        let t = Track::straight(net.into(), CopperLayer::at(layer, 4), w, pts.to_vec());
        TrackInfo::new(
            crate::id::Id::parse(id, "track").unwrap(),
            net.into(),
            CopperLayer::at(layer, 4),
            w,
            std::sync::Arc::new(crate::board::shapes::track_shape(&t).unwrap()),
            false,
        )
    }

    fn arc_track(id: &str, net: &str, r: i64, w: i64) -> TrackInfo {
        let mut t = track(id, net, 0, &[[0, 0], [1, 0]], w);
        let arc = Arc {
            start: Point::new(r, 0),
            end: Point::new(0, r),
            centre: Point::new(0, 0),
            dir: ryu_board::geom::Dir::Ccw,
        };
        if let ryu_board::shape::Piece::Stroke(s) =
            &mut std::sync::Arc::make_mut(&mut t.shape).parts[0].piece
        {
            s.path = vec![Edge::Arc(arc)];
        }
        TrackInfo::new(t.id, t.net, t.layer, t.width_nm, t.shape, t.locked)
    }

    pub(crate) fn paired(defaults: RuleSet) -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(crate::board::rules::RulesFile {
                defaults,
                ..Default::default()
            }),
            BTreeMap::new(),
        );
        r.pair_of
            .insert("dp".into(), ("dn".into(), crate::conn::Polarity::P));
        r.pair_of
            .insert("dn".into(), ("dp".into(), crate::conn::Polarity::N));
        r.with_stackup(&crate::board::preset::jlc_4l_stackup())
    }

    fn gap_rules(gap: i64, uncoupled: Option<i64>) -> Rules {
        paired(RuleSet {
            pair: Some(PairRule {
                gap_nm: Some(gap),
                uncoupled_max_nm: uncoupled,
                ..Default::default()
            }),
            ..Default::default()
        })
    }

    fn check_tracks(rules: Rules, tracks: Vec<TrackInfo>) -> Vec<Finding> {
        let s = BoardShapes {
            tracks,
            copper_layers: 4,
            ..Default::default()
        };
        judge(&s, "b", &rules)
    }

    fn parallel_rules(set: serde_json::Value) -> Rules {
        let mut r = paired(serde_json::from_value(set).unwrap());
        r.pair_of.clear();
        r
    }

    /// ryueda 16.F: any two nets' runs are measured as a pair's halves
    /// are: the stretches `coupled` sums are `parallel`'s.
    #[test]
    fn coupled_runs_of_two_nets_equal_a_pairs() {
        let a = track("a", "x", 0, &[[0, 175_000], [5_000_000, 175_000]], 200_000);
        let b = track(
            "b",
            "y",
            0,
            &[[1_000_000, -175_000], [6_000_000, -175_000]],
            200_000,
        );
        let runs = coupled(&[&a], &[&b], 150_000, 4);
        let st = stretches(&a, &b, 300_000.0);
        assert_eq!(st.len(), 1);
        assert_eq!(st[0].1.round() as i64, runs[0].length_nm);
        assert_eq!(st[0].0.round() as i64, runs[0].gap_nm);
    }

    /// ryueda 16.F: two nets 4 mm side by side 150 µm apart are
    /// route_parallel over 3 mm and clean at 4 mm; the tightest failing
    /// entry is the finding.
    #[test]
    fn two_nets_parallel_too_long_are_route_parallel() {
        let tracks = vec![
            track("a", "x", 0, &[[0, 175_000], [5_000_000, 175_000]], 200_000),
            track(
                "b",
                "y",
                0,
                &[[1_000_000, -175_000], [6_000_000, -175_000]],
                200_000,
            ),
        ];
        let s = BoardShapes {
            tracks,
            copper_layers: 4,
            ..Default::default()
        };
        let set = |max: i64| {
            parallel_rules(json!({"parallel": [
                {"gap_nm": 200_000, "length_max_nm": 10_000_000},
                {"gap_nm": 150_000, "length_max_nm": max},
            ]}))
        };
        let f = parallel(&s, "b", &set(3_000_000));
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].code, Code::RouteParallel);
        assert_eq!(f[0].details["nets"], json!(["x", "y"]));
        assert_eq!(f[0].details["length_nm"], 4_000_000);
        assert_eq!(f[0].details["max_nm"], 3_000_000);
        assert_eq!(f[0].refs, ["b:track/a", "b:track/b"]);
        assert!(parallel(&s, "b", &set(4_000_000)).is_empty());
        // A gap under the stretch's 150 µm judges nothing.
        let r = parallel_rules(json!({"parallel": [{"gap_nm": 149_999, "length_max_nm": 0}]}));
        assert!(parallel(&s, "b", &r).is_empty());
        assert!(parallel(&s, "b", &parallel_rules(json!({}))).is_empty());
    }

    /// ryueda 16.F: runs on adjacent layers count only with
    /// `layer_adjacent`, by their projections; two layers apart, never.
    #[test]
    fn adjacent_layers_count_only_with_layer_adjacent() {
        let on = |l: usize| BoardShapes {
            tracks: vec![
                track("a", "x", 0, &[[0, 0], [5_000_000, 0]], 200_000),
                track("b", "y", l, &[[0, 300_000], [5_000_000, 300_000]], 200_000),
            ],
            copper_layers: 4,
            ..Default::default()
        };
        let rule = |adj: bool| {
            parallel_rules(json!({"parallel": [
                {"gap_nm": 200_000, "length_max_nm": 1_000_000, "layer_adjacent": adj},
            ]}))
        };
        assert!(parallel(&on(1), "b", &rule(false)).is_empty());
        let f = parallel(&on(1), "b", &rule(true));
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].details["layer"], "top+in1");
        assert!(parallel(&on(2), "b", &rule(true)).is_empty());
    }

    /// ryueda 16.F: a pair's own halves are never parallel to each other.
    #[test]
    fn a_pairs_own_halves_are_not_parallel() {
        let tracks = vec![
            track("a", "dp", 0, &[[0, 175_000], [5_000_000, 175_000]], 200_000),
            track(
                "b",
                "dn",
                0,
                &[[0, -175_000], [5_000_000, -175_000]],
                200_000,
            ),
        ];
        let s = BoardShapes {
            tracks,
            copper_layers: 4,
            ..Default::default()
        };
        let r = paired(
            serde_json::from_value(json!({"parallel": [{"gap_nm": 200_000, "length_max_nm": 0}]}))
                .unwrap(),
        );
        assert!(parallel(&s, "b", &r).is_empty());
    }

    #[test]
    fn two_parallel_tracks_are_coupled_at_their_gap() {
        let a = track("a", "dp", 0, &[[0, 175_000], [5_000_000, 175_000]], 200_000);
        let b = track(
            "b",
            "dn",
            0,
            &[[1_000_000, -175_000], [6_000_000, -175_000]],
            200_000,
        );
        let runs = coupled(&[&a], &[&b], 150_000, 4);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].gap_nm, 150_000);
        assert_eq!(runs[0].length_nm, 4_000_000);
    }

    /// ryueda 16.J: a layer's own gap is judged on that layer alone.
    #[test]
    fn a_layers_own_gap_is_judged_on_that_layer() {
        let rules = || {
            paired(
                serde_json::from_value(serde_json::json!({
                    "pair": {"gap_nm": 250_000},
                    "layers": {"top": {"pair": {"gap_nm": 150_000}}}
                }))
                .unwrap(),
            )
        };
        let runs = |l: usize| {
            check_tracks(
                rules(),
                vec![
                    track("a", "dp", l, &[[0, 225_000], [5_000_000, 225_000]], 200_000),
                    track(
                        "b",
                        "dn",
                        l,
                        &[[0, -225_000], [5_000_000, -225_000]],
                        200_000,
                    ),
                ],
            )
        };
        let f = runs(0);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcPairGap);
        assert_eq!(f[0].details["rule_nm"], 150_000);
        assert!(runs(3).is_empty());
    }

    #[test]
    fn a_gap_off_its_rule_by_more_than_the_grid_is_a_finding() {
        // Rule 150 µm; the tracks 250 µm apart edge to edge.
        let f = check_tracks(
            gap_rules(150_000, None),
            vec![
                track("a", "dp", 0, &[[0, 225_000], [5_000_000, 225_000]], 200_000),
                track(
                    "b",
                    "dn",
                    0,
                    &[[0, -225_000], [5_000_000, -225_000]],
                    200_000,
                ),
            ],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcPairGap);
        assert_eq!(f[0].details["gap_nm"], 250_000);
        assert_eq!(f[0].details["wide"], true);
        // Within the grid: none.
        let f = check_tracks(
            gap_rules(150_000, None),
            vec![
                track("a", "dp", 0, &[[0, 190_000], [5_000_000, 190_000]], 200_000),
                track(
                    "b",
                    "dn",
                    0,
                    &[[0, -190_000], [5_000_000, -190_000]],
                    200_000,
                ),
            ],
        );
        assert!(f.is_empty(), "{f:?}");
    }

    /// ryueda 16.F: a pair's neck gap within its length is clean, and
    /// past it is `drc_pair_gap` saying how far it necks.
    #[test]
    fn a_neck_gap_within_its_length_is_clean_and_past_it_is_drc_pair_gap() {
        let necked = |length_max_nm| {
            paired(RuleSet {
                pair: Some(PairRule {
                    gap_nm: Some(150_000),
                    neck: Some(crate::board::rules::PairNeck {
                        gap_nm: 50_000,
                        length_max_nm,
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            })
        };
        // 4 mm at 150 µm, then 1 mm at 50 µm (off the rule by more than
        // the grid): separate tracks.
        let tracks = || {
            vec![
                track("a", "dp", 0, &[[0, 175_000], [4_000_000, 175_000]], 200_000),
                track(
                    "b",
                    "dn",
                    0,
                    &[[0, -175_000], [4_000_000, -175_000]],
                    200_000,
                ),
                track(
                    "c",
                    "dp",
                    0,
                    &[[4_000_000, 125_000], [5_000_000, 125_000]],
                    200_000,
                ),
                track(
                    "d",
                    "dn",
                    0,
                    &[[4_000_000, -125_000], [5_000_000, -125_000]],
                    200_000,
                ),
            ]
        };
        let f = check_tracks(necked(1_000_000), tracks());
        assert!(f.is_empty(), "{f:?}");
        let f = check_tracks(necked(999_999), tracks());
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].code, Code::DrcPairGap);
        assert_eq!(f[0].details["gap_nm"], 50_000);
        assert_eq!(f[0].details["neck_nm"], 1_000_000);
        // Without a neck, the narrow stretch is judged as it always was.
        let f = check_tracks(gap_rules(150_000, None), tracks());
        assert_eq!(f.len(), 1, "{f:?}");
        assert!(f[0].details.get("neck_nm").is_none());
        // A gap off both the rule and the neck is judged whatever the neck.
        let f = check_tracks(
            necked(10_000_000),
            vec![
                track("a", "dp", 0, &[[0, 225_000], [5_000_000, 225_000]], 200_000),
                track(
                    "b",
                    "dn",
                    0,
                    &[[0, -225_000], [5_000_000, -225_000]],
                    200_000,
                ),
            ],
        );
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].details["gap_nm"], 250_000);
    }

    #[test]
    fn an_uncoupled_length_over_its_rule_is_a_finding() {
        // 4 mm coupled; dp has a 3 mm stub besides.
        let f = check_tracks(
            gap_rules(150_000, Some(2_000_000)),
            vec![
                track("a", "dp", 0, &[[0, 175_000], [4_000_000, 175_000]], 200_000),
                track("s", "dp", 0, &[[0, 175_000], [0, 3_175_000]], 200_000),
                track(
                    "b",
                    "dn",
                    0,
                    &[[0, -175_000], [4_000_000, -175_000]],
                    200_000,
                ),
            ],
        );
        let u: Vec<_> = f
            .iter()
            .filter(|x| x.code == Code::DrcPairUncoupled)
            .collect();
        assert_eq!(u.len(), 1, "{f:?}");
        assert_eq!(u[0].details["uncoupled_nm"], 3_000_000);
    }

    #[test]
    fn concentric_arcs_are_coupled() {
        let (a, b) = (
            arc_track("a", "dp", 1_175_000, 200_000),
            arc_track("b", "dn", 825_000, 200_000),
        );
        let runs = coupled(&[&a], &[&b], 150_000, 4);
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].gap_nm, 150_000);
    }

    #[test]
    fn a_board_without_pairs_judges_nothing() {
        let t = track("a", "dp", 0, &[[0, 0], [1_000_000, 0]], 200_000);
        let s = BoardShapes {
            tracks: vec![t],
            copper_layers: 4,
            ..Default::default()
        };
        assert!(judge(&s, "b", &Rules::plain(&crate::board::preset::JLC_4L)).is_empty());
    }
}
