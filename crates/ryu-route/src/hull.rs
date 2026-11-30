//! Octagonal hulls round obstacles (design 1036): the box of an
//! obstacle's body grown by `g`, each corner cut at 45° no closer to the
//! box's corner than a disc of radius `g` reaches, so a path along the
//! hull keeps `g` from the body.

use ryu_board::geom::{Point, Rect};

/// 2 − √2 in millionths, rounded down: a cut of legs this long from the
/// grown box's corner stays outside the disc of radius `g` round the
/// box's corner, since its distance from that corner is (2g − c)/√2 ≥ g
/// exactly when c ≤ g(2 − √2).
const CUT_PPM: i128 = 585_786;

/// The counterclockwise octagon round `r` grown by `g`.
pub fn hull(r: Rect, g: i64) -> Vec<Point> {
    let (x0, y0, x1, y1) = (r.min.x - g, r.min.y - g, r.max.x + g, r.max.y + g);
    let c = (g as i128 * CUT_PPM / 1_000_000) as i64;
    vec![
        Point::new(x0 + c, y0),
        Point::new(x1 - c, y0),
        Point::new(x1, y0 + c),
        Point::new(x1, y1 - c),
        Point::new(x1 - c, y1),
        Point::new(x0 + c, y1),
        Point::new(x0, y1 - c),
        Point::new(x0, y0 + c),
    ]
}

/// The box round two boxes.
pub fn union(a: Rect, b: Rect) -> Rect {
    Rect::new(
        Point::new(a.min.x.min(b.min.x), a.min.y.min(b.min.y)),
        Point::new(a.max.x.max(b.max.x), a.max.y.max(b.max.y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;
    use ryu_copper::measure::{self, Body, Verdict};

    #[test]
    fn the_hull_clears_the_grown_body_and_its_edges_are_octilinear() {
        for (a, b, w, g) in [
            (P::new(0, 0), P::new(3_000_000, 1_000_000), 400_000, 300_000),
            (P::new(0, 0), P::new(0, 0), 600_000, 150_001),
            (P::new(-7, 3), P::new(5_000_000, -2_000_000), 1, 1_000_000),
        ] {
            let body = Body::stroke(a, b, w);
            let h = hull(body.bounds().unwrap(), g);
            assert_eq!(h.len(), 8);
            for i in 0..8 {
                assert!(crate::leg::octilinear(h[i], h[(i + 1) % 8]));
                let e = Body::stroke(h[i], h[(i + 1) % 8], 0);
                assert_eq!(measure::closer(&e, &body, g), Verdict::No, "{i}");
            }
        }
    }
}
