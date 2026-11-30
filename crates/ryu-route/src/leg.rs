//! A leg between two points (design 1036): two segments, one along an
//! axis and one at 45°, in the order the posture asks; or two axis
//! segments; or one straight segment at any angle. Integers throughout,
//! so a diagonal is exactly 45°.

use ryu_board::geom::Point;

/// Which segment of a two-segment leg comes first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Posture {
    /// Along the axis first, then the diagonal.
    Straight,
    /// The diagonal first, then along the axis.
    Diagonal,
}

/// How a route turns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corners {
    /// 45° legs, sharp corners.
    Deg45,
    /// Two axis segments per leg.
    Deg90,
    /// 45° legs with tangent arcs at the corners ([`crate::corner`]).
    Arc,
    /// One straight segment per leg, at any angle.
    Any,
}

/// Whether a segment is along an axis or at exactly 45°.
pub fn octilinear(a: Point, b: Point) -> bool {
    let (dx, dy) = ((b.x - a.x).abs(), (b.y - a.y).abs());
    dx == 0 || dy == 0 || dx == dy
}

/// The leg's points from `a` to `b`, both included, repeated points
/// dropped.
pub fn leg(a: Point, b: Point, posture: Posture, corners: Corners) -> Vec<Point> {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let mid = match corners {
        Corners::Any => None,
        Corners::Deg90 => Some(match posture {
            Posture::Straight => Point::new(b.x, a.y),
            Posture::Diagonal => Point::new(a.x, b.y),
        }),
        Corners::Deg45 | Corners::Arc => {
            if octilinear(a, b) {
                None
            } else {
                let d = dx.abs().min(dy.abs());
                let diag = (dx.signum() * d, dy.signum() * d);
                Some(match posture {
                    Posture::Straight => Point::new(b.x - diag.0, b.y - diag.1),
                    Posture::Diagonal => Point::new(a.x + diag.0, a.y + diag.1),
                })
            }
        }
    };
    let mut out = vec![a];
    for p in mid.into_iter().chain([b]) {
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    out
}

/// The point of segment `a→b` nearest `q`, rounded.
pub fn nearest_on(a: Point, b: Point, q: Point) -> Point {
    let (dx, dy) = ((b.x - a.x) as i128, (b.y - a.y) as i128);
    let l2 = dx * dx + dy * dy;
    if l2 == 0 {
        return a;
    }
    let t = ((q.x - a.x) as i128 * dx + (q.y - a.y) as i128 * dy).clamp(0, l2);
    let r = |base: i64, d: i128| base + ((d * t + l2 / 2).div_euclid(l2)) as i64;
    Point::new(r(a.x, dx), r(a.y, dy))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    #[test]
    fn a_leg_is_straight_then_diagonal_or_the_other_way_in_every_octant() {
        for (dx, dy) in [
            (5, 2),
            (2, 5),
            (-5, 2),
            (-2, 5),
            (-5, -2),
            (-2, -5),
            (5, -2),
            (2, -5),
        ] {
            let a = P::new(0, 0);
            let b = P::new(dx * 1_000_000, dy * 1_000_000);
            for posture in [Posture::Straight, Posture::Diagonal] {
                let pts = leg(a, b, posture, Corners::Deg45);
                assert_eq!(pts.first(), Some(&a));
                assert_eq!(pts.last(), Some(&b));
                assert_eq!(pts.len(), 3, "{dx},{dy} {posture:?}");
                for w in pts.windows(2) {
                    assert!(octilinear(w[0], w[1]));
                }
                let first_axis = pts[0].x == pts[1].x || pts[0].y == pts[1].y;
                assert_eq!(first_axis, posture == Posture::Straight);
            }
        }
    }

    #[test]
    fn an_aligned_leg_is_one_segment_and_any_angle_is_one_segment() {
        let o = P::new(0, 0);
        assert_eq!(
            leg(o, P::new(7, 0), Posture::Straight, Corners::Deg45).len(),
            2
        );
        assert_eq!(
            leg(o, P::new(7, 7), Posture::Straight, Corners::Deg45).len(),
            2
        );
        assert_eq!(
            leg(o, P::new(7, 3), Posture::Straight, Corners::Any).len(),
            2
        );
    }

    #[test]
    fn ninety_degree_legs_are_two_axis_segments() {
        let o = P::new(0, 0);
        assert_eq!(
            leg(o, P::new(5, 3), Posture::Straight, Corners::Deg90),
            [o, P::new(5, 0), P::new(5, 3)]
        );
        assert_eq!(
            leg(o, P::new(5, 3), Posture::Diagonal, Corners::Deg90),
            [o, P::new(0, 3), P::new(5, 3)]
        );
    }
}
