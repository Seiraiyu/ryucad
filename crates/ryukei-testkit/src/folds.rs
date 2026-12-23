//! Bodies whose offsets fold in part (ryukei 31.D, #1720), with
//! references computed apart from the kernel: an elliptic prism, whose
//! side's offset passes its focal surface near the ends of the major
//! axis first, and a spline ellipsoid. The shrunk prism's section is the
//! ellipse's inner parallel set, exact for a convex region as the
//! intersection of its supporting half-planes moved in; the shrunk
//! ellipsoid is counted on a grid by the distance to the ellipsoid
//! (Eberly's bisection). Seeded star prisms ([`fold_prism`]) for the
//! fold property, with their sections' erosions on a grid.

use core::f64::consts::PI;
use rayon::prelude::*;
use ryukei::geom::{
    Curve2, Ellipse2, Frame, Frame2, NurbsSurface, Point2, Point3, Rigid, Sphere, Surface, Vector2,
    Vector3,
};
use ryukei::math;
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
use ryukei::topo::Body;
use std::sync::Arc;

/// The ellipse of semi-axes `a` (on `x`) and `b` extruded `h` along `z`.
pub fn elliptic_prism(key: OpKey, a: f64, b: f64, h: f64) -> Option<Body> {
    let f = Frame2::new(Point2::ORIGIN, Vector2::new(1.0, 0.0), true).ok()?;
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: Curve2::Ellipse2(Ellipse2::new(f, a, b).ok()?),
                t0: 0.0,
                t1: 2.0 * PI,
            }],
        }],
    })
    .ok()?;
    Some(
        extrude(key, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
            .ok()?
            .0,
    )
}

/// The ellipsoid of semi-axes `axes` about the origin, its one face the
/// unit sphere's exact NURBS form scaled: its poles on `z`, its seam
/// where `y = 0` and `x > 0`.
pub fn ellipsoid(key: OpKey, axes: [f64; 3]) -> Option<Body> {
    let (mut b, _) = ryukei::primitive::sphere(key, 1.0, &Rigid::IDENTITY).ok()?;
    let s = Surface::Sphere(Sphere::new(Frame::WORLD, 1.0).ok()?);
    let (n, _) = s.to_nurbs([[0.0, 2.0 * PI], [-PI / 2.0, PI / 2.0]]).ok()?;
    let pts = n
        .control_points()
        .map(|p| Point3::new(axes[0] * p.x, axes[1] * p.y, axes[2] * p.z))
        .collect();
    let n = NurbsSurface::new(n.knots().clone(), pts, Some(n.weights().to_vec())).ok()?;
    let f = b.faces().next()?;
    let sense = b.face(f)?.sense;
    let id = b.add_surface(Surface::Nurbs(Arc::new(n)));
    ryukei::euler::set_surface(&mut b, f, id, sense).ok()?;
    Some(b)
}

/// The area and perimeter of the ellipse's inner parallel set at `d`
/// (every point at least `d` inside it): the box about the ellipse cut
/// by the `n` half-planes `x · u ≤ h(u) − d`, `h(u) = √(a² u_x² + b² u_y²)`
/// its support function. `None` where nothing is left.
pub fn eroded_ellipse(a: f64, b: f64, d: f64, n: usize) -> Option<(f64, f64)> {
    let mut poly = vec![
        Point2::new(-a, -b),
        Point2::new(a, -b),
        Point2::new(a, b),
        Point2::new(-a, b),
    ];
    for i in 0..n {
        let t = 2.0 * PI * i as f64 / n as f64;
        let (ux, uy) = (math::cos(t), math::sin(t));
        let reach = math::sqrt(a * a * ux * ux + b * b * uy * uy) - d;
        let side = |p: Point2| p.x * ux + p.y * uy - reach;
        let mut next = Vec::with_capacity(poly.len() + 1);
        for k in 0..poly.len() {
            let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
            let (sp, sq) = (side(p), side(q));
            if sp <= 0.0 {
                next.push(p);
            }
            if (sp < 0.0) != (sq < 0.0) && sp != sq {
                let s = sp / (sp - sq);
                next.push(Point2::new(p.x + s * (q.x - p.x), p.y + s * (q.y - p.y)));
            }
        }
        poly = next;
        if poly.len() < 3 {
            return None;
        }
    }
    let mut area = 0.0;
    let mut perimeter = 0.0;
    for k in 0..poly.len() {
        let (p, q) = (poly[k], poly[(k + 1) % poly.len()]);
        area += p.x * q.y - q.x * p.y;
        perimeter += p.distance(q);
    }
    Some((area / 2.0, perimeter))
}

