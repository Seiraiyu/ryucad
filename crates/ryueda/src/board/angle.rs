//! Angles between directions, judged exactly (ryueda 16.D).

use super::drc::{Finding, Scope, finding};
use super::grid::Grid;
use super::rules::Rules;
use super::shapes::BoardShapes;
use crate::error::Code;
use crate::fault::Severity;
use ryu_board::geom::{Dir, Edge, Point, Rect, V};
use serde_json::json;
use std::collections::BTreeMap;

/// Whether `u` and `v` (directions away from their joint) meet at less
/// than `least` millidegrees (`0 < least < 180°`).
///
/// Exact at 90° (`dot > 0`). Elsewhere it compares `dot²` with
/// `cos²(least)·|u|²·|v|²`, `cos²` as parts per million rounded the safe
/// way, so an angle within about 1 ppm of `least` isn't below it.
/// Directions are first reduced by their greatest common divisor, and a
/// component still past 2²⁴ is shifted down until none is, which keeps
/// every product below 2¹²⁰; the direction moves by under 2⁻²³ of a
/// radian, inside the ppm already allowed.
pub fn below(u: V, v: V, least: i64) -> bool {
    let (u, v) = (small(u), small(v));
    let d = u.dot(v);
    if least == 90_000 {
        return d > 0;
    }
    let (uu, vv) = (u.len2(), v.len2());
    let c = ryu_math::cos(least as f64 / 1000.0 * core::f64::consts::PI / 180.0);
    let floor = (c * c * 1e6).floor() as i128;
    if least < 90_000 {
        d > 0 && d * d * 1_000_000 > (floor + 1) * uu * vv
    } else {
        d > 0 || d * d * 1_000_000 < floor * uu * vv
    }
}

/// Whether the line along `dir` passes within `least_nm` of the point at
/// `offset` from it (ryueda 25.B): `cross(dir, offset)² ≤ least² · |dir|²`,
/// exactly. False where a product overflows, so the caller judges the
/// angle, and for no direction at all.
pub fn within(dir: V, offset: V, least_nm: i64) -> bool {
    let mul = |a: i128, b: i128| a.checked_mul(b);
    let near = || {
        let len2 = mul(dir.0, dir.0)?.checked_add(mul(dir.1, dir.1)?)?;
        let cross = mul(dir.0, offset.1)?.checked_sub(mul(dir.1, offset.0)?)?;
        let least = i128::from(least_nm);
        Some(len2 > 0 && mul(cross, cross)? <= mul(mul(least, least)?, len2)?)
    };
    near().unwrap_or(false)
}

fn gcd(a: i128, b: i128) -> i128 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `v` reduced by its components' divisor, then shifted until neither
/// component passes 2²⁴.
fn small(v: V) -> V {
    let g = gcd(v.0, v.1);
    let mut v = if g > 1 { V(v.0 / g, v.1 / g) } else { v };
    let big = v.0.abs().max(v.1.abs());
    if big > 1 << 24 {
        let shift = 128 - big.leading_zeros() - 24;
        v = V(v.0 >> shift, v.1 >> shift);
    }
    v
}

/// How a path turns from travelling along `a` to along `b` (ryueda
/// 16.F), exactly: on, through 45° (`2·dot² = |a|²|b|²`, `dot > 0`),
/// through a right angle (`dot = 0`), or otherwise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    Straight,
    Deg45,
    Right,
    Other,
}

pub fn turn(a: V, b: V) -> Turn {
    let reduce = |v: V| {
        let g = gcd(v.0, v.1);
        if g > 1 { V(v.0 / g, v.1 / g) } else { v }
    };
    let (a, b) = (reduce(a), reduce(b));
    let (d, c) = (a.dot(b), a.cross(b));
    if c == 0 && d > 0 {
        return Turn::Straight;
    }
    if d == 0 {
        return Turn::Right;
    }
    let lhs = d.checked_mul(d).and_then(|x| x.checked_mul(2));
    let rhs = a.len2().checked_mul(b.len2());
    match (lhs, rhs) {
        (Some(l), Some(r)) if d > 0 && l == r => Turn::Deg45,
        _ => Turn::Other,
    }
}

/// The way a path travels as it arrives at an edge's end.
pub(crate) fn travel_in(e: &Edge) -> V {
    let v = arriving(e);
    V(-v.0, -v.1)
}

/// The way a path travels as it leaves an edge's start.
pub(crate) fn travel_out(e: &Edge) -> V {
    leaving(e)
}

