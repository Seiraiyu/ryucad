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

/// The path through `pts` with each corner replaced by a tangent arc of
/// radius `r` where both sides have room; sharp elsewhere.
pub fn rounded(pts: &[Point], r: i64) -> Vec<Edge> {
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
                out.push(Edge::line(from, c));
            }
            break;
        }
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
        let room_in = len(pts[i - 1], c) - used;
        // The far side keeps half for the next corner, unless it is the end.
        let room_out = if i + 1 == n - 1 {
            len(c, pts[i + 1])
        } else {
            len(c, pts[i + 1]) / 2.0
        };
        if straight || reverse || t < 1.0 || t > room_in || t > room_out {
            if from != c {
                out.push(Edge::line(from, c));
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
            out.push(Edge::line(from, p));
        }
        match Arc::through(p, m, q) {
            Some(a) => out.push(Edge::Arc(a)),
            None => out.push(Edge::line(p, q)),
        }
        from = q;
        used = t;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::{Edge, Point as P};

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
