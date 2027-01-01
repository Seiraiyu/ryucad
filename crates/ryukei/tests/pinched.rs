//! A body cut once and cut again, where the first cut left an outline that
//! nearly pinches shut: two edges nearer each other than their tolerances,
//! whose pcurves cross over (#2416).

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;

fn to(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn tool(body: &Body, place: Rigid) -> [Tool<'_>; 1] {
    [Tool {
        key: ToolKey(1),
        body,
        place,
    }]
}

/// A cylinder united with a box that stands out of it by one edge, by
/// under a nanometre at the edge's middle.
fn pinched() -> Body {
    let (r, h) = (0.07075818058049017, 0.19614668519505726);
    let (a, b, c) = (
        0.009837393567993772,
        0.004862277848949967,
        0.007147169767101795,
    );
    let z = Vector3::new(0.43147828122209453, 0.2639442990982111, 0.8626470308342695);
    let x = Vector3::new(
        0.26278097688270496,
        -0.9515460047376922,
        0.15970710396318405,
    );
    let at = Point3::new(
        -0.03335004870637039,
        0.05617543157901917,
        -0.07747438312399241,
    );
    let cylinder = primitive::cylinder(OpKey(1), r, h, &to(0.0, 0.0, -h / 2.0))
        .unwrap()
        .0;
    let block = primitive::block(OpKey(10), a, b, c, &to(-a / 2.0, -b / 2.0, -c / 2.0))
        .unwrap()
        .0;
    let place = Rigid::from_frame(&Frame::new(at, z, x).unwrap());
    boolean(
        OpKey(100),
        BooleanOp::Unite,
        &cylinder,
        &tool(&block, place),
    )
    .unwrap()
    .0
}

/// Balls cut out 2 to 3 mm inside the wall: 13 of the 40 came back uncut,
/// with no error, each classed as outside by a ray through the strip where
/// the two edges cross over.
#[test]
fn balls_inside_a_pinched_body_are_cut_out() {
    let body = pinched();
    let faces = body.faces().count();
    let ball = primitive::sphere(OpKey(60), 5e-5, &Rigid::IDENTITY)
        .unwrap()
        .0;
    for k in 0..40 {
        let t = 2e-3 * (f64::from(k) / 40.0 - 0.5);
        let place = to(-0.0292064 - t, 0.0503841 + t, -0.0822171);
        let cut = boolean(OpKey(200), BooleanOp::Subtract, &body, &tool(&ball, place))
            .unwrap()
            .0;
        assert_eq!(cut.faces().count(), faces + 1, "ball {k}'s cavity is lost");
    }
}

/// A point 8.5 mm inside the cylinder, and 0.26 mm or more from every
/// surface, was read as outside.
#[test]
fn a_point_far_inside_a_pinched_body_is_inside() {
    let p = Point3::new(
        -0.03279989411331582,
        0.05288506774641313,
        -0.08269838801514616,
    );
    assert_eq!(point_in_body(&pinched(), p), Ok(Inclusion::Inside));
}
