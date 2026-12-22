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

/// Every coupled run between `a`'s and `b`'s tracks on one layer, where
/// their edges are at most `2·gap` apart.
pub fn coupled(a: &[&TrackInfo], b: &[&TrackInfo], gap: i64, n: usize) -> Vec<Run> {
    let mut out = Vec::new();
    for x in a {
        let l = x.layer.index(n).unwrap_or(0);
        for y in b.iter().filter(|y| y.layer == x.layer) {
            let half = (x.width_nm + y.width_nm) as f64 / 2.0;
            let mut length = 0.0;
            let mut worst: Option<f64> = None;
            for e in edges(x) {
                for f in edges(y) {
                    let got = match (&e, &f) {
                        (Edge::Segment(s), Edge::Segment(t)) => segments(s.a, s.b, t.a, t.b, half),
                        (Edge::Arc(s), Edge::Arc(t)) => arcs(s, t, half),
                        _ => None,
                    };
                    if let Some((g, len)) = got
                        && g <= 2.0 * gap as f64
                    {
                        length += len;
                        let off = (g - gap as f64).abs();
                        if worst.is_none_or(|w| off > (w - gap as f64).abs()) {
                            worst = Some(g);
                        }
                    }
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
        for l in 0..n {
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
        TrackInfo {
            id: crate::id::Id::parse(id, "track").unwrap(),
            net: net.into(),
            layer: CopperLayer::at(layer, 4),
            width_nm: w,
            shape: std::sync::Arc::new(crate::board::shapes::track_shape(&t).unwrap()),
            locked: false,
        }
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
        t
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
