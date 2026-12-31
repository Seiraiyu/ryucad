//! Cuts that are one long thin oval (#2355): a needle meeting a cone at a
//! shallow angle, a bore leaning over in a cone. The pieces either side of
//! such a cut are told by a point a step off the oval's middle, and a
//! hundredth of its length is wider than it is: the step landed past the
//! far side, both pieces got one class, and the cut was lost or turned
//! inside out as a success that passes `check`.

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::Lcg;

/// How deep a point is in a solid, by its formula: negative outside.
type Depth<'a> = &'a dyn Fn(Point3) -> f64;

/// Inside a cone standing on z = 0, or how far out of it at least.
fn in_cone(r: f64, h: f64, p: Point3) -> f64 {
    let slant = (r * r + h * h).sqrt();
    let rho = (p.x * p.x + p.y * p.y).sqrt();
    (((h - p.z) * r - rho * h) / slant).min(p.z)
}

fn placed(o: [f64; 3], z: [f64; 3], x: [f64; 3]) -> Rigid {
    let v = |[a, b, c]: [f64; 3]| Vector3::new(a, b, c);
    Rigid::from_frame(&Frame::new(Point3::ORIGIN + v(o), v(z), v(x)).unwrap())
}

/// Every boolean of the two is sound and holds just those of the points
/// that the formulas say it does, points within `near` of either skipped.
fn right(a: &Body, b: &Body, place: Rigid, [da, db]: [Depth; 2], near: f64, points: &[Point3]) {
    let points: Vec<Point3> = points
        .iter()
        .copied()
        .filter(|&p| da(p).abs() > near && db(p).abs() > near)
        .collect();
    let shared = points.iter().filter(|&&p| da(p) > 0.0 && db(p) > 0.0);
    assert!(shared.count() > 20, "points of both");
    for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
        let tool = Tool {
            key: ToolKey(1),
            body: b,
            place,
        };
        let (body, _) = boolean(OpKey(100), op, a, &[tool]).unwrap();
        assert_eq!(check(&body), [], "{op:?}");
        assert_eq!(check_intersections(&body), [], "{op:?}");
        for &p in &points {
            let (ia, ib) = (da(p) > 0.0, db(p) > 0.0);
            let want = match op {
                BooleanOp::Subtract => ia && !ib,
                BooleanOp::Intersect => ia && ib,
                BooleanOp::Unite => ia || ib,
            };
            let found = point_in_body(&body, p).unwrap();
            assert_eq!(found == Inclusion::Inside, want, "{op:?} at {p:?}");
        }
    }
}

/// Points about a round tool from `z0` to `z1` up its axis, up to 1.3 times
/// as far out as its side is.
fn about(place: &Rigid, [z0, z1]: [f64; 2], radius: impl Fn(f64) -> f64, n: usize) -> Vec<Point3> {
    let mut g = Lcg::new(5);
    (0..n)
        .map(|_| {
            let z = g.next_f64(z0, z1);
            let q = 1.3 * radius(z);
            place.apply_point(Point3::new(g.next_f64(-q, q), g.next_f64(-q, q), z))
        })
        .collect()
}

/// The two needles found in #2359's review, whose cuts are 0.4 and 0.8 mm
/// long and about 10 µm wide.
#[test]
fn a_needle_grazing_a_cone_is_cut_where_it_enters() {
    for (r, h, tr, th, o, z, x, reach) in [
        (
            0.005152604607472355,
            0.01080600395549997,
            1.755126926555935e-5,
            0.025466766024232847,
            [
                0.00688410758545705,
                0.0013110033063522216,
                -0.013484539985050333,
            ],
            [
                -0.4534771232966765,
                -0.08624482276712313,
                0.8870852998401215,
            ],
            [
                -0.8714646133387942,
                -0.16574002802794666,
                -0.46160553593686626,
            ],
            [0.56, 0.61],
        ),
        (
            0.006955081113136832,
            0.0055707348927357654,
            1.576656484150405e-5,
            0.04453966140777865,
            [-0.015010238878127267, 0.0, -0.012585673315882983],
            [0.7659484223474987, 0.0, 0.6429020254310743],
            [0.6429020254310743, 0.0, -0.7659484223474987],
            [0.23, 0.45],
        ),
    ] {
        let down = Rigid::translation(Vector3::new(0.0, 0.0, -h));
        let cone = primitive::cone(OpKey(1), r, h, &down).unwrap().0;
        let needle = primitive::cone(OpKey(2), tr, th, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let place = placed(o, z, x);
        let back = place.inverse();
        // The stretch of the needle that enters the cone, and a little more.
        let points = about(&place, reach.map(|k| k * th), |z| tr * (1.0 - z / th), 800);
        right(
            &cone,
            &needle,
            place,
            [&|p| in_cone(r, h, p + Vector3::new(0.0, 0.0, h)), &|p| {
                in_cone(tr, th, back.apply_point(p))
            }],
            1e-7,
            &points,
        );
    }
}

/// A bore through a cone's side beside its axis (seed 941 of #2583's
/// survey): its cut is an oval 0.23 m long. Turned about its own axis the
/// bore is the same solid, but the cut is traced from elsewhere: at 15
/// degrees and at 330 v0.13.7 gave the whole cone back.
#[test]
fn a_bore_leaning_over_in_a_cone_is_not_lost() {
    let (big, r) = (0.051096800203035767, 0.0012068676585803445);
    let (base, tall, len) = (3.0 * big, 2.25 * big, 6.0 * big);
    let down = Vector3::new(0.0, 0.0, -1.5 * big);
    let cone = primitive::cone(OpKey(1), base, tall, &Rigid::translation(down))
        .unwrap()
        .0;
    let middle = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
    let rod = primitive::cylinder(OpKey(5), r, len, &middle).unwrap().0;
    for x in [
        [
            -0.6324928668877091,
            0.31245343421761507,
            -0.7087493384700865,
        ],
        // Turned 15 degrees.
        [-0.6109411950704521, 0.5386333785912858, -0.5801938810718573],
        // Turned 330 degrees.
        [
            -0.5477548904372053,
            -0.1869211252834166,
            -0.8154906945667171,
        ],
    ] {
        let place = placed(
            [big, 0.0, 0.0],
            [0.7745661839611685, 0.25514226217125574, -0.5787483500779657],
            x,
        );
        let back = place.inverse();
        let in_rod = |p: Point3| {
            let q = back.apply_point(p);
            (r - (q.x * q.x + q.y * q.y).sqrt()).min(len / 2.0 - q.z.abs())
        };
        let points = about(&place.then_after(&middle), [0.0, len], |_| r, 400);
        right(
            &cone,
            &rod,
            place,
            [&|p| in_cone(base, tall, p - down), &in_rod],
            1e-6,
            &points,
        );
    }
}
