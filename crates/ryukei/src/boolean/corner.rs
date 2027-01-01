//! Whether crossings of three faces are of one point, proved.
//!
//! Each surface here is the zero set of its signed distance `f`, whose
//! gradient is the unit normal. Let `N` hold the three normals at a point
//! `x`, `s` be at most `N`'s least singular value, and let each gradient
//! turn by at most `k_i r` within `r` of `x`, `k` the root of the sum of
//! the squares of `k_i`. For two points of that ball, `F(p) - F(q) = M (p
//! - q)` with each row of `M` a gradient in the ball (the mean value
//! theorem), so `|F(p) - F(q)| >= (s - k r) |p - q|`. While `k r <= s / 2`:
//!
//! - the three surfaces have **at most one** common point in the ball;
//! - a point of it within `t` of each surface has that common point within
//!   `e = 2 sqrt(3) t / s`, if `e` about it is in the ball (the inverse
//!   function theorem with that bound).
//!
//! So a crossing within `s / (2 k) - e` of `x` is of `x`'s own common
//! point. It rests on the surfaces alone: not on the crossings found, nor
//! on the angles of fitted curves. Surfaces with no such bound here
//! (splines, swept ones, pipes, offsets) prove nothing.

use crate::geom::{Point3, Surface, Vector3};
use crate::tol::LINEAR_RESOLUTION;

/// How far from `p`, a crossing of `surfaces`, another no further off them
/// than `p` is proved to be of the same point, by the bound above. `None`
/// where none is.
pub(super) fn same_within(surfaces: [&Surface; 3], p: Point3) -> Option<f64> {
    let mut normals = [Vector3::ZERO; 3];
    let (mut off, mut turn) = (0.0f64, 0.0f64);
    for (s, n) in surfaces.into_iter().zip(&mut normals) {
        let foot = s.project(p);
        *n = s.normal(foot.param.0, foot.param.1)?.get();
        off = off.max(foot.distance);
        let k = turning(s, p, *n)?;
        turn += k * k;
    }
    // A matrix of three unit rows has a least singular value of at least
    // two thirds of its determinant. The part taken off is far above the
    // rounding of the normals and the product.
    let least = normals[0].cross(normals[1]).dot(normals[2]).abs() * (2.0 / 3.0) - 1e-9;
    if least <= 0.0 {
        return None;
    }
    // Rounding in the distances is far below a hundredth of resolution.
    let e = 2.0 * 1.7321 * (off + 0.01 * LINEAR_RESOLUTION) / least;
    let ball = least / (2.0 * crate::math::sqrt(turn));
    (ball > e).then_some(ball - e)
}

/// The most the unit gradient of a surface's signed distance turns per
/// metre about `p`, `n` the normal there: twice the greatest curvature at
/// `p`, which covers a ball of a third of the least radius, more than
/// [`same_within`]'s ever is (`s` is at most 2/3).
fn turning(s: &Surface, p: Point3, n: Vector3) -> Option<f64> {
    // From the axis.
    let out = || {
        let f = s.frame()?;
        let (d, z) = (p - f.origin(), f.z().get());
        Some((d - z * d.dot(z)).length())
    };
    let least = match s {
        Surface::Plane(_) => return Some(0.0),
        Surface::Cylinder(c) => c.radius(),
        Surface::Sphere(c) => c.radius(),
        // Round the tube, or round the axis. A torus crossing itself has
        // more sheets than its distance tells.
        Surface::Torus(t) if t.major() > t.minor() => t.minor().min(out()?),
        // Round the axis, and clear of the apex and the nappe past it.
        Surface::Cone(_) => {
            let q = out()?;
            let along = n.dot(s.frame()?.z().get()).abs();
            let height = q * crate::math::sqrt((1.0 - along * along).max(0.0));
            if height < q * along {
                height / along
            } else {
                q
            }
        }
        _ => return None,
    };
    (least > 0.0).then(|| 2.0 / least)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{Frame, Plane, Sphere, Torus};

    fn plane(origin: Point3, normal: Vector3) -> Surface {
        Surface::Plane(Plane::new(
            Frame::new(origin, normal, Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        ))
    }

    /// Two planes' line dips into a ball: two common points, `gap` apart.
    /// However near and however small the ball, one's crossing is never
    /// proved to be the other's.
    #[test]
    fn two_common_points_are_never_proved_one() {
        for r in [0.04, 1e-3, 1e-5, 4e-6, 1e-6, 1e-7] {
            let ball = Surface::Sphere(Sphere::new(Frame::WORLD, r).unwrap());
            for k in 0..60 {
                let gap = 1.9 * r * crate::math::exp(-0.3 * f64::from(k));
                let x = crate::math::sqrt(r * r - 0.25 * gap * gap);
                for lean in [0.1, 0.8, 1.5] {
                    let at = Point3::new(x, 0.0, 0.0);
                    let a = plane(at, Vector3::new(1.0, lean, 0.0));
                    let b = plane(at, Vector3::new(1.0, -lean, 0.0));
                    let p = Point3::new(x, 0.0, 0.5 * gap);
                    if let Some(d) = same_within([&ball, &a, &b], p) {
                        assert!(d < gap, "ball {r}, {gap} apart, {lean}: {d}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_nearly_tangent_corner_is_proved_where_its_radii_allow() {
        // #2760's torus and balls, and the same a millionth the size.
        let of = |k: f64| {
            let at = |x: f64, y: f64, z: f64| {
                Frame::new(
                    Point3::new(x * k, y * k, z * k),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap()
            };
            let ball = Surface::Sphere(Sphere::new(at(0.0, 0.0, 0.0), 0.04 * k).unwrap());
            let ring =
                Surface::Torus(Torus::new(at(0.01, 0.015, 0.0), 0.048 * k, 0.012 * k).unwrap());
            let larger = Surface::Sphere(Sphere::new(at(0.005, 0.025, -0.02), 0.065 * k).unwrap());
            let p = Point3::new(-0.020555 * k, -0.033464 * k, -0.007594 * k);
            same_within([&ball, &ring, &larger], p)
        };
        assert!(of(1.0).is_some_and(|d| d > 1e-7));
        assert_eq!(of(1e-6), None);
    }
}
