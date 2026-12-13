//! Chains of plane line and arc segments (ryucad 42.D): offsets, samples,
//! loops turned counterclockwise, and a section along any chain (the
//! sheet `t` thick on one side, `section::bent` for lines and arcs). A
//! round bead's drawn line across its width.

use super::section::{arc, line};
use crate::geom::{Curve2, Point2, Vector2};
use crate::math;
use crate::sweep::Segment;
use core::f64::consts::TAU;

/// The shortest piece a chain keeps.
const SHORTEST: f64 = 10.0 * crate::tol::LINEAR_RESOLUTION;

fn unit(v: Vector2) -> Vector2 {
    let l = math::hypot(v.x, v.y);
    Vector2::new(v.x / l, v.y / l)
}

fn left(h: Vector2) -> Vector2 {
    Vector2::new(-h.y, h.x)
}

/// Whether `s` is a whole period of its curve (a sketch's circle), within
/// the angular resolution: `θ + 2π − θ` can miss 2π by a rounding.
pub(crate) fn whole(s: &Segment) -> bool {
    s.curve
        .period()
        .is_some_and(|p| ((s.t1 - s.t0).abs() - p).abs() <= crate::tol::ANGULAR_RESOLUTION)
}

/// A segment's ends: one point twice for a whole circle, so the arcs
/// made from them are whole again (`section::arc` turns a full turn
/// between equal ends), not a turn short by a rounding at the seam.
pub(crate) fn ends(s: &Segment) -> (Point2, Point2) {
    let a = s.curve.point(s.t0);
    (a, if whole(s) { a } else { s.curve.point(s.t1) })
}

/// Its unit tangent at `t`.
pub(crate) fn tangent(s: &Segment, t: f64) -> Option<Vector2> {
    s.curve.tangent(t).map(unit)
}

/// Each segment run by increasing parameter from where it starts to where
/// it ends (a sketch's segment walked backwards has `t0 > t1`), its key
/// kept. A whole circle is made again from its start, exactly `0..2π`. `None` for a curve that isn't a line or an arc.
pub(crate) fn forward(chain: &[Segment]) -> Option<Vec<Segment>> {
    chain
        .iter()
        .map(|s| {
            if s.t0 <= s.t1 && !whole(s) {
                return Some(s.clone());
            }
            let (a, b) = ends(s);
            match &s.curve {
                Curve2::Line2(_) => line(s.key.0, a, b),
                Curve2::Circle2(c) => arc(
                    s.key.0,
                    c.frame().origin(),
                    c.radius(),
                    a,
                    b,
                    !c.frame().is_ccw(),
                ),
                _ => None,
            }
        })
        .collect()
}

/// `s` run the other way, keyed `key`.
pub(crate) fn reversed(s: &Segment, key: u128) -> Option<Segment> {
    let (a, b) = ends(s);
    match &s.curve {
        Curve2::Line2(_) => line(key, b, a),
        Curve2::Circle2(c) => arc(
            key,
            c.frame().origin(),
            c.radius(),
            b,
            a,
            !c.frame().is_ccw(),
        ),
        _ => None,
    }
}

/// Each segment moved `d` to its left (right when negative): lines
/// shifted, arcs concentric, keyed `base + k`. `None` where an arc's
/// radius would go below the shortest piece or a line would vanish.
pub(crate) fn offset(chain: &[Segment], d: f64, base: u128) -> Option<Vec<Segment>> {
    chain
        .iter()
        .enumerate()
        .map(|(k, s)| {
            let key = base + k as u128;
            let (a, b) = ends(s);
            let na = left(tangent(s, s.t0)?);
            let nb = if whole(s) {
                na
            } else {
                left(tangent(s, s.t1)?)
            };
            match &s.curve {
                Curve2::Line2(_) => line(key, a + na * d, b + nb * d),
                Curve2::Circle2(c) => {
                    let centre = c.frame().origin();
                    // The centre on the left: a step left moves towards it.
                    let towards = (centre - a).dot(na) > 0.0;
                    let rho = if towards {
                        c.radius() - d
                    } else {
                        c.radius() + d
                    };
                    if rho < SHORTEST {
                        return None;
                    }
                    arc(key, centre, rho, a + na * d, b + nb * d, c.frame().is_ccw())
                }
                _ => None,
            }
        })
        .collect()
}

