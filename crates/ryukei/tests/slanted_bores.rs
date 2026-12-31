//! Slanted bores (#2583). A bore leaning over cuts a long thin oval, and
//! the points it is traced at can be so far apart that one step goes round
//! the oval's tip. The tangent at such a point was turned to agree with
//! that step, so it ran backwards: the edge kinked there, within
//! resolution of both surfaces, and the cut came back as a success whose
//! edge ran back along itself. Some of those bodies couldn't be meshed.

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Curve, Frame, Point3, Rigid, Surface, Vector3};
use ryukei::measure::{MassOptions, mass};
use ryukei::mesh::{MeshParams, tessellate};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;

type Shape = fn(OpKey, f64, f64, &Rigid) -> Body;

fn cylinder(key: OpKey, r: f64, h: f64, at: &Rigid) -> Body {
    primitive::cylinder(key, r, h, at).unwrap().0
}

fn cone(key: OpKey, r: f64, h: f64, at: &Rigid) -> Body {
    primitive::cone(key, r, h, at).unwrap().0
}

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

/// A sound body that meshes, and whose spline edges never run back along
/// themselves. An edge runs one way or the other along the cross product
/// of its two faces' normals, and stays with it. The angle between two of
/// its tangents wouldn't tell: beside a needle cone's tip a plain hyperbola
/// turns nearly half way round between two samples (#2704).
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
        let faces: Vec<_> = b
            .edge_fins(e)
            .map(|f| b.loop_(b.fin(f).unwrap().loop_).unwrap().face)
            .map(|f| b.surface(b.face(f).unwrap().surface).unwrap())
            .collect();
        let [one, other] = faces[..] else {
            panic!("{e:?} has {} faces", faces.len());
        };
        let normal = |s: &Surface, p: Point3| {
            let (u, v) = s.project(p).param;
            s.normal(u, v).map(Vector3::from)
        };
        // The edge's own stretch of the curve, span by span: it doesn't
        // answer for the rest. On a closed curve it can run on past the
        // seam, where the knots come round again.
        let [t0, t1] = edge.interval;
        let turns = c.period().map_or(vec![0.0], |p| vec![-p, 0.0, p]);
        let mut knots = vec![t0, t1];
        for k in c.knots().flat() {
            knots.extend(turns.iter().map(|t| k + t).filter(|&k| k > t0 && k < t1));
        }
        knots.sort_by(f64::total_cmp);
        let (mut way, mut judged) = (None, 0);
        for w in knots.windows(2).filter(|w| w[1] > w[0]) {
            for k in 0..=64 {
                let t = w[0] + (w[1] - w[0]) * f64::from(k) / 64.0;
                let at = c.eval(t);
                let (Some(m), Some(n)) = (normal(one, at.point), normal(other, at.point)) else {
                    continue;
                };
                // Where the faces touch, or at a pole, neither way.
                let along = m.cross(n).dot(at.d1) / at.d1.length();
                if along.abs() < 1e-6 {
                    continue;
                }
                judged += 1;
                assert!(
                    *way.get_or_insert(along > 0.0) == (along > 0.0),
                    "{e:?} runs back at {t}"
                );
            }
        }
        assert!(judged > 0, "{e:?} was judged nowhere");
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

/// A part and a tool, each its radius and height about its own middle,
/// and the tool's origin, axis and x axis.
type Leaning = (
    &'static str,
    (Shape, [f64; 2]),
    (Shape, [f64; 2]),
    [f64; 3],
    [f64; 3],
    [f64; 3],
);

