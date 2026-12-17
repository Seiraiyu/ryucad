//! Prisms for the fills past curvature (design 1448, plan 29.A): a
//! rectangle with rounded corners extruded, its corners arcs or their
//! exact NURBS forms, and a circle's exact NURBS form extruded. Their
//! offsets are known in closed form: Steiner's formula grown (every
//! section is convex), the inset rectangle or nothing shrunk past the
//! corners.

use core::f64::consts::{FRAC_PI_2, PI};
use ryukei::geom::{Circle2, Curve2, Frame, Frame2, Line2, Point2, Vector2, Vector3};
use ryukei::name::OpKey;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile};
use ryukei::topo::Body;
use std::sync::Arc;

/// An arc of `radius` about `centre` from `a0` to `a1`, or with `spline`
/// its exact NURBS form, with its parameters.
fn arc(
    centre: (f64, f64),
    radius: f64,
    a0: f64,
    a1: f64,
    spline: bool,
) -> Option<(Curve2, f64, f64)> {
    let f = Frame2::new(
        Point2::new(centre.0, centre.1),
        Vector2::new(1.0, 0.0),
        true,
    )
    .ok()?;
    let c = Curve2::Circle2(Circle2::new(f, radius).ok()?);
    if !spline {
        return Some((c, a0, a1));
    }
    let (n, m) = c.to_nurbs([a0, a1]).ok()?;
    Some((Curve2::Nurbs2(Arc::new(n)), m.to_nurbs(a0), m.to_nurbs(a1)))
}

fn extruded(key: OpKey, parts: Vec<(Curve2, f64, f64)>, h: f64) -> Option<Body> {
    let segments = parts
        .into_iter()
        .enumerate()
        .map(|(i, (curve, t0, t1))| Segment {
            key: SegmentKey(i as u128 + 1),
            curve,
            t0,
            t1,
        })
        .collect();
    let profile = ValidProfile::new(Profile {
        frame: Frame::WORLD,
        loops: vec![Loop {
            key: LoopKey(1),
            segments,
        }],
    })
    .ok()?;
    Some(
        ryukei::sweep::extrude(key, &profile, Vector3::new(0.0, 0.0, 1.0), 0.0, h)
            .ok()?
            .0,
    )
}

/// The rectangle `[0, a] × [0, b]` with its corners rounded to `q`,
/// extruded `h` along `z`; with `spline` its arcs are NURBS.
pub fn rounded_prism(key: OpKey, a: f64, b: f64, h: f64, q: f64, spline: bool) -> Option<Body> {
    let line = |p: (f64, f64), s: (f64, f64)| -> Option<(Curve2, f64, f64)> {
        let (p, s) = (Point2::new(p.0, p.1), Point2::new(s.0, s.1));
        Some((
            Curve2::Line2(Line2::through(p, s).ok()?),
            0.0,
            p.distance(s),
        ))
    };
    let parts = vec![
        line((q, 0.0), (a - q, 0.0))?,
        arc((a - q, q), q, -FRAC_PI_2, 0.0, spline)?,
        line((a, q), (a, b - q))?,
        arc((a - q, b - q), q, 0.0, FRAC_PI_2, spline)?,
        line((a - q, b), (q, b))?,
        arc((q, b - q), q, FRAC_PI_2, PI, spline)?,
        line((0.0, b - q), (0.0, q))?,
        arc((q, q), q, PI, PI + FRAC_PI_2, spline)?,
    ];
    extruded(key, parts, h)
}

/// A circle of radius `r` about the origin as its exact NURBS form,
/// extruded `h` along `z`: its side an extrusion, its rims spline
/// circles.
pub fn spline_cylinder(key: OpKey, r: f64, h: f64) -> Option<Body> {
    let (c, t0, t1) = arc((0.0, 0.0), r, 0.0, 2.0 * PI, true)?;
    extruded(key, vec![(c, t0, t1)], h)
}

/// The volume of every point within `d` of a prism `l` long whose
/// convex section has area `area` and perimeter `perimeter` (Steiner's
/// formula, at any `d ≥ 0`).
pub fn grown_volume(area: f64, perimeter: f64, l: f64, d: f64) -> f64 {
    l * (area + perimeter * d + PI * d * d)
        + 2.0 * (area * d + perimeter * PI * d * d / 4.0 + PI * 2.0 * d * d * d / 3.0)
}

/// The rounded rectangle's area and perimeter.
pub fn rounded_section(a: f64, b: f64, q: f64) -> (f64, f64) {
    (
        a * b - (4.0 - PI) * q * q,
        2.0 * (a + b) - 8.0 * q + 2.0 * PI * q,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prisms_and_cylinders_build() {
        for spline in [false, true] {
            let b = rounded_prism(OpKey(1), 1.0, 0.6, 0.5, 0.05, spline).unwrap();
            assert_eq!(ryukei::check::check(&b), []);
            assert_eq!(b.counts().faces, 10);
        }
        let c = spline_cylinder(OpKey(2), 0.5, 1.0).unwrap();
        assert_eq!(ryukei::check::check(&c), []);
        assert_eq!(c.counts().faces, 3);
        // A cylinder r = 1, h = 1 grown by 1: π·4 + 2π + π² + 4π/3.
        let want = core::f64::consts::PI * (4.0 + 2.0 + 4.0 / 3.0)
            + core::f64::consts::PI * core::f64::consts::PI;
        assert!(
            (grown_volume(core::f64::consts::PI, 2.0 * core::f64::consts::PI, 1.0, 1.0) - want)
                .abs()
                < 1e-12
        );
    }
}
