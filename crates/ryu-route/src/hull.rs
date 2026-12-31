//! Octagonal hulls round obstacles (design 1036): the box of an
//! obstacle's body grown by `g`, each corner cut at 45° no closer to the
//! box's corner than a disc of radius `g` reaches, so a path along the
//! hull keeps `g` from the body.

use ryu_board::geom::{Point, Rect, orient};
use ryu_copper::measure::Body;

/// 2 − √2 in millionths, rounded down: a cut of legs this long from the
/// grown box's corner stays outside the disc of radius `g` round the
/// box's corner, since its distance from that corner is (2g − c)/√2 ≥ g
/// exactly when c ≤ g(2 − √2).
const CUT_PPM: i128 = 585_786;

/// The counterclockwise box round `r` grown by `g`: what a route of right
/// angles walks round (ryueda 27.D, #2002).
pub fn square(r: Rect, g: i64) -> Vec<Point> {
    let (x0, y0, x1, y1) = (r.min.x - g, r.min.y - g, r.max.x + g, r.max.y + g);
    vec![
        Point::new(x0, y0),
        Point::new(x1, y0),
        Point::new(x1, y1),
        Point::new(x0, y1),
    ]
}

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

/// The counterclockwise hull round `body` grown by `g`, its edges along
/// the axes and at 45° (ryueda 27.D, #1999): a disc's octagon touches its
/// circle on every side, where the octagon round its box stood up to 8 %
/// of its radius off it at 45°; a stroke along an axis or at 45° (an
/// oblong hole, a track) takes the hull of its two ends'. Anything else
/// takes its box's.
pub fn round(body: &Body, g: i64) -> Option<Vec<Point>> {
    if let Some((a, b, w)) = body.pen_stroke()
        && crate::leg::octilinear(a, b)
    {
        let ring = segment(a, b, g + w / 2 + w % 2);
        if ring.len() >= 4 {
            return Some(ring);
        }
    }
    Some(hull(body.bounds()?, g))
}

/// The counterclockwise convex hull of the octagons of radius `g` round
/// `a` and `b` (ryueda 8.B): each octagon holds the disc of radius `g`
/// round its centre, so the hull holds the segment grown by `g`.
pub fn segment(a: Point, b: Point, g: i64) -> Vec<Point> {
    let mut pts: Vec<Point> = hull(Rect::new(a, a), g)
        .into_iter()
        .chain(hull(Rect::new(b, b), g))
        .collect();
    convex(&mut pts)
}

/// Andrew's monotone chain on exact orientations: the counterclockwise
/// convex hull of `pts`, collinear points dropped.
pub fn convex(pts: &mut Vec<Point>) -> Vec<Point> {
    pts.sort_by_key(|p| (p.x, p.y));
    pts.dedup();
    if pts.len() < 3 {
        return pts.clone();
    }
    let half = |it: &mut dyn Iterator<Item = Point>| {
        let mut h: Vec<Point> = Vec::new();
        for p in it {
            while h.len() >= 2 && orient(h[h.len() - 2], h[h.len() - 1], p) <= 0 {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
        h
    };
    let mut out = half(&mut pts.iter().copied());
    out.extend(half(&mut pts.iter().rev().copied()));
    out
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
    use ryu_copper::measure::{self, Verdict};

    #[test]
    fn a_segments_hull_holds_it_grown_and_is_convex() {
        for (a, b, g) in [
            (P::new(0, 0), P::new(5_000_000, 0), 300_000),
            (P::new(0, 0), P::new(3_000_000, 3_000_000), 250_001),
            (P::new(-7, 3), P::new(4_000_000, -1_000_000), 1),
            (P::new(1, 1), P::new(1, 1), 400_000),
        ] {
            let h = segment(a, b, g);
            let n = h.len();
            assert!(n >= 4, "{n}");
            for i in 0..n {
                let (p, q, r) = (h[i], h[(i + 1) % n], h[(i + 2) % n]);
                assert!(orient(p, q, r) > 0, "convex, counterclockwise at {i}");
                let e = Body::stroke(p, q, 0);
                assert_eq!(
                    measure::closer(&e, &Body::stroke(a, b, 0), g),
                    Verdict::No,
                    "{i}"
                );
            }
            if crate::leg::octilinear(a, b) {
                assert!(
                    n <= 10,
                    "an octilinear segment's hull is an octagon stretched: {n}"
                );
            }
        }
    }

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