/// The distance from `p` to the ellipsoid of semi-axes `axes` (Eberly,
/// "Distance from a Point to an Ellipse, an Ellipsoid, or a
/// Hyperellipsoid", by bisection on the Lagrange multiplier).
pub fn ellipsoid_distance(p: Point3, axes: [f64; 3]) -> f64 {
    // Sorted so the first axis is the largest, the point's coordinates
    // taken positive (the ellipsoid's symmetry).
    let mut pairs = [
        (axes[0], p.x.abs()),
        (axes[1], p.y.abs()),
        (axes[2], p.z.abs()),
    ];
    pairs.sort_by(|x, y| y.0.total_cmp(&x.0));
    let e = pairs.map(|x| x.0);
    let y = pairs.map(|x| x.1);
    let closest =
        |x: [f64; 3]| math::sqrt((0..3).map(|k| (x[k] - y[k]) * (x[k] - y[k])).sum::<f64>());
    if y[2] > 0.0 && y[1] > 0.0 && y[0] > 0.0 {
        // F(t) = Σ (e_k y_k / (t + e_k²))² − 1, decreasing for t > −e_2².
        let z = [y[0] / e[0], y[1] / e[1], y[2] / e[2]];
        let g = z.iter().map(|v| v * v).sum::<f64>() - 1.0;
        if g == 0.0 {
            return 0.0;
        }
        let sq = |v: f64| v * v;
        let r = [sq(e[0] / e[2]), sq(e[1] / e[2]), 1.0];
        let mut lo = z[2] - 1.0;
        let mut hi = if g < 0.0 {
            0.0
        } else {
            math::sqrt((0..3).map(|k| sq(r[k] * z[k])).sum::<f64>()) - 1.0
        };
        let mut s = 0.0;
        for _ in 0..200 {
            s = (lo + hi) / 2.0;
            if s == lo || s == hi {
                break;
            }
            let f: f64 = (0..3).map(|k| sq(r[k] * z[k] / (s + r[k]))).sum::<f64>() - 1.0;
            if f > 0.0 {
                lo = s;
            } else if f < 0.0 {
                hi = s;
            } else {
                break;
            }
        }
        let x = core::array::from_fn(|k| r[k] * y[k] / (s + r[k]));
        return closest(x);
    }
    // On a coordinate plane: the nearest point found by sampling the
    // ellipsoid finely about the best of a coarse pass, the plane's
    // closed forms being more cases than this reference needs.
    sampled_distance(p, axes)
}

fn sampled_distance(p: Point3, axes: [f64; 3]) -> f64 {
    let at = |u: f64, v: f64| {
        Point3::new(
            axes[0] * math::cos(v) * math::cos(u),
            axes[1] * math::cos(v) * math::sin(u),
            axes[2] * math::sin(v),
        )
    };
    let (mut bu, mut bv, mut best) = (0.0, 0.0, f64::INFINITY);
    let mut span = [2.0 * PI, PI];
    let mut centre = [PI, 0.0];
    for _ in 0..12 {
        for i in 0..=32 {
            for j in 0..=32 {
                let u = centre[0] + span[0] * (i as f64 / 32.0 - 0.5);
                let v = (centre[1] + span[1] * (j as f64 / 32.0 - 0.5)).clamp(-PI / 2.0, PI / 2.0);
                let dd = at(u, v).distance(p);
                if dd < best {
                    (bu, bv, best) = (u, v, dd);
                }
            }
        }
        centre = [bu, bv];
        span = [span[0] / 8.0, span[1] / 8.0];
    }
    best
}

