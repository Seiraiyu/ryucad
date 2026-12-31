//! Tangent arcs at an octilinear path's corners (design 1036). A corner
//! turning by θ is replaced by the arc of radius `r` touching each side
//! `r·tan(θ/2)` from the corner; its three points are rounded to the
//! nanometre and the arc is the one through them (`Arc::through`), as a
//! track's file stores it. A corner without room on both sides stays
//! sharp.

use ryu_board::geom::{Arc, Edge, Point};

fn len(a: Point, b: Point) -> f64 {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    ryu_math::sqrt(dx * dx + dy * dy)
}

fn unit(a: Point, b: Point) -> (f64, f64) {
    let l = len(a, b);
    (((b.x - a.x) as f64) / l, ((b.y - a.y) as f64) / l)
}

/// Rounded half away from zero, the same on every platform.
fn round(v: f64) -> i64 {
    if v < 0.0 {
        -((-v + 0.5) as i64)
    } else {
        (v + 0.5) as i64
    }
}

fn at(p: Point, u: (f64, f64), d: f64) -> Point {
    Point::new(p.x + round(u.0 * d), p.y + round(u.1 * d))
}

/// One step of a path as a file stores it: a line to a point, or an arc
/// through `mid` to `to`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Line(Point),
    Arc { mid: Point, to: Point },
}

/// The edges `ops` make from `start`, as a track's file reads them: an
/// arc is the one through its three points (`Arc::through`), so what the
/// router judges is what the file draws.
pub fn edges(start: Point, ops: &[Op]) -> Vec<Edge> {
    let mut at = start;
    let mut out = Vec::with_capacity(ops.len());
    for op in ops {
        let e = match *op {
            Op::Line(to) => Edge::line(at, to),
            Op::Arc { mid, to } => match Arc::through(at, mid, to) {
                Some(a) => Edge::Arc(a),
                None => Edge::line(at, to),
            },
        };
        at = e.end();
        out.push(e);
    }
    out
}

/// The path through `pts` with each corner replaced by a tangent arc of
/// radius `r` where both sides have room; sharp elsewhere. As steps from
/// `pts[0]`.
pub fn rounded_ops(pts: &[Point], r: i64) -> Vec<Op> {
    rounded_ops_by(pts, |_| r)
}

/// [`rounded_ops`] with the corner at `pts[i]` taking `radius(i)` (ryueda
/// 8.C: a pair's halves turn on concentric arcs, the inside one tighter).
pub fn rounded_ops_by(pts: &[Point], radius: impl Fn(usize) -> i64) -> Vec<Op> {
    rounded_ops_within(pts, radius, false)
}

/// [`rounded_ops_by`]; with `halves`, an arc takes at most half of either
/// side it shares with another corner, the side before a sharp corner's
/// too (ryueda 27.D). Round an octagon's corner such an arc is no larger
/// than the circle the octagon stands round, so it keeps off it.
pub fn rounded_ops_within(pts: &[Point], radius: impl Fn(usize) -> i64, halves: bool) -> Vec<Op> {
    let n = pts.len();
    let mut out = Vec::new();
    if n < 2 {
        return out;
    }
    let mut from = pts[0];
    // What the corner before took from the start of the current segment.
    let mut used = 0.0;
    for i in 1..n {
        let c = pts[i];
        if i == n - 1 {
            if from != c {
                out.push(Op::Line(c));
            }
            break;
        }
        let r = radius(i);
        let (u, v) = (unit(pts[i - 1], c), unit(c, pts[i + 1]));
        let cos = (u.0 * v.0 + u.1 * v.1).clamp(-1.0, 1.0);
        // tan(θ/2) = √((1 − cos θ)/(1 + cos θ)) for the turn θ.
        let straight = cos >= 1.0 - 1e-12;
        let reverse = cos <= -1.0 + 1e-12;
        let t = if straight || reverse {
            0.0
        } else {
            r as f64 * ryu_math::sqrt((1.0 - cos) / (1.0 + cos))
        };
        let whole = len(pts[i - 1], c);
        let room_in = if halves && i > 1 {
            whole / 2.0
        } else {
            whole - used
        };
        // The far side keeps half for the next corner, unless it is the end.
        let room_out = if i + 1 == n - 1 {
            len(c, pts[i + 1])
        } else {
            len(c, pts[i + 1]) / 2.0
        };
        if straight || reverse || t < 1.0 || t > room_in || t > room_out {
            if from != c {
                out.push(Op::Line(c));
            }
            from = c;
            used = 0.0;
            continue;
        }
        let p = at(c, (-u.0, -u.1), t);
        let q = at(c, v, t);
        // The midpoint lies on the bisector, r/cos(θ/2) − r from the corner.
        let (bx, by) = (v.0 - u.0, v.1 - u.1);
        let bl = ryu_math::sqrt(bx * bx + by * by);
        let half_cos = ryu_math::sqrt((1.0 + cos) / 2.0);
        let m = at(c, (bx / bl, by / bl), r as f64 / half_cos - r as f64);
        if from != p {
            out.push(Op::Line(p));
        }
        if Arc::through(p, m, q).is_some() {
            out.push(Op::Arc { mid: m, to: q });
        } else {
            out.push(Op::Line(q));
        }
        from = q;
        used = t;
    }
    out
}