#[rustfmt::skip]
const LEANING: [Leaning; 5] = [
    ("seed 41, pose 208", (cylinder, [0.02969419027453139, 0.11351010216064271]), (cone, [0.00011714328515836422, 0.09410492345233998]),
        [-0.015007381307434684, 0.025622713407313726, 0.010790628438051187], [0.013034183232064471, 0.03647727573782195, -0.9992494775691504], [0.7327016211766139, 0.679681626439052, 0.03436889591370204]),
    ("seed 41, pose 308", (cylinder, [0.03816898614314346, 0.14346815941148416]), (cone, [0.0026989470627900515, 0.17810807494225664]),
        [0.019684710611935028, -0.032701432251812, 0.03674081682201093], [-0.13643844028294558, -0.09884253580414892, -0.9857051816486321], [-0.7049277143770631, 0.708783933831882, 0.026500049904329505]),
    ("seed 42, pose 21", (cylinder, [0.09233784538999613, 0.27524865379219826]), (cone, [0.00596046283476883, 0.3591635077687737]),
        [0.004680916003730134, 0.09221912337814134, 0.06604742983296405], [-0.10556543174221282, 0.029547844470237394, -0.9939732715260722], [0.7739518876568044, -0.6251730714335538, -0.10078247043412858]),
    ("seed 42, pose 472", (cone, [0.015442712926987704, 0.03696963094793559]), (cylinder, [7.870911625070414e-5, 0.11686018092204789]),
        [-0.004674654523273883, -0.013377969289882854, -0.015440793757413213], [0.4023071255072772, 0.2337030365233807, 0.8851733544825123], [-0.8630615047701002, 0.4193575180872092, 0.28153882682093134]),
    ("seed 42, pose 498", (cone, [0.023013526304118678, 0.053807865801443665]), (cylinder, [0.0001962179864617429, 0.1757149996125886]),
        [0.0012484877293793496, 0.0035684231534109066, 0.018064698457594442], [0.11596447358417736, 0.40237960648968873, -0.9080985040993891], [-0.6431075908363714, -0.6663322600138489, -0.37737772307526957]),
];

/// Thin tools leaning through a cylinder and a cone. With #2355's fix and
/// not #2583's, every boolean of them had the right shape and an edge that
/// turned back two or three times; seven had been refused before (#2696's
/// review).
#[test]
fn thin_tools_leaning_through_leave_no_edge_turned_back() {
    for (name, (part, [pr, ph]), (tool, [tr, th]), o, z, x) in LEANING {
        let v = |[a, b, c]: [f64; 3]| Vector3::new(a, b, c);
        let middle = |h: f64| Rigid::translation(Vector3::new(0.0, 0.0, -h / 2.0));
        let part = part(OpKey(1), pr, ph, &middle(ph));
        let tool = tool(OpKey(5), tr, th, &middle(th));
        let place = Rigid::from_frame(&Frame::new(Point3::ORIGIN + v(o), v(z), v(x)).unwrap());
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
            println!("{name}, {op:?}");
            sound(&run(op, &part, &tool, place), 1e-4);
        }
    }
}

/// A box's edge 2.9 nm inside a ring's wall, cutting a sliver off it. The
/// curve where they meet can't be fitted the way the surfaces' normals
/// run, and all three booleans were refused. The stretch that is wrong
/// lies on no edge, so the curve its traced points give is good (#2727).
#[test]
fn a_curve_wrong_only_off_its_edges_is_kept() {
    let ring = primitive::torus(
        OpKey(1),
        0.03010844895023057,
        0.009032534685069172,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let size = [
        0.005919493082803548,
        0.0027104922536110992,
        0.002448637533902309,
    ];
    let [x, y, z] = size;
    let block = primitive::block(OpKey(2), x, y, z, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let place = Rigid::from_frame(
        &Frame::new(
            Point3::new(
                0.020840102181099822,
                0.01672725776063021,
                -0.00834921147368201,
            ),
            Vector3::new(
                -0.5986600514572835,
                0.7999831044978665,
                -0.04041256372860372,
            ),
            Vector3::new(0.7148134722800408, 0.5563291568070625, 0.4237210982867081),
        )
        .unwrap(),
    );
    let common = bored(&ring, &block, place, 1e-5);
    let both = run(BooleanOp::Unite, &ring, &block, place);
    sound(&both, 1e-5);
    let sum = volume(&ring) + x * y * z;
    let off = volume(&both) + common - sum;
    assert!(off.abs() <= 1e-6 * sum, "off by {off}");
}
