//! `measure::extent` and `measure::farthest` against dense sampling over
//! seeded placed primitives and their exact NURBS twins (design 1087):
//! every sample lies within the certified range, and each reported point
//! is a point of the body. Release only (minutes in a debug build):
//! `cargo test -p ryukei --release --test extent_props`.

use ryukei::geom::{Point3, Rigid, Vector3};
use ryukei::measure::{DistanceOptions, Entity, ExtentOptions, extent, farthest};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::Lcg;

/// A thousandth of the size: half these bodies are NURBS, whose certified
/// meshes at the default's chord take tens of seconds each.
const TOLERANCE: f64 = 1e-3;

fn solid(g: &mut Lcg, k: u128) -> Body {
    let at = Rigid::translation(Vector3::new(
        g.next_f64(-0.5, 0.5),
        g.next_f64(-0.5, 0.5),
        g.next_f64(-0.5, 0.5),
    ));
    let s = g.next_f64(0.3, 1.0);
    let key = OpKey(k);
    let mut b = match g.next_u64() % 5 {
        0 => primitive::block(key, s, s * 0.7, s * 0.4, &at),
        1 => primitive::cylinder(key, s / 2.0, s, &at),
        2 => primitive::sphere(key, s / 2.0, &at),
        3 => primitive::cone(key, s / 2.0, s, &at),
        _ => primitive::torus(key, s, s / 4.0, &at),
    }
    .unwrap()
    .0;
    if g.next_u64().is_multiple_of(2) {
        ryukei_testkit::nurbs::convert_body(&mut b).unwrap();
    }
    b
}

/// Points of the body: a fine mesh's positions, each on its surface.
fn samples(b: &Body) -> Vec<Point3> {
    tessellate(b, &MeshParams::new(2e-3, 0.1))
        .unwrap()
        .positions
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn every_sample_lies_within_the_certified_extent() {
    let mut g = Lcg::new(0x6578_7465);
    for k in 0..30u128 {
        let b = solid(&mut g, k + 1);
        let d = Vector3::new(
            g.next_f64(-1.0, 1.0),
            g.next_f64(-1.0, 1.0),
            g.next_f64(-1.0, 1.0),
        )
        .normalize()
        .unwrap();
        let e = extent(
            (&b, Entity::Body, &Rigid::IDENTITY),
            d,
            &ExtentOptions {
                tolerance: TOLERANCE,
                ..ExtentOptions::default()
            },
        )
        .unwrap();
        let along = |p: Point3| p.to_vector().dot(d.get());
        for p in samples(&b) {
            let v = along(p);
            assert!(
                v <= e.max.value() + e.max.bound() + 1e-9,
                "{k}: {v} > {:?}",
                e.max
            );
            assert!(
                v >= e.min.value() - e.min.bound() - 1e-9,
                "{k}: {v} < {:?}",
                e.min
            );
        }
        assert!((along(e.points[1]) - e.max.value()).abs() <= 1e-9);
        assert!((along(e.points[0]) - e.min.value()).abs() <= 1e-9);
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn every_sample_pair_lies_within_the_certified_farthest() {
    let mut g = Lcg::new(0x6661_7274);
    for k in 0..12u128 {
        let (a, b) = (solid(&mut g, 2 * k + 1), solid(&mut g, 2 * k + 2));
        let d = farthest(
            (&a, Entity::Body, &Rigid::IDENTITY),
            (&b, Entity::Body, &Rigid::IDENTITY),
            &DistanceOptions {
                tolerance: TOLERANCE,
                ..DistanceOptions::default()
            },
        )
        .unwrap();
        let (sa, sb) = (samples(&a), samples(&b));
        // Every sample pair is within reach; sampled sparsely to keep it quick.
        for p in sa.iter().step_by(11) {
            for q in sb.iter().step_by(11) {
                assert!(
                    p.distance(*q) <= d.distance.value() + d.distance.bound() + 1e-9,
                    "{k}"
                );
            }
        }
        assert!((d.points[0].distance(d.points[1]) - d.distance.value()).abs() <= 1e-9);
    }
}

/// Task 4's NURBS check (ryukei-testkit isn't reachable from a unit
/// test): a NURBS ball has no closed form, so `closed_only` refuses it and
/// the mesh path bounds it.
#[test]
fn a_nurbs_ball_is_meshed_and_closed_only_refuses_it() {
    let mut ball = primitive::sphere(OpKey(1), 0.5, &Rigid::IDENTITY)
        .unwrap()
        .0;
    ryukei_testkit::nurbs::convert_body(&mut ball).unwrap();
    let d = Vector3::new(0.3, -0.4, 1.0).normalize().unwrap();
    let o = ExtentOptions {
        tolerance: 1e-2,
        ..ExtentOptions::default()
    };
    let only = ExtentOptions {
        closed_only: true,
        ..o
    };
    assert!(extent((&ball, Entity::Body, &Rigid::IDENTITY), d, &only).is_err());
    let e = extent((&ball, Entity::Body, &Rigid::IDENTITY), d, &o).unwrap();
    assert!(e.max.holds(0.5, 1e-9) && e.max.bound() > 0.0, "{e:?}");
}