/// A polyline along `chain`: each line's ends, each arc in steps of at
/// most a 64th of a turn, its first point once.
pub(crate) fn sample(chain: &[Segment]) -> Vec<Point2> {
    let mut out = Vec::new();
    for s in chain {
        let n = match &s.curve {
            Curve2::Line2(_) => 1,
            _ => ((s.t1 - s.t0).abs() / (TAU / 64.0)).ceil().max(1.0) as usize,
        };
        let from = if out.is_empty() { 0 } else { 1 };
        for i in from..=n {
            out.push(s.curve.point(s.t0 + (s.t1 - s.t0) * i as f64 / n as f64));
        }
    }
    out
}

/// Twice the signed area a closed polyline bounds (positive
/// counterclockwise).
pub(crate) fn area2(p: &[Point2]) -> f64 {
    (0..p.len())
        .map(|k| {
            let (a, b) = (p[k], p[(k + 1) % p.len()]);
            a.x * b.y - a.y * b.x
        })
        .sum()
}

/// A closed loop run counterclockwise, keyed `base + k`.
pub(crate) fn counterclockwise(lp: &[Segment], base: u128) -> Option<Vec<Segment>> {
    if area2(&sample(lp)) > 0.0 {
        return Some(
            lp.iter()
                .enumerate()
                .map(|(k, s)| Segment {
                    key: crate::sweep::SegmentKey(base + k as u128),
                    ..s.clone()
                })
                .collect(),
        );
    }
    lp.iter()
        .rev()
        .enumerate()
        .map(|(k, s)| reversed(s, base + k as u128))
        .collect()
}

/// The closed section along `drawn` (a G1 chain, the drawn line), the
/// sheet `t` thick on its left when `on_left`, its right otherwise:
/// `100 + k` the drawn segments, `200 + k` their offsets, 1 the end cap
/// and 2 the start cap, as `section::bent` keys them.
pub(crate) fn section_of(drawn: &[Segment], t: f64, on_left: bool) -> Option<Vec<Segment>> {
    let d = if on_left { t } else { -t };
    let moved = offset(drawn, d, 200)?;
    let n = drawn.len();
    let mut out: Vec<Segment> = drawn
        .iter()
        .enumerate()
        .map(|(k, s)| Segment {
            key: crate::sweep::SegmentKey(100 + k as u128),
            ..s.clone()
        })
        .collect();
    out.push(line(1, ends(&drawn[n - 1]).1, ends(&moved[n - 1]).1)?);
    for k in (0..n).rev() {
        out.push(reversed(&moved[k], 200 + k as u128)?);
    }
    out.push(line(2, ends(&moved[0]).0, ends(&drawn[0]).0)?);
    Some(out)
}

/// A round bead's drawn line across its width (first coordinate) and
/// out of the sheet (second): a lead, a root fillet, the crown (an arc
/// of radius `(w²/4 + d²) / 2d` through `(±w/2, 0)` and `(0, ±d)`), the
/// other fillet and lead; the fillets' drawn radius `r` up (they turn
/// away from the sheet) and `r + t` down. `half_only`: from the crown
/// out. With the footprint's half-width; `None` where it can't be drawn.
pub(crate) fn round_drawn(
    w: f64,
    d: f64,
    t: f64,
    r: f64,
    up: bool,
    half_only: bool,
) -> Option<(Vec<Segment>, f64)> {
    if !(w > 0.0 && d > 0.0) {
        return None;
    }
    let sg = if up { 1.0 } else { -1.0 };
    let big = (0.25 * w * w + d * d) / (2.0 * d);
    let rf = if up { r } else { r + t };
    let lead = (r + t) + t;
    let c = Point2::new(0.0, sg * (d - big));
    let reach = (big + rf) * (big + rf) - (rf - d + big) * (rf - d + big);
    if reach <= 0.0 {
        return None;
    }
    let sf = -math::sqrt(reach);
    let f = Point2::new(sf, sg * rf);
    let tp = c + (f - c) * (big / (big + rf));
    let q = Point2::new(sf, 0.0);
    let half = -sf + lead;
    let mirror = |p: Point2| Point2::new(-p.x, p.y);
    let mut out = Vec::new();
    if !half_only {
        out.push(line(1, Point2::new(-half, 0.0), q)?);
        out.push(arc(2, f, rf, q, tp, up)?);
        out.push(arc(3, c, big, tp, mirror(tp), !up)?);
    } else {
        out.push(arc(3, c, big, Point2::new(0.0, sg * d), mirror(tp), !up)?);
    }
    out.push(arc(4, mirror(f), rf, mirror(tp), mirror(q), up)?);
    out.push(line(5, mirror(q), Point2::new(half, 0.0))?);
    Some((out, half))
}