/// The volume of the ellipsoid of semi-axes `axes` shrunk by `d` (every
/// point inside at least `d` from it) on an `n³` midpoint grid over its
/// box, and the bound on its error: the cells whose centre's distance
/// lies within a half-diagonal of `d` (the distance is 1-Lipschitz, so
/// every other cell lies wholly in or out).
pub fn shrunk_ellipsoid_volume(axes: [f64; 3], d: f64, n: usize) -> (f64, f64) {
    let h = axes.map(|x| 2.0 * x / n as f64);
    let cell = h[0] * h[1] * h[2];
    let half = math::sqrt(h[0] * h[0] + h[1] * h[1] + h[2] * h[2]) / 2.0;
    let (inside, near) = (0..n)
        .into_par_iter()
        .map(|i| {
            let mut c = (0usize, 0usize);
            for j in 0..n {
                for k in 0..n {
                    let p = Point3::new(
                        -axes[0] + (i as f64 + 0.5) * h[0],
                        -axes[1] + (j as f64 + 0.5) * h[1],
                        -axes[2] + (k as f64 + 0.5) * h[2],
                    );
                    let sq = |v: f64| v * v;
                    let q = sq(p.x / axes[0]) + sq(p.y / axes[1]) + sq(p.z / axes[2]);
                    if q >= 1.0 {
                        continue;
                    }
                    let dist = ellipsoid_distance(p, axes);
                    if dist >= d {
                        c.0 += 1;
                    }
                    if (dist - d).abs() <= half {
                        c.1 += 1;
                    }
                }
            }
            c
        })
        .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    (inside as f64 * cell, near as f64 * cell)
}

/// A seeded star prism for the fold property: a periodic cubic
/// B-spline through 8 to 12 radii in `[0.6, 1.0]` at even angles,
/// extruded `h`, with its section as a fine polygon, its least radius of
/// convex curvature (where its side first folds shrunk) and its section's
/// inradius on a grid (where it vanishes).
pub struct FoldPrism {
    pub body: Body,
    pub h: f64,
    pub polygon: Vec<Point2>,
    pub min_radius: f64,
    pub inradius: f64,
    field: Field2,
}

/// A distance field over a section's box: each cell's centre's distance
/// to the polygon, where the centre lies inside it.
struct Field2 {
    step: f64,
    inside: Vec<f64>,
}

/// The distance from `q` to the closed polygon `poly`.
fn polygon_distance(poly: &[Point2], q: Point2) -> f64 {
    let mut best = f64::INFINITY;
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        let ab = b - a;
        let t = ((q - a).dot(ab) / ab.dot(ab)).clamp(0.0, 1.0);
        best = best.min((a + ab * t).distance(q));
    }
    best
}

fn polygon_contains(poly: &[Point2], q: Point2) -> bool {
    let mut inside = false;
    for k in 0..poly.len() {
        let (a, b) = (poly[k], poly[(k + 1) % poly.len()]);
        if (a.y > q.y) != (b.y > q.y) && q.x < a.x + (q.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// The star prism of `seed` alone, `h` tall: its body, its section as a
/// polygon and its least radius of convex curvature, without
/// [`fold_prism`]'s grid (for the fuzz target).
pub fn star_prism(key: OpKey, seed: u64, h: f64) -> Option<(Body, Vec<Point2>, f64)> {
    let mut g = crate::Lcg::new(seed);
    let n = 8 + (g.next_u64() % 5) as usize;
    let step = 2.0 * PI / n as f64;
    let points: Vec<Point2> = (0..n)
        .map(|i| {
            let r = g.next_f64(0.6, 1.0);
            let (s, c) = math::sin_cos(step * i as f64);
            Point2::new(r * c, r * s)
        })
        .collect();
    let knots: Vec<f64> = (0..=n).map(|i| i as f64).collect();
    let kv = ryukei::geom::KnotVector::periodic(3, &knots, &vec![1; n + 1]).ok()?;
    let curve = ryukei::geom::NurbsCurve2::new(kv, points, None).ok()?;
    let [t0, t1] = curve.domain();
    // The polygon, and the least radius of convex curvature (the loop
    // runs anticlockwise).
    const SAMPLES: usize = 2048;
    let mut polygon = Vec::with_capacity(SAMPLES);
    let mut most = 0.0f64;
    for i in 0..SAMPLES {
        let e = curve.eval(t0 + (t1 - t0) * i as f64 / SAMPLES as f64);
        polygon.push(e.point);
        let speed = e.d1.length();
        let k = (e.d1.x * e.d2.y - e.d1.y * e.d2.x) / (speed * speed * speed);
        most = most.max(k);
    }
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments: vec![Segment {
                key: SegmentKey(1),
                curve: Curve2::Nurbs2(Arc::new(curve)),
                t0,
                t1,
            }],
        }],
    })
    .ok()?;
    let body = extrude(key, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
        .ok()?
        .0;
    let min_radius = if most > 0.0 {
        1.0 / most
    } else {
        f64::INFINITY
    };
    Some((body, polygon, min_radius))
}