/// [`rounded_ops`] as edges.
pub fn rounded(pts: &[Point], r: i64) -> Vec<Edge> {
    if pts.is_empty() {
        return Vec::new();
    }
    edges(pts[0], &rounded_ops(pts, r))
}

/// The corner an arc's tangents make at its ends, rounded half up; `None`
/// for an arc of half a turn or more (its tangents never meet ahead).
pub fn tangent_corner(a: &Arc) -> Option<Point> {
    if a.sweep().abs() >= core::f64::consts::PI {
        return None;
    }
    let (s, e, c) = (a.start, a.end, a.centre);
    // Tangents: perpendicular to the radius at each end. Solve
    // s + t·u = e + k·v exactly: t = (w × v) / (u × v), w = e − s.
    let u = ((c.y - s.y) as i128, (s.x - c.x) as i128);
    let v = ((c.y - e.y) as i128, (e.x - c.x) as i128);
    let den = u.0 * v.1 - u.1 * v.0;
    if den == 0 {
        return None;
    }
    let w = ((e.x - s.x) as i128, (e.y - s.y) as i128);
    let tn = w.0 * v.1 - w.1 * v.0;
    let (tn, den) = if den < 0 { (-tn, -den) } else { (tn, den) };
    let r = |base: i64, d: i128| base + (d * tn * 2 + den).div_euclid(2 * den) as i64;
    Some(Point::new(r(s.x, u.0), r(s.y, u.1)))
}

/// A path's corner points and the radius that rounds them again
/// (ryueda 8.B's shove): lines give their points, a tangent arc the
/// corner its tangents make in place of its two tangent points, and the
/// radius is the largest arc's (0 without arcs). `None` when an arc isn't
/// a corner of less than half a turn.
pub fn unround(edges: &[Edge]) -> Option<(Vec<Point>, i64)> {
    let mut pts = vec![edges.first()?.start()];
    let mut r = 0;
    // The end of the arc before, standing for nothing once a line goes on
    // from it (it lies on the line to the next corner).
    let mut after_arc: Option<Point> = None;
    for e in edges {
        match e {
            Edge::Segment(s) => {
                after_arc = None;
                pts.push(s.b);
            }
            Edge::Arc(a) => {
                if let Some(q) = after_arc.take() {
                    // Two arcs in a row: the first's end is a real point.
                    pts.push(q);
                }
                // The line before ended where the arc starts: its corner
                // stands for both.
                if pts.len() > 1 && pts.last() == Some(&a.start) {
                    pts.pop();
                }
                pts.push(tangent_corner(a)?);
                after_arc = Some(a.end);
                r = r.max(ryu_math::sqrt(a.radius2() as f64) as i64);
            }
        }
    }
    if let Some(q) = after_arc {
        pts.push(q);
    }
    pts.dedup();
    Some((pts, r))
}

