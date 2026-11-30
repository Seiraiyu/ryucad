//! Offsets of an open polyline (design 1036, ryueda 8.C): each segment
//! moved `d` to its left (a negative `d`: to its right), each corner
//! mitred where the moved segments meet, so the distance holds on every
//! straight. f64 through `ryu_math::sqrt`, each point rounded half away
//! from zero once; the caller checks the result exactly.

use ryu_board::geom::Point;

fn round(v: f64) -> i64 {
    if v < 0.0 {
        -((-v + 0.5) as i64)
    } else {
        (v + 0.5) as i64
    }
}

/// The left unit normal of `a→b`.
fn normal(a: Point, b: Point) -> (f64, f64) {
    let (dx, dy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
    let l = ryu_math::sqrt(dx * dx + dy * dy);
    (-dy / l, dx / l)
}

/// `pts` moved `d` to the left of its direction, corners mitred; `Err(i)`
/// when segment `i` (from `pts[i]`) would turn back on itself (the inside
/// of a turn too tight for `d`), or corner `i` reverses.
pub fn polyline(pts: &[Point], d: f64) -> Result<Vec<Point>, usize> {
    let n = pts.len();
    if n < 2 {
        return Ok(pts.to_vec());
    }
    let normals: Vec<(f64, f64)> = pts.windows(2).map(|s| normal(s[0], s[1])).collect();
    let at = |p: Point, v: (f64, f64)| Point::new(p.x + round(v.0), p.y + round(v.1));
    let mut out = Vec::with_capacity(n);
    out.push(at(pts[0], (normals[0].0 * d, normals[0].1 * d)));
    for k in 1..n - 1 {
        let (a, b) = (normals[k - 1], normals[k]);
        let den = 1.0 + a.0 * b.0 + a.1 * b.1;
        if den < 1e-9 {
            return Err(k);
        }
        let m = ((a.0 + b.0) / den * d, (a.1 + b.1) / den * d);
        out.push(at(pts[k], m));
    }
    let last = normals[n - 2];
    out.push(at(pts[n - 1], (last.0 * d, last.1 * d)));
    // Every moved segment runs the way its own does.
    for i in 0..n - 1 {
        let (u, v) = (pts[i + 1].minus(pts[i]), out[i + 1].minus(out[i]));
        if u.0 * v.0 + u.1 * v.1 <= 0 {
            return Err(i);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    #[test]
    fn an_axis_segment_moves_exactly() {
        let a = polyline(&[P::new(0, 0), P::new(1_000_000, 0)], 100_000.0).unwrap();
        assert_eq!(a, [P::new(0, 100_000), P::new(1_000_000, 100_000)]);
        let b = polyline(&[P::new(0, 0), P::new(1_000_000, 0)], -100_000.0).unwrap();
        assert_eq!(b, [P::new(0, -100_000), P::new(1_000_000, -100_000)]);
    }

    #[test]
    fn a_45_degree_corner_is_mitred() {
        // Right along x, then up-right at 45°: the left offset's corner
        // lies d·tan(22.5°) before the corner on the first segment's line.
        let pts = [
            P::new(0, 0),
            P::new(1_000_000, 0),
            P::new(2_000_000, 1_000_000),
        ];
        let o = polyline(&pts, 100_000.0).unwrap();
        let t = 100_000.0 * (ryu_math::sqrt(2.0) - 1.0); // tan 22.5° = √2 − 1
        assert_eq!(o[1], P::new(1_000_000 - (t + 0.5) as i64, 100_000));
        // Each moved segment stays parallel to its own.
        let (d0, d1) = (o[1].minus(o[0]), o[2].minus(o[1]));
        assert_eq!(d0.1, 0);
        assert!((d1.0 - d1.1).abs() <= 1, "{d1:?}");
    }

    #[test]
    fn a_segment_too_short_for_the_inside_is_refused() {
        // A U-turn's inside, 50 µm across, offset 100 µm inward.
        let pts = [
            P::new(0, 0),
            P::new(1_000_000, 0),
            P::new(1_000_000, 50_000),
            P::new(0, 50_000),
        ];
        assert_eq!(polyline(&pts, 100_000.0), Err(1));
    }
}
