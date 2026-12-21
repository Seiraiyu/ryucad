//! One convex ring without the sweep (ryueda 21.D, #1112): what the
//! general boolean makes of a single counterclockwise convex ring, filled
//! alone, decided exactly, or `None` where the general path must decide.
//!
//! The general boolean snap-rounds the ring's edges through every hot
//! pixel they pass. A convex ring winding once has no crossings, so its
//! only hot pixels are its vertices; where no edge passes a vertex's
//! pixel but its own ends', every edge is one fragment, the ring is the
//! one ring traced, and tidying leaves its strictly convex vertices,
//! started at the least.

use ryu_board::geom::{Point, V, orient};

use super::snap::entry;
use super::{FillRule, Op, Polygon, Polygons, Rings};

/// Whether a direction lies in the upper half-turn (`y > 0`, or `y == 0`
/// and `x > 0`).
fn upper(d: V) -> bool {
    d.1 > 0 || (d.1 == 0 && d.0 > 0)
}

/// The ring without repeated consecutive vertices, when it is convex and
/// counterclockwise: every turn left or straight on, winding once.
pub(crate) fn convex_ccw(r: &[Point]) -> Option<Vec<Point>> {
    let mut v: Vec<Point> = Vec::with_capacity(r.len());
    for &p in r {
        if v.last() != Some(&p) {
            v.push(p);
        }
    }
    while v.len() > 1 && v.first() == v.last() {
        v.pop();
    }
    let n = v.len();
    if n < 3 {
        return None;
    }
    let mut halves = 0;
    for k in 0..n {
        let (a, b, c) = (v[k], v[(k + 1) % n], v[(k + 2) % n]);
        let (e, f) = (b.minus(a), c.minus(b));
        let o = orient(a, b, c);
        if o < 0 || (o == 0 && e.dot(f) <= 0) {
            return None;
        }
        if upper(e) != upper(f) {
            halves += 1;
        }
    }
    // Every turn is left or straight on, so the directions turn one way
    // round: twice across the half-turns' border is once round.
    (halves == 2).then_some(v)
}

/// Whether no edge of `v` passes the pixel of a vertex that isn't one of
/// its ends: then snap rounding leaves every edge whole. Round a convex
/// ring a vertex's distance from an edge's line rises and then falls, so
/// each edge looks at the vertices after it, and before it, only while
/// they lie within a nanometre of its line.
fn no_pixel_met(v: &[Point]) -> bool {
    let n = v.len();
    for k in 0..n {
        let (a, b) = (v[k], v[(k + 1) % n]);
        let d = b.minus(a);
        let reach = d.0.abs() + d.1.abs();
        // Farther than a nanometre from the line is past the pixel's
        // half-diagonal: |orient| = distance × |d|, and |d| <= reach.
        let near = |c: Point| orient(a, b, c).abs() <= reach;
        let meets = |c: Point| {
            c.x >= a.x.min(b.x) - 1
                && c.x <= a.x.max(b.x) + 1
                && c.y >= a.y.min(b.y) - 1
                && c.y <= a.y.max(b.y) + 1
                && entry(a, b, c).is_some()
        };
        let mut seen = 2;
        let mut j = (k + 2) % n;
        while seen < n && near(v[j]) {
            if meets(v[j]) {
                return false;
            }
            j = (j + 1) % n;
            seen += 1;
        }
        let mut j = (k + n - 1) % n;
        while seen < n && near(v[j]) {
            if meets(v[j]) {
                return false;
            }
            j = (j + n - 1) % n;
            seen += 1;
        }
    }
    true
}