/// The angle between `u` and `v`, millidegrees, through `ryu-math`.
pub fn mdeg(u: V, v: V) -> i64 {
    let (u, v) = (small(u), small(v));
    let a = ryu_math::atan2(u.cross(v).abs() as f64, u.dot(v) as f64);
    (a * 180.0 / core::f64::consts::PI * 1000.0).round() as i64
}

/// A direction leaving a joint: its track, and which way.
#[derive(Clone, Copy)]
struct Spoke {
    track: usize,
    dir: V,
}

/// Every joint's spokes, by layer, net and point.
type Joints<'a> = BTreeMap<(usize, &'a str, (i64, i64)), Vec<Spoke>>;

/// Where an edge leaves its start: the segment's way, or the arc's
/// tangent in its sense.
fn leaving(e: &Edge) -> V {
    match e {
        Edge::Segment(g) => g.b.minus(g.a),
        Edge::Arc(a) => {
            let r = a.start.minus(a.centre);
            match a.dir {
                Dir::Ccw => V(-r.1, r.0),
                Dir::Cw => V(r.1, -r.0),
            }
        }
    }
}

/// Where an edge arrives at its end, pointing back along it.
fn arriving(e: &Edge) -> V {
    leaving(&e.reversed())
}

/// Joins of track copper sharper than the rule (ryueda 16.D,
/// `copper_acute_angle`, `with: "track"`): each vertex inside a track, and
/// each point where tracks of one net meet on a layer (end to end, or an
/// end on another's side), its directions judged in turn round the point,
/// each gap against the lesser rule of its two tracks. Warnings; judged
/// where any of a join's tracks is dirty (`SCOPED`).
pub fn acute_joins(s: &BoardShapes, board: &str, rules: &Rules, scope: &Scope) -> Vec<Finding> {
    let n = s.n();
    let names = super::stackup::names(n);
    let lname = |l: usize| {
        names
            .get(l)
            .map(|x| x.trim_start_matches("copper.").to_owned())
            .unwrap_or_default()
    };
    // In an edit's check a finding names a dirty track, and every track at
    // one of its joints meets that track's box there: only those tracks
    // are judged, and each such joint still sees all its spokes (ryueda
    // 16.D's bars; the whole board's joints cost a scale board's edit
    // tens of milliseconds). A track's shape's box holds its every joint.
    let judged: Vec<bool> = match scope {
        Scope::All => vec![true; s.tracks.len()],
        Scope::Dirty(_) => {
            let dirty: Vec<Rect> = s
                .tracks
                .iter()
                .filter(|t| scope.reference(&format!("{board}:track/{}", t.id)))
                .filter_map(|t| t.shape.bounds())
                .collect();
            let near = Grid::of(dirty.iter().copied());
            s.tracks
                .iter()
                .map(|t| {
                    t.shape
                        .bounds()
                        .is_some_and(|b| near.near(&b).into_iter().any(|i| meets(&dirty[i], &b)))
                })
                .collect()
        }
    };
    // The judged tracks' paths; the others' are never read.
    let paths: Vec<Vec<Edge>> = s
        .tracks
        .iter()
        .zip(&judged)
        .map(|(t, &j)| {
            if j {
                super::pairs::edges(t)
            } else {
                Vec::new()
            }
        })
        .collect();
    // Every joint's spokes, by layer, net and point.
    let mut joints: Joints = BTreeMap::new();
    for (k, t) in s.tracks.iter().enumerate() {
        if !judged[k] {
            continue;
        }
        let path = &paths[k];
        if let Some(l) = t.layer.index(n) {
            let mut put = |p: Point, dir: V| {
                if !dir.is_zero() {
                    joints
                        .entry((l, t.net.as_str(), (p.x, p.y)))
                        .or_default()
                        .push(Spoke { track: k, dir });
                }
            };
            for e in path {
                put(e.start(), leaving(e));
                put(e.end(), arriving(e));
            }
        }
    }
    // An end on another track's side: that track's two ways there.
    let ends: Vec<(usize, &str, (i64, i64))> = joints
        .iter()
        .filter(|(_, v)| v.len() == 1)
        .map(|(k, _)| *k)
        .collect();
    // Only the tracks whose straight edges' cells hold the end can have it
    // on a side: indexed, not scanned whole for every end (ryueda 16.D's
    // bars; a scale board's live check spent a second here).
    let sided: Vec<usize> = (0..s.tracks.len()).filter(|&k| judged[k]).collect();
    let sides: Vec<Rect> = sided
        .iter()
        .map(|&k| &paths[k])
        .map(|path| {
            let mut pts = path.iter().filter_map(|e| match e {
                Edge::Segment(g) => Some([g.a, g.b]),
                _ => None,
            });
            // A track with no straight edge sits in its origin's cell, where
            // its edges then match nothing.
            let first = pts.next().unwrap_or([Point::new(0, 0); 2]);
            pts.fold(Rect::new(first[0], first[1]), |r, [a, b]| r.with(a).with(b))
        })
        .collect();
    let index = Grid::of(sides.iter().copied());
    for (l, net, (x, y)) in ends {
        let p = Point::new(x, y);
        for k in index.near(&Rect::new(p, p)).into_iter().map(|i| sided[i]) {
            let t = &s.tracks[k];
            if t.net != net || t.layer.index(n) != Some(l) {
                continue;
            }
            for e in &paths[k] {
                if let Edge::Segment(g) = e
                    && p != g.a
                    && p != g.b
                    && ryu_board::geom::orient(g.a, g.b, p) == 0
                    && p.minus(g.a).dot(g.b.minus(g.a)) > 0
                    && p.minus(g.b).dot(g.a.minus(g.b)) > 0
                {
                    let j = joints.get_mut(&(l, net, (x, y))).expect("an end's joint");
                    j.push(Spoke {
                        track: k,
                        dir: g.b.minus(g.a),
                    });
                    j.push(Spoke {
                        track: k,
                        dir: g.a.minus(g.b),
                    });
                }
            }
        }
    }
    let mut out = Vec::new();
    for ((l, net, (x, y)), mut spokes) in joints {
        if spokes.len() < 2 {
            continue;
        }
        let at = Point::new(x, y);
        // Round the point by angle; each gap between neighbours, and with
        // three or more only the gaps under a half turn.
        spokes.sort_by(|a, b| {
            let ka = ryu_math::atan2(a.dir.1 as f64, a.dir.0 as f64);
            let kb = ryu_math::atan2(b.dir.1 as f64, b.dir.0 as f64);
            ka.total_cmp(&kb).then(a.track.cmp(&b.track))
        });
        let m = spokes.len();
        let gaps: Vec<(Spoke, Spoke)> = if m == 2 {
            vec![(spokes[0], spokes[1])]
        } else {
            (0..m)
                .map(|i| (spokes[i], spokes[(i + 1) % m]))
                .filter(|(a, b)| a.dir.cross(b.dir) > 0)
                .collect()
        };
        for (a, b) in gaps {
            let (ta, tb) = (&s.tracks[a.track], &s.tracks[b.track]);
            let mut refs = vec![
                format!("{board}:track/{}", ta.id),
                format!("{board}:track/{}", tb.id),
            ];
            refs.sort();
            refs.dedup();
            if !scope.any(&refs) {
                continue;
            }
            let layer = lname(l);
            let rule = |t: &super::shapes::TrackInfo| {
                let mut sub = rules.subject_net(Some(t.net.as_str()));
                sub.layer = Some(layer.as_str());
                sub.kind = Some(crate::query::Kind::Track);
                rules.acute_angle_min_of(&sub)
            };
            let (ra, rb) = (rule(ta), rule(tb));
            let least = if rb.value < ra.value { rb } else { ra };
            if least.value <= 0 || !below(a.dir, b.dir, least.value) {
                continue;
            }
            let angle = mdeg(a.dir, b.dir);
            let mm = crate::textconv::mm;
            out.push(finding(
                Code::CopperAcuteAngle,
                Severity::Warning,
                board,
                refs.clone(),
                format!(
                    "{} meet at {}° at ({}, {}) on {layer}, under the {}° {} asks: an acid \
                     trap; join them at {}° or more",
                    refs.join(" and "),
                    deg(angle),
                    mm(at.x),
                    mm(at.y),
                    deg(least.value),
                    least.source,
                    deg(least.value)
                ),
                json!({"net": net, "layer": layer, "at": [at.x, at.y],
                       "angle_mdeg": angle, "rule_mdeg": least.value,
                       "rule": least.source, "rule_kind": "acute_angle_min",
                       "with": "track"}),
            ));
        }
    }
    out
}

