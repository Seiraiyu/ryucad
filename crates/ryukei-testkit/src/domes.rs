//! Bodies whose faces reach a pole or lie near their focal surface, for
//! the offsets at poles (design 1448, plan 29.B), with their offsets'
//! volumes in closed form: a sphere, the half of one above `z = 0` (a
//! dome), a torus with a toroidal cavity, and a cylinder with filleted
//! rims, each with its curved faces as their exact NURBS forms when
//! `spline`.

use core::f64::consts::PI;
use ryukei::blend::{BlendKind, EdgeBlend, blend};
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Surface, Vector3};
use ryukei::name::{Derive, FaceRole, Name, OpKey, Role};
use ryukei::primitive;
use ryukei::topo::Body;

/// A sphere of radius `r` about the origin.
pub fn sphere(key: OpKey, r: f64, spline: bool) -> Option<Body> {
    let (mut b, _) = primitive::sphere(key, r, &Rigid::IDENTITY).ok()?;
    if spline {
        crate::nurbs::convert_body(&mut b).ok()?;
    }
    Some(b)
}

/// The half of a sphere of radius `r` about the origin above `z = 0`:
/// one pole, and a rim on the plane. Only the spherical face is a spline
/// when `spline` (the rim's edge with it).
pub fn dome(key: OpKey, r: f64, spline: bool) -> Option<Body> {
    let (s, _) = primitive::sphere(key, r, &Rigid::IDENTITY).ok()?;
    let side = 4.0 * r;
    let (cut, _) = primitive::block(OpKey(key.0 ^ 1), side, side, side, &Rigid::IDENTITY).ok()?;
    let tool = Tool {
        key: ToolKey(1),
        body: &cut,
        place: Rigid::translation(Vector3::new(-side / 2.0, -side / 2.0, -side)),
    };
    let mut d = boolean(OpKey(key.0 ^ 2), BooleanOp::Subtract, &s, &[tool])
        .ok()?
        .0;
    if spline {
        crate::nurbs::convert_where(&mut d, |s| matches!(s, Surface::Sphere(_))).ok()?;
    }
    Some(d)
}

/// A torus of major radius `major` and minor radius `outer` about `z`,
/// less a torus of minor radius `inner` on the same core circle: a closed
/// shell whose cavity's face lies `inner` from its core circle.
pub fn torus_shell(key: OpKey, major: f64, outer: f64, inner: f64, spline: bool) -> Option<Body> {
    let (o, _) = primitive::torus(key, major, outer, &Rigid::IDENTITY).ok()?;
    let (i, _) = primitive::torus(OpKey(key.0 ^ 1), major, inner, &Rigid::IDENTITY).ok()?;
    let tool = Tool {
        key: ToolKey(1),
        body: &i,
        place: Rigid::IDENTITY,
    };
    let mut b = boolean(OpKey(key.0 ^ 2), BooleanOp::Subtract, &o, &[tool])
        .ok()?
        .0;
    if spline {
        crate::nurbs::convert_body(&mut b).ok()?;
    }
    Some(b)
}

/// A cylinder of radius `r` and height `h` whose two rims are filleted
/// at `q`.
pub fn rimmed_cylinder(key: OpKey, r: f64, h: f64, q: f64, spline: bool) -> Option<Body> {
    let (c, _) = primitive::cylinder(key, r, h, &Rigid::IDENTITY).ok()?;
    let face = |role: FaceRole| Name::derive(key, Role::Face(role), &[]);
    let edge = |a: FaceRole, b: FaceRole| {
        let mut f = [face(a), face(b)];
        f.sort();
        Name::derive(key, Role::Edge, &f)
    };
    let blends = [FaceRole::Top, FaceRole::Bottom].map(|role| EdgeBlend {
        edge: edge(FaceRole::Side, role),
        kind: BlendKind::Fillet { radius: q },
    });
    let (mut b, _) = blend(OpKey(key.0 ^ 1), &c, &blends).ok()?;
    if spline {
        crate::nurbs::convert_body(&mut b).ok()?;
    }
    Some(b)
}

/// The volume of a ball of radius `r`.
pub fn ball_volume(r: f64) -> f64 {
    4.0 / 3.0 * PI * r * r * r
}

/// The dome of radius `r` grown by `d`, by Steiner's formula: `V + S d +
/// M d² + 4/3 π d³` with `S = 3 π r²` and `M` the integral of the mean
/// curvature, `2 π r` over the spherical face and `π² r / 2` along the
/// rim (its exterior angle `π/2` times its length over 2).
pub fn dome_grown(r: f64, d: f64) -> f64 {
    let m = 2.0 * PI * r + PI * PI * r / 2.0;
    2.0 / 3.0 * PI * (r * r * r) + 3.0 * PI * r * r * d + m * d * d + 4.0 / 3.0 * PI * (d * d * d)
}

/// The dome of radius `r` shrunk by `d < r / 2`: the cap of the sphere of
/// radius `r − d` above `z = d`, of height `r − 2 d`.
pub fn dome_shrunk(r: f64, d: f64) -> f64 {
    let (rho, h) = (r - d, r - 2.0 * d);
    PI * h * h * (3.0 * rho - h) / 3.0
}

/// A solid torus's volume by Pappus: `2 π² R r²`.
pub fn pappus(major: f64, minor: f64) -> f64 {
    2.0 * PI * PI * major * minor * minor
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryukei::check::{check, check_intersections};
    use ryukei::mesh::{MeshParams, tessellate};

    fn volume(b: &Body) -> f64 {
        assert_eq!(check(b), []);
        assert_eq!(check_intersections(b), []);
        let m = tessellate(b, &MeshParams::new(1e-3, 0.1)).unwrap();
        assert_eq!(m.faults, []);
        crate::mesh::volume_and_area(&m).0
    }

    #[test]
    fn bodies_with_poles_build() {
        for spline in [false, true] {
            let s = sphere(OpKey(0x29b0), 0.3, spline).unwrap();
            let v = volume(&s);
            assert!(
                (v - ball_volume(0.3)).abs() < 1e-3 * ball_volume(0.3),
                "{v}"
            );
            let d = dome(OpKey(0x29b1), 0.3, spline).unwrap();
            let v = volume(&d);
            let want = ball_volume(0.3) / 2.0;
            assert!((v - want).abs() < 1e-3 * want, "{v}");
            let t = torus_shell(OpKey(0x29b2), 3.0, 1.0, 0.7, spline).unwrap();
            let v = volume(&t);
            let want = pappus(3.0, 1.0) - pappus(3.0, 0.7);
            assert!((v - want).abs() < 1e-3 * want, "{v}");
            assert!(rimmed_cylinder(OpKey(0x29b3), 0.3, 0.6, 0.05, spline).is_some());
        }
        // The shrunk dome's cap at zero is the dome; grown by zero too.
        assert!((dome_shrunk(0.3, 0.0) - ball_volume(0.3) / 2.0).abs() < 1e-15);
        assert!((dome_grown(0.3, 0.0) - ball_volume(0.3) / 2.0).abs() < 1e-15);
    }
}