/// Straight steps through `pts`.
pub fn lines(pts: &[Point]) -> Vec<Op> {
    pts.windows(2)
        .filter(|w| w[0] != w[1])
        .map(|w| Op::Line(w[1]))
        .collect()
}

#[cfg(test)]
mod tests {

    #[test]
    fn rounded_ops_by_one_radius_is_rounded_ops() {
        let pts = [
            Point::new(0, 0),
            Point::new(2_000_000, 0),
            Point::new(3_000_000, 1_000_000),
            Point::new(3_000_000, 3_000_000),
        ];
        assert_eq!(
            rounded_ops_by(&pts, |_| 400_000),
            rounded_ops(&pts, 400_000)
        );
        let each = rounded_ops_by(&pts, |i| if i == 1 { 300_000 } else { 500_000 });
        assert_ne!(each, rounded_ops(&pts, 400_000));
    }
    use super::*;
    use ryu_board::geom::{Edge, Point as P};

    #[test]
    fn rounded_corners_unround_to_their_corners() {
        let pts = [
            P::new(0, 0),
            P::new(5_000_000, 0),
            P::new(8_000_000, 3_000_000),
            P::new(8_000_000, 9_000_000),
        ];
        let e = edges(pts[0], &rounded_ops(&pts, 1_000_000));
        assert!(e.iter().any(|x| matches!(x, Edge::Arc(_))), "{e:?}");
        let (back, r) = unround(&e).unwrap();
        assert_eq!(back.len(), 4, "{back:?}");
        for (a, b) in back.iter().zip(&pts) {
            assert!(
                (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2,
                "{a:?} {b:?}"
            );
        }
        // The arc's centre is the one through three rounded points: its
        // radius is within a few nanometres of the one asked.
        assert!((r - 1_000_000).abs() <= 10, "{r}");
        let straight = edges(pts[0], &lines(&pts));
        assert_eq!(unround(&straight), Some((pts.to_vec(), 0)));
    }

    #[test]
    fn a_right_angle_becomes_a_quarter_arc_tangent_to_both_sides() {
        let pts = [
            P::new(0, 0),
            P::new(10_000_000, 0),
            P::new(10_000_000, 10_000_000),
        ];
        let e = rounded(&pts, 2_000_000);
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].end(), P::new(8_000_000, 0));
        let Edge::Arc(a) = &e[1] else { panic!("{e:?}") };
        assert_eq!(a.end, P::new(10_000_000, 2_000_000));
        // The file keeps three points; the centre through them is the
        // asked one within the midpoint's rounding.
        assert!(
            (a.centre.x - 8_000_000).abs() <= 2 && (a.centre.y - 2_000_000).abs() <= 2,
            "{a:?}"
        );
        assert_eq!(e[2].end(), pts[2]);
    }

    #[test]
    fn a_forty_five_degree_corner_is_tangent_within_a_nanometre() {
        let pts = [
            P::new(0, 0),
            P::new(10_000_000, 0),
            P::new(20_000_000, 10_000_000),
        ];
        let e = rounded(&pts, 3_000_000);
        let Edge::Arc(a) = &e[1] else { panic!("{e:?}") };
        let r = ryu_math::sqrt(a.radius2() as f64);
        // A nanometre's rounding of the midpoint moves the radius by
        // r·δ/sagitta, about 7 nm here: tangent within that.
        assert!((r - 3_000_000.0).abs() <= 10.0, "{r}");
        assert!((a.centre.x - a.start.x).abs() <= 10, "{a:?}");
    }

    #[test]
    fn a_corner_without_room_stays_sharp() {
        let pts = [P::new(0, 0), P::new(1_000, 0), P::new(1_000, 1_000)];
        let e = rounded(&pts, 2_000_000);
        assert!(e.iter().all(|x| matches!(x, Edge::Segment(_))));
        assert_eq!(e.len(), 2);
    }
}