/// The general boolean's answer for `op` of `a` by `rule_a` and an empty
/// `b`, when `a` is one convex counterclockwise ring whose edges no
/// vertex's pixel bends.
pub(crate) fn one_ring(a: &Rings, rule_a: FillRule, b: &Rings, op: Op) -> Option<Polygons> {
    if a.rings.len() != 1 || !b.rings.is_empty() {
        return None;
    }
    if !rule_a.inside(1) || rule_a.inside(0) || !op.apply(true, false) || op.apply(false, false) {
        return None;
    }
    let v = convex_ccw(&a.rings[0])?;
    if !no_pixel_met(&v) {
        return None;
    }
    let n = v.len();
    let mut outer: Vec<Point> = (0..n)
        .filter(|&k| orient(v[(k + n - 1) % n], v[k], v[(k + 1) % n]) > 0)
        .map(|k| v[k])
        .collect();
    let least = (0..outer.len()).min_by_key(|&k| outer[k]).unwrap_or(0);
    outer.rotate_left(least);
    Some(Polygons {
        polygons: vec![Polygon {
            outer,
            holes: Vec::new(),
        }],
        bound: a.bound.max(b.bound) + 1,
    })
}

/// The ring's box when it is an axis-aligned rectangle as booleans and
/// `rect_polys` give it: counterclockwise from its least corner, with
/// area.
fn as_rect(r: &[Point]) -> Option<ryu_board::geom::Rect> {
    let [p0, p1, p2, p3] = r else {
        return None;
    };
    let ok =
        p0.x < p2.x && p0.y < p2.y && p1.x == p2.x && p1.y == p0.y && p3.x == p0.x && p3.y == p2.y;
    ok.then(|| ryu_board::geom::Rect::new(*p0, *p2))
}

