//! Slanted bores (#2583). A bore leaning over cuts a long thin oval, and
//! the points it is traced at can be so far apart that one step goes round
//! the oval's tip. The tangent at such a point was turned to agree with
//! that step, so it ran backwards: the edge kinked there, within
//! resolution of both surfaces, and the cut came back as a success whose
//! edge ran back along itself. Some of those bodies couldn't be meshed.

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Curve, Frame, Point3, Rigid, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;

fn volume(b: &Body) -> f64 {
    let opts = MassOptions {
        chord: Some(1e-2),
        ..MassOptions::default()
    };
    mass(b, 1.0, &opts).unwrap().volume.value()
}

fn run(op: BooleanOp, a: &Body, b: &Body, place: Rigid) -> Body {
    let tool = Tool {
        key: ToolKey(1),
        body: b,
        place,
    };
    boolean(OpKey(100), op, a, &[tool]).unwrap().0
}

/// A sound body that meshes, and whose spline edges never turn back: the
/// tangents at neighbouring samples, finer than any span, agree.
fn sound(b: &Body, chord: f64) {
    assert_eq!(check(b), []);
    assert_eq!(check_intersections(b), []);
    let mesh = tessellate(b, &MeshParams::new(chord, 0.3)).unwrap();
    assert!(mesh.faults.is_empty(), "{:?}", mesh.faults);
    for e in b.edges() {
        let edge = b.edge(e).unwrap();
        let Some(Curve::Nurbs(c)) = b.curve(edge.curve) else {
            continue;
        };
        let knots = c.knots().flat();
        let mut last: Option<Vector3> = None;
        for w in knots.windows(2).filter(|w| w[1] > w[0]) {
            for k in 0..8 {
                let d = c.eval(w[0] + (w[1] - w[0]) * f64::from(k) / 8.0).d1;
                assert!(last.is_none_or(|l| l.dot(d) > 0.0), "{e:?} at {}", w[0]);
                last = Some(d);
            }
        }
    }
}

/// What the rod takes from `base` and what they share, both sound and
/// together the whole; and the shared volume.
fn bored(base: &Body, rod: &Body, place: Rigid, chord: f64) -> f64 {
    let cut = run(BooleanOp::Subtract, base, rod, place);
    let common = run(BooleanOp::Intersect, base, rod, place);
    sound(&cut, chord);
    sound(&common, chord);
    assert!(cut.faces().count() > base.faces().count());
    let (whole, cut, common) = (volume(base), volume(&cut), volume(&common));
    assert!(
        (cut + common - whole).abs() <= 1e-6 * whole,
        "{cut} and {common} of {whole}"
    );
    common
}

/// A rod about its own middle.
fn rod(r: f64, len: f64) -> Body {
    let middle = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
    primitive::cylinder(OpKey(5), r, len, &middle).unwrap().0
}

fn leaning(at: f64, z: [f64; 3], x: [f64; 3]) -> Rigid {
    let [z, x] = [z, x].map(|[a, b, c]| Vector3::new(a, b, c));
    Rigid::from_frame(&Frame::new(Point3::new(at, 0.0, 0.0), z, x).unwrap())
}

#[test]
fn a_block_shaped_by_a_large_ring_is_bored() {
    let (major, minor) = (77.61523999499124, 25.87174666499708);
    let ring = primitive::torus(OpKey(1), major, minor, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let corner = Vector3::new(
        103.4608185005004,
        -0.017268477676511487,
        -0.025472674423569937,
    );
    let block = primitive::block(
        OpKey(4),
        0.05648691842969631,
        0.05970823530743421,
        0.044143676081418656,
        &Rigid::translation(corner),
    )
    .unwrap()
    .0;
    let shaped = run(BooleanOp::Intersect, &block, &ring, Rigid::IDENTITY);
    let place = leaning(
        103.48133796814535,
        [
            0.035373286590877184,
            -0.8887016322568437,
            0.4571193929596309,
        ],
        [-0.7271351358808226, 0.29089856570065264, 0.6218138938950148],
    );
    bored(
        &shaped,
        &rod(0.007164988236892105, 0.35824941184460524),
        place,
        1e-4,
    );
}

/// The kink that meshed: v0.13.6's `ryucad check` passed the body.
#[test]
fn a_half_millimetre_hole_through_a_cone() {
    let big = 0.09006326212744839;
    let down = Rigid::translation(Vector3::new(0.0, 0.0, -big * 1.5));
    let cone = primitive::cone(OpKey(1), big * 3.0, big * 2.25, &down)
        .unwrap()
        .0;
    let (r, len) = (0.0005352022193648295, 0.032112133161889767);
    let z = [0.6825887919798312, 0.34569932193116754, -0.6438668494959542];
    let x = [0.7056926141121208, -0.5407641652604627, 0.4577904017754811];
    let common = bored(&cone, &rod(r, len), leaning(big, z, x), 1e-4);
    // The rod's lines cut by the cone one at a time (12,800 of them) and
    // summed, without the kernel.
    let summed = 1.44247196036e-8;
    assert!((common / summed - 1.0).abs() < 1e-5, "{common} of {summed}");
}