/// The star prism of `seed` (see [`FoldPrism`]), `h` tall.
pub fn fold_prism(key: OpKey, seed: u64, h: f64) -> Option<FoldPrism> {
    let (body, polygon, min_radius) = star_prism(key, seed, h)?;
    // The distance field on a 400² grid over the unit box.
    const N: usize = 400;
    let lo = Point2::new(-1.0, -1.0);
    let cell = 2.0 / N as f64;
    let inside: Vec<f64> = (0..N * N)
        .into_par_iter()
        .map(|k| {
            let q = Point2::new(
                lo.x + ((k % N) as f64 + 0.5) * cell,
                lo.y + ((k / N) as f64 + 0.5) * cell,
            );
            if polygon_contains(&polygon, q) {
                polygon_distance(&polygon, q)
            } else {
                -1.0
            }
        })
        .collect();
    let inradius = inside.iter().copied().fold(0.0, f64::max);
    Some(FoldPrism {
        body,
        h,
        polygon,
        min_radius,
        inradius,
        field: Field2 { step: cell, inside },
    })
}

impl FoldPrism {
    /// The section's erosion by `d` on the grid: its area, and the bound
    /// on its error (the cells whose centre's distance lies within a
    /// half-diagonal of `d`, the distance being 1-Lipschitz).
    pub fn eroded_area(&self, d: f64) -> (f64, f64) {
        let cell = self.field.step * self.field.step;
        let half = self.field.step * core::f64::consts::SQRT_2 / 2.0;
        let mut area = 0.0;
        let mut bound = 0.0;
        for &x in &self.field.inside {
            if x < 0.0 {
                continue;
            }
            if x >= d {
                area += cell;
            }
            if (x - d).abs() <= half {
                bound += cell;
            }
        }
        (area, bound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circles_erosion_is_the_smaller_circle() {
        let (area, perimeter) = eroded_ellipse(1.0, 1.0, 0.25, 4096).unwrap();
        assert!((area - PI * 0.75 * 0.75).abs() < 1e-5, "{area}");
        assert!((perimeter - 2.0 * PI * 0.75).abs() < 1e-5, "{perimeter}");
        assert!(eroded_ellipse(1.0, 0.6, 0.61, 512).is_none());
    }

    #[test]
    fn distances_to_an_ellipsoid() {
        let axes = [1.0, 0.8, 0.6];
        // Inside on an axis, and off every axis.
        let d = ellipsoid_distance(Point3::new(0.0, 0.0, 0.1), axes);
        assert!((d - 0.5).abs() < 1e-6, "{d}");
        let p = Point3::new(0.3, 0.2, 0.1);
        let d = ellipsoid_distance(p, axes);
        assert!((d - sampled_distance(p, axes)).abs() < 1e-6, "{d}");
        // A sphere's distance is the radius less the point's.
        let d = ellipsoid_distance(Point3::new(0.1, 0.2, 0.3), [1.0, 1.0, 1.0]);
        assert!((d - (1.0 - math::sqrt(0.14))).abs() < 1e-9, "{d}");
    }
}