/// Whether two boxes share a point.
fn meets(a: &Rect, b: &Rect) -> bool {
    a.min.x <= b.max.x && b.min.x <= a.max.x && a.min.y <= b.max.y && b.min.y <= a.max.y
}

/// Millidegrees as degrees, to three places at most.
pub(crate) fn deg(m: i64) -> String {
    let t = format!("{}.{:03}", m / 1000, (m % 1000).abs());
    t.trim_end_matches('0').trim_end_matches('.').to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ryueda 16.F: 45° and 90° turns are exact; a nanometre off either
    /// is another turn.
    #[test]
    fn a_line_is_within_a_micrometre_of_a_point_to_the_nanometre() {
        // Along x: the offset's y is the distance.
        for sign in [1, -1] {
            assert!(within(V(3_000_000, 0), V(5, sign * 1_000), 1_000));
            assert!(!within(V(3_000_000, 0), V(5, sign * 1_001), 1_000));
            assert!(within(V(sign * 7, 0), V(-900_000, 1_000), 1_000));
        }
        // At 3-4-5: 5 across is a distance of 4 and 3.
        assert!(within(V(3, 4), V(5, 0), 4) && !within(V(3, 4), V(5, 0), 3));
        // At the board's size nothing overflows; past it the answer is no.
        let far = 1i128 << 41;
        assert!(within(V(far, far), V(far, far + 1_414), 1_000));
        assert!(!within(V(far, far), V(far, far + 1_415), 1_000));
        assert!(!within(V(i128::MAX, 1), V(0, 0), 1_000));
        assert!(!within(V(0, 0), V(0, 0), 1_000));
    }

    #[test]
    fn turns_are_classified_exactly() {
        assert_eq!(turn(V(10, 0), V(7, 0)), Turn::Straight);
        assert_eq!(turn(V(10, 0), V(5, 5)), Turn::Deg45);
        assert_eq!(turn(V(1_000_000, 0), V(707_107, 707_106)), Turn::Other);
        assert_eq!(turn(V(1_000_000, 0), V(1_000_000, 1_000_001)), Turn::Other);
        assert_eq!(turn(V(0, 3), V(-4, 0)), Turn::Right);
        assert_eq!(turn(V(1_000_000, 0), V(1, 1_000_000)), Turn::Other);
        assert_eq!(turn(V(10, 0), V(-5, 5)), Turn::Other, "135° is acute");
        assert_eq!(turn(V(10, 0), V(-1, 0)), Turn::Other, "a reversal");
        assert_eq!(turn(V(3, 4), V(-1, 7)), Turn::Deg45, "45° off the axes");
    }

    #[test]
    fn below_is_exact_at_its_edge() {
        // 90°: perpendicular isn't below, a hair inside is.
        assert!(!below(V(1, 0), V(0, 1), 90_000));
        assert!(below(V(1_000_000, 0), V(1, 1_000_000), 90_000));
        // 45° exactly: (1,0) and (1,1) meet at 45°, not below 45°, below 46°.
        assert!(!below(V(1, 0), V(1, 1), 45_000));
        assert!(below(V(1, 0), V(1, 1), 46_000));
        // Opposite directions: 180°, never below.
        assert!(!below(V(1, 0), V(-1, 0), 179_000));
        // 135° exactly against a 135° least, and below 136°.
        assert!(!below(V(1, 0), V(-1, 1), 135_000));
        assert!(below(V(1, 0), V(-1, 1), 136_000));
        // Board-sized directions don't overflow: 45° at 400 m.
        let m = 400_000_000_000;
        assert!(!below(V(m, 0), V(m, m), 45_000));
        assert!(below(V(m, 0), V(m, m + 1), 90_000));
        // The angle in millidegrees, through ryu-math, for messages.
        assert_eq!(mdeg(V(1, 0), V(0, 1)), 90_000);
        assert_eq!(mdeg(V(1, 0), V(1, 1)), 45_000);
    }
    #[test]
    fn a_sharp_join_is_an_acute_angle_and_a_right_angle_isnt() {
        use crate::board::file::CopperLayer;
        use crate::board::testing::*;
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (15 * MM, 5 * MM), (MM, 600 * UM), Some("a"))
            // Two tracks of net a meeting at 30° at (5, 5).
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 5 * MM), (5 * MM, 5 * MM)],
            )
            .track(
                "t2",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(5 * MM, 5 * MM), (2_402_000, 3_500_000)],
            )
            // A right angle: not acute.
            .track(
                "t4",
                "a",
                CopperLayer::Top,
                200 * UM,
                &[(2 * MM, 8 * MM), (5 * MM, 8 * MM), (5 * MM, 9 * MM)],
            );
        s.id = "b".into();
        let rules = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            None,
            Default::default(),
        );
        let f = acute_joins(&s, "b", &rules, &Scope::All);
        let got: Vec<(Vec<String>, &str)> = f
            .iter()
            .map(|f| (f.refs.clone(), f.details["with"].as_str().unwrap()))
            .collect();
        assert_eq!(
            got,
            vec![(vec!["b:track/t1".into(), "b:track/t2".into()], "track")]
        );
        // 30° to the millidegree it was drawn to.
        let angle = f[0].details["angle_mdeg"].as_i64().unwrap();
        assert!((angle - 30_000).abs() <= 2, "{:?}", f[0]);
        assert_eq!(f[0].details["rule_mdeg"], 90_000);
    }
}
