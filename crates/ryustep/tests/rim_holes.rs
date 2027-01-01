//! Small holes near a round rim, written and read (issue #2829).

use ryukei::boolean::{BooleanOp, Tool, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{
    Circle2, Curve2, Frame, Frame2, KnotVector, NurbsCurve2, Point2, Point3, Rigid, Vector2,
    Vector3,
};
use ryukei::measure::{MassOptions, mass};
use ryukei::name::{OpKey, ToolKey};
use ryukei::primitive;
use ryukei::sweep::{Loop, LoopKey, Profile, Segment, SegmentKey, ValidProfile, extrude};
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

/// A prism 1 cm high on the closed spline through `points`, with
/// round holes, each its middle and radius.
fn outlined(points: Vec<Point2>, holes: &[(Point2, f64)]) -> Body {
    let n = points.len();
    let knots: Vec<f64> = (0..=n).map(|i| i as f64).collect();
    let knots = KnotVector::periodic(3, &knots, &vec![1; n + 1]).unwrap();
    let rim = Curve2::Nurbs2(NurbsCurve2::new(knots, points, None).unwrap().into());
    let ring = |k: u128, curve: Curve2| {
        let (t0, t1) = (0.0, curve.period().unwrap());
        let key = SegmentKey(k);
        Loop {
            key: LoopKey(k),
            segments: vec![Segment { key, curve, t0, t1 }],
        }
    };
    let mut loops = vec![ring(1, rim)];
    for (k, &(middle, radius)) in (2..).zip(holes) {
        let at = Frame2::new(middle, Vector2::new(1.0, 0.0), true).unwrap();
        loops.push(ring(k, Curve2::Circle2(Circle2::new(at, radius).unwrap())));
    }
    let frame = Frame::WORLD;
    let profile = ValidProfile::new(Profile { frame, loops }).unwrap();
    let up = Frame::WORLD.z().get();
    extrude(OpKey(1), &profile, up, 0.0, 0.01).unwrap().0
}

/// A plate `w` by `h` mm with a tab `tab` wide and `long` long at `x` on
/// its top edge, its outline one closed spline with a control point a
/// millimetre from `start` on, and a hole in the tab.
fn tabbed([w, h]: [f64; 2], [tab, long]: [f64; 2], x: f64, start: [f64; 2], hole: f64) -> Body {
    let corners = [
        [0.0, 0.0],
        [w, 0.0],
        [w, h],
        [x + tab, h],
        [x + tab, h + long],
        [x, h + long],
        [x, h],
        [0.0, h],
    ];
    let mut points = vec![];
    for (i, a) in corners.iter().enumerate() {
        let b = corners[(i + 1) % corners.len()];
        let way = [b[0] - a[0], b[1] - a[1]].map(|d| if d == 0.0 { 0.0 } else { d.signum() });
        let steps = (b[0] - a[0]).abs() + (b[1] - a[1]).abs();
        for j in 0..steps as i32 {
            points.push([0, 1].map(|k| a[k] + way[k] * f64::from(j)));
        }
    }
    let first = points.iter().position(|&p| p == start).unwrap();
    points.rotate_left(first);
    let mm = |[x, y]: [f64; 2]| Point2::new(1e-3 * x, 1e-3 * y);
    let middle = mm([x + 0.5 * tab, h + 0.5 * long]);
    outlined(points.into_iter().map(mm).collect(), &[(middle, hole)])
}

/// A plate with a narrow tab, drawn as one closed spline, a hole in the
/// tab. The outline was first read at 16 points, none of them on the tab:
/// the hole was turned inside-out and nothing said (#2855's review). The
/// last two are the review's.
#[test]
fn a_hole_in_a_tab_of_a_spline_outline_reads_back() {
    for x in [10.0, 31.0, 52.0, 73.0] {
        let b = tabbed([100.0, 60.0], [5.0, 12.0], x, [0.0, 0.0], 1e-3);
        as_written(&b);
    }
    as_written(&tabbed(
        [112.0, 65.0],
        [6.0, 7.0],
        95.0,
        [0.0, 44.0],
        1.5e-3,
    ));
    as_written(&tabbed([87.0, 56.0], [7.0, 6.0], 58.0, [32.0, 0.0], 1.5e-3));
}

/// Wavy outlines of 30 to 37 control points, each one closed spline, with
/// two holes by the rim, the nearest 2 µm in from it: the review's, by its
/// seeds. A hole of each was turned.
#[test]
fn holes_by_a_wavy_spline_outline_read_back() {
    type Hole = ([f64; 2], f64);
    #[rustfmt::skip]
    const CASES: [(u64, [Hole; 2]); 5] = [
        (5332, [([-0.17402861007525822, 0.0002954886207678942], 0.0002754556041434338), ([0.13876987651715103, 0.054859403499932236], 0.00016019689733701528)]),
        (5769, [([-0.03174529564578605, -0.06253879842383006], 3.872012646569938e-5), ([-0.03973381680008088, 0.04752737239412531], 0.0003509082611982076)]),
        (5824, [([-0.016797373146042734, 0.05386836865750765], 9.844002834832147e-5), ([0.03640897723269761, 0.03611471708046074], 3.367686302779639e-5)]),
        (6026, [([-7.902122136424492e-5, 0.01283475582595447], 8.475447930920162e-5), ([-0.005049655265858944, 0.012486615955241793], 3.4196227826101784e-5)]),
        (6029, [([0.006483325542863112, 0.016016270039797484], 3.163227900081257e-5), ([-0.005117299362341161, 0.011744752133270704], 5.757744572740116e-5)]),
    ];
    for (seed, holes) in CASES {
        let mut g = ryukei_testkit::Lcg::new(0x2855_0000 + seed);
        let size = 5e-3 * ryukei::math::pow(100.0, g.next_f64(0.0, 1.0));
        let n = 8 + g.next_u64() % 30;
        let rim = (0..n).map(|i| {
            let angle = core::f64::consts::TAU * i as f64 / n as f64;
            let r = size * g.next_f64(0.7, 1.3);
            Point2::new(r * ryukei::math::cos(angle), r * ryukei::math::sin(angle))
        });
        let holes = holes.map(|([x, y], r)| (Point2::new(x, y), r));
        as_written(&outlined(rim.collect(), &holes));
    }
}

/// Writes `body` and reads it back with nothing turned.
fn as_written(body: &Body) -> Body {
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
    assert_eq!(check(&back), []);
    back
}

/// [`as_written`], the body read sound and as much inside it.
fn there_and_back(body: &Body) {
    let back = as_written(body);
    assert_eq!(check_intersections(&back), []);
    let opts = MassOptions {
        chord: Some(1e-2),
        ..Default::default()
    };
    let volume = |b: &Body| mass(b, 1.0, &opts).unwrap().volume;
    let (was, is) = (volume(body), volume(&back));
    assert!((is.value() - was.value()).abs() <= is.bound() + was.bound());
}
