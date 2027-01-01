//! Small holes near a round rim, written and read (issue #2829).

use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::{OpKey, ToolKey};
use ryukei::primitive;
use ryukei::topo::Body;
use ryustep::{Product, ReadOptions, WriteModel, WriteOptions, read, write};

/// A cone 8 µm in radius leaves a cylinder through its wall and through
/// its end, there by a hole of a few micrometres 57 µm in from the rim. Its
/// part past the end was read inside-out.
#[test]
fn a_needle_through_a_wall_and_an_end_reads_back() {
    let (can, _) = primitive::cylinder(
        OpKey(1),
        0.005106792366200545,
        0.010600038205074729,
        &Rigid::translation(Vector3::new(0.0, 0.0, -0.5 * 0.010600038205074729)),
    )
    .unwrap();
    let h = 0.02441923495122216;
    let x = Vector3::new(
        -0.6744799030380972,
        -0.7382930177624709,
        0.0005294534000450042,
    );
    let z = Vector3::new(
        -0.007725389841461318,
        0.006340562786393908,
        -0.9999500565605011,
    );
    let at = Point3::new(
        -0.003145180719524592,
        0.003950060468738533,
        0.005468125360759748,
    );
    let frame = Frame::new(at, z, x).unwrap();
    let (needle, _) = primitive::cone(
        OpKey(2),
        7.822186282707478e-6,
        h,
        &Rigid::translation(Vector3::new(0.0, 0.0, -0.5 * h)),
    )
    .unwrap();
    let tool = Tool {
        key: ToolKey(1),
        body: &needle,
        place: Rigid::from_frame(&frame),
    };
    let (body, _) = boolean(OpKey(3), BooleanOp::Unite, &can, &[tool]).unwrap();
    assert_eq!((check(&body), check_intersections(&body)), (vec![], vec![]));
    there_and_back(&body);
}

/// A 200 mm disc with a 1 mm hole and a 40 mm one with a 0.2 mm hole, each
/// 1% of the disc's width in from its rim. The hole's wall was read
/// inside-out where the hole lay between two of the samples the rim is
/// read at.
#[test]
fn a_disc_with_a_hole_by_its_rim_reads_back() {
    for (radius, hole, from_middle) in [(0.1, 0.0005, 0.0988), (0.02, 0.0001, 0.0198)] {
        let (disc, _) = primitive::cylinder(OpKey(1), radius, 0.01, &Rigid::IDENTITY).unwrap();
        let (rod, _) = primitive::cylinder(OpKey(2), hole, 0.03, &Rigid::IDENTITY).unwrap();
        for sixteenths in [0.0, 0.25, 0.5, 3.5] {
            let angle = sixteenths * core::f64::consts::TAU / 16.0;
            let (x, y) = (ryukei::math::cos(angle), ryukei::math::sin(angle));
            let tool = Tool {
                key: ToolKey(1),
                body: &rod,
                place: Rigid::translation(Vector3::new(from_middle * x, from_middle * y, -0.01)),
            };
            let (body, _) = boolean(OpKey(3), BooleanOp::Subtract, &disc, &[tool]).unwrap();
            there_and_back(&body);
        }
    }
}

/// Writes `body` and reads it: nothing turned, and as much inside it.
fn there_and_back(body: &Body) {
    let model = WriteModel {
        products: vec![Product {
            id: "part".into(),
            name: "part".into(),
            bodies: vec![body.clone()],
            ..Default::default()
        }],
    };
    let bytes = write(&model, &WriteOptions::default()).unwrap();
    let options = ReadOptions {
        key: OpKey(5),
        heal: Default::default(),
    };
    let mut bodies = read(&bytes, &options).unwrap().bodies;
    let (back, _, report) = bodies.remove(0).result.unwrap();
    assert_eq!((report.reversed, report.turned), (vec![], vec![]));
    assert_eq!((check(&back), check_intersections(&back)), (vec![], vec![]));
    let opts = MassOptions {
        chord: Some(1e-2),
        ..Default::default()
    };
    let volume = |b: &Body| mass(b, 1.0, &opts).unwrap().volume;
    let (was, is) = (volume(body), volume(&back));
    assert!((is.value() - was.value()).abs() <= is.bound() + was.bound());
}