/// The general boolean's answer for two operands it needs no sweep for:
/// both without rings (nothing), an intersection with an operand without
/// rings (nothing), or two axis-aligned rectangles intersected (their
/// boxes' intersection: every vertex and crossing is an integer point,
/// so snap rounding moves nothing and splits edges only where they meet).
pub(crate) fn two_rings(
    a: &Rings,
    rule_a: FillRule,
    b: &Rings,
    rule_b: FillRule,
    op: Op,
) -> Option<Polygons> {
    let bound = a.bound.max(b.bound) + 1;
    let none = || Polygons {
        polygons: Vec::new(),
        bound,
    };
    if a.rings.is_empty() && b.rings.is_empty() {
        return Some(none());
    }
    if op != Op::Intersection {
        return None;
    }
    if a.rings.is_empty() || b.rings.is_empty() {
        return Some(none());
    }
    let ([ra], [rb]) = (a.rings.as_slice(), b.rings.as_slice()) else {
        return None;
    };
    if !rule_a.inside(1) || rule_a.inside(0) || !rule_b.inside(1) || rule_b.inside(0) {
        return None;
    }
    let (x, y) = (as_rect(ra)?, as_rect(rb)?);
    let (min, max) = (
        Point::new(x.min.x.max(y.min.x), x.min.y.max(y.min.y)),
        Point::new(x.max.x.min(y.max.x), x.max.y.min(y.max.y)),
    );
    if min.x >= max.x || min.y >= max.y {
        return Some(none());
    }
    Some(Polygons {
        polygons: vec![Polygon {
            outer: vec![min, Point::new(max.x, min.y), max, Point::new(min.x, max.y)],
            holes: Vec::new(),
        }],
        bound,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::poly::{FlattenOptions, disc, general};
    use ryu_board::testing::Lcg;

    fn p(x: i64, y: i64) -> Point {
        Point::new(x, y)
    }

    /// The fast answer, where there is one, is the general path's, bit for
    /// bit; and the shapes the fills grow most take it.
    fn same(ring: Vec<Point>, rule: FillRule, op: Op) -> bool {
        let a = Rings::new(vec![ring], 3);
        let b = Rings::default();
        match one_ring(&a, rule, &b, op) {
            Some(fast) => {
                assert_eq!(
                    fast,
                    general(&a, rule, &b, FillRule::NonZero, op),
                    "{:?}",
                    a.rings
                );
                true
            }
            None => false,
        }
    }

    #[test]
    fn a_convex_ring_alone_is_the_general_paths() {
        // A square, from any vertex, with straight-on vertices and repeats.
        assert!(same(
            vec![p(0, 0), p(10, 0), p(10, 10), p(0, 10)],
            FillRule::NonZero,
            Op::Union
        ));
        assert!(same(
            vec![p(10, 10), p(0, 10), p(0, 0), p(10, 0)],
            FillRule::Positive,
            Op::Union
        ));
        assert!(same(
            vec![
                p(0, 0),
                p(5, 0),
                p(10, 0),
                p(10, 0),
                p(10, 10),
                p(0, 10),
                p(0, 0)
            ],
            FillRule::NonZero,
            Op::Difference
        ));
        // Discs at every size the fills flatten, down to 3 nm across.
        for d in [3, 4, 7, 50, 999, 100_000, 600_000, 3_000_000] {
            let (pen, _) = disc(d, FlattenOptions::default().bound() as f64 / 2.0 - 1.0);
            if pen.len() >= 3 {
                assert!(same(pen, FillRule::Positive, Op::Union), "disc {d}");
            }
        }
        // Clockwise, concave, or wound twice: the general path decides.
        assert!(!same(
            vec![p(0, 0), p(0, 10), p(10, 10), p(10, 0)],
            FillRule::NonZero,
            Op::Union
        ));
        assert!(!same(
            vec![p(0, 0), p(10, 0), p(5, 2), p(10, 10), p(0, 10)],
            FillRule::NonZero,
            Op::Union
        ));
        let twice = vec![
            p(0, 0),
            p(10, 0),
            p(10, 10),
            p(0, 10),
            p(0, 0),
            p(10, 0),
            p(10, 10),
            p(0, 10),
        ];
        assert!(!same(twice.clone(), FillRule::NonZero, Op::Union));
        // An intersection with nothing: not this path's.
        assert!(!same(
            vec![p(0, 0), p(10, 0), p(10, 10), p(0, 10)],
            FillRule::NonZero,
            Op::Intersection
        ));
        // A vertex a fifth of a nanometre off an edge's line: the edge
        // (0,0)-(1000,2) passes y = 0.8 at x = 400, inside (400,1)'s pixel,
        // and the general path routes the edge through it.
        let met = vec![p(0, 0), p(1000, 2), p(400, 1)];
        assert!(!same(met.clone(), FillRule::NonZero, Op::Union));
        let a = Rings::new(vec![met], 3);
        let routed = general(
            &a,
            FillRule::NonZero,
            &Rings::default(),
            FillRule::NonZero,
            Op::Union,
        );
        assert!(
            routed.polygons.iter().all(|q| q.outer.len() != 3),
            "{routed:?}"
        );
        // On its neighbours' line, a vertex meets no pixel but its own.
        assert!(same(
            vec![p(0, 0), p(1000, 1), p(2000, 2), p(2001, 3), p(0, 1000)],
            FillRule::NonZero,
            Op::Union
        ));
    }

    #[test]
    fn seeded_convex_rings_are_the_general_paths() {
        let mut g = Lcg::new(0x21d0_0001);
        let mut taken = 0;
        for k in 0..4000 {
            // Hulls of seeded points at scales from 3 nm to 10 mm.
            let reach = [3, 8, 40, 1_000, 100_000, 10_000_000][k % 6];
            let n = g.range(3, 40) as usize;
            let mut pts: Vec<Point> = (0..n)
                .map(|_| p(g.range(0, reach), g.range(0, reach)))
                .collect();
            pts.sort();
            pts.dedup();
            if pts.len() < 3 {
                continue;
            }
            let hull = hull(&pts);
            if hull.len() < 3 {
                continue;
            }
            let rule = [FillRule::NonZero, FillRule::Positive, FillRule::EvenOdd][k % 3];
            let op = [Op::Union, Op::Difference, Op::Xor][(k / 3) % 3];
            if same(hull, rule, op) {
                taken += 1;
            }
        }
        assert!(taken > 2000, "only {taken} seeded hulls took the fast path");
    }

    fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Vec<Point> {
        vec![p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)]
    }

    fn same_two(a: Rings, b: Rings, op: Op) -> bool {
        match two_rings(&a, FillRule::NonZero, &b, FillRule::NonZero, op) {
            Some(fast) => {
                assert_eq!(
                    fast,
                    general(&a, FillRule::NonZero, &b, FillRule::NonZero, op),
                    "{a:?} {b:?}"
                );
                true
            }
            None => false,
        }
    }

    #[test]
    fn rectangles_and_empty_operands_are_the_general_paths() {
        let r = |x0, y0, x1, y1| Rings::new(vec![rect(x0, y0, x1, y1)], 1);
        let none = Rings::default();
        assert!(same_two(none.clone(), none.clone(), Op::Union));
        assert!(same_two(r(0, 0, 9, 9), none.clone(), Op::Intersection));
        assert!(same_two(none.clone(), r(0, 0, 9, 9), Op::Intersection));
        // Overlapping, nested, sharing an edge, touching at a corner or a
        // side, apart, and 2 nm apart as a tile's window and an area are.
        assert!(same_two(r(0, 0, 10, 10), r(5, 5, 15, 15), Op::Intersection));
        assert!(same_two(r(0, 0, 10, 10), r(2, 2, 8, 8), Op::Intersection));
        assert!(same_two(r(0, 0, 10, 10), r(0, 0, 10, 4), Op::Intersection));
        assert!(same_two(
            r(0, 0, 10, 10),
            r(10, 10, 20, 20),
            Op::Intersection
        ));
        assert!(same_two(
            r(0, 0, 10, 10),
            r(10, 0, 20, 10),
            Op::Intersection
        ));
        assert!(same_two(
            r(0, 0, 10, 10),
            r(30, 30, 40, 40),
            Op::Intersection
        ));
        assert!(same_two(
            r(8_480_000, 2_750_000, 9_760_000, 3_250_000),
            r(9_760_002, 2_749_998, 9_800_000, 3_250_002),
            Op::Intersection
        ));
        // Not this path's: a union of rectangles, a clockwise one, three rings.
        assert!(!same_two(r(0, 0, 10, 10), r(5, 5, 15, 15), Op::Union));
        let cw = Rings::new(vec![vec![p(0, 0), p(0, 10), p(10, 10), p(10, 0)]], 1);
        assert!(!same_two(cw, r(5, 5, 15, 15), Op::Intersection));
        // Four corners on a box's sides that aren't its rectangle: the
        // first edge tilts up to (10, 3).
        let tilted = Rings::new(vec![vec![p(0, 0), p(10, 3), p(10, 10), p(0, 10)]], 1);
        assert!(!same_two(tilted, r(5, 0, 15, 15), Op::Intersection));
        let two = Rings::new(vec![rect(0, 0, 4, 4), rect(6, 6, 9, 9)], 1);
        assert!(!same_two(two, r(0, 0, 10, 10), Op::Intersection));
    }

    #[test]
    fn seeded_rectangles_are_the_general_paths() {
        let mut g = Lcg::new(0x21d0_0002);
        for k in 0..4000 {
            let reach = [4, 30, 1_000, 8_000_000][k % 4];
            let mut one = || {
                let (x0, y0) = (g.range(0, reach), g.range(0, reach));
                let (x1, y1) = (x0 + g.range(1, reach), y0 + g.range(1, reach));
                Rings::new(vec![rect(x0, y0, x1, y1)], g.range(0, 3))
            };
            let (a, b) = (one(), one());
            assert!(same_two(a, b, Op::Intersection));
        }
    }

    /// The convex hull, counterclockwise from the least point, with the
    /// points along its edges kept (straight-on vertices to tidy).
    fn hull(pts: &[Point]) -> Vec<Point> {
        let mut lower: Vec<Point> = Vec::new();
        for &q in pts {
            while lower.len() >= 2 && orient(lower[lower.len() - 2], lower[lower.len() - 1], q) < 0
            {
                lower.pop();
            }
            lower.push(q);
        }
        let mut upper: Vec<Point> = Vec::new();
        for &q in pts.iter().rev() {
            while upper.len() >= 2 && orient(upper[upper.len() - 2], upper[upper.len() - 1], q) < 0
            {
                upper.pop();
            }
            upper.push(q);
        }
        lower.pop();
        upper.pop();
        lower.extend(upper);
        lower
    }
}
