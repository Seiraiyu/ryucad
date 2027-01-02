//! Small flat-sided tools in curved sides (#2344). A plane and a cone meet
//! in a hyperbola whose stretch inside a small box was looked for at fixed
//! samples, and fell between two of them: subtracting the box returned the
//! whole cone, intersecting returned nothing or the whole box, and uniting
//! dropped the post, all as successes.
//!
//! `vol(A - B) + vol(A and B) = vol(A)` holds of a cut that was missed
//! altogether, so every volume here is also held to one found without the
//! kernel: lines through the tool, cut where the solid's formula changes
//! sign.

use proptest::prelude::*;
use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::{Fault, check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, Surface, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::math;
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::right::misplaced;

/// A solid by formula: positive inside.
type Inside<'a> = &'a (dyn Fn(Point3) -> f64 + Sync);

/// A body's volume by quadrature over its faces, to about 1e-9 of it.
fn volume(b: &Body) -> f64 {
    if b.faces().next().is_none() {
        return 0.0;
    }
    // The chord is the bound's, not the value's: coarse, to be quick.
    let opts = MassOptions {
        chord: Some(1e-2),
        ..MassOptions::default()
    };
    mass(b, 1.0, &opts).unwrap().volume.value()
}

fn run(op: BooleanOp, a: &Body, b: &Body) -> Result<Body, ryukei::Error> {
    let tool = Tool {
        key: ToolKey(1),
        body: b,
        place: Rigid::IDENTITY,
    };
    let (body, _) = boolean(OpKey(100), op, a, &[tool])?;
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
    Ok(body)
}

/// What of the `w x d x h` box placed by `place` lies in the solid: over
/// lines along the box's height, each cut where `inside` changes sign.
fn shared(inside: Inside, [w, d, h]: [f64; 3], place: &Rigid) -> f64 {
    const N: usize = 160;
    const STEPS: usize = 64;
    let mut sum = 0.0;
    for i in 0..N {
        for j in 0..N {
            let at = |z: f64| {
                let mid = |k: usize| (k as f64 + 0.5) / N as f64;
                inside(place.apply_point(Point3::new(mid(i) * w, mid(j) * d, z)))
            };
            for k in 0..STEPS {
                let (mut lo, mut hi) = (
                    h * k as f64 / STEPS as f64,
                    h * (k + 1) as f64 / STEPS as f64,
                );
                let (a, b) = (at(lo) > 0.0, at(hi) > 0.0);
                if a == b {
                    sum += if a { hi - lo } else { 0.0 };
                    continue;
                }
                let (from, to) = (lo, hi);
                for _ in 0..40 {
                    let m = (lo + hi) / 2.0;
                    if (at(m) > 0.0) == a { lo = m } else { hi = m }
                }
                sum += if a { lo - from } else { to - lo };
            }
        }
    }
    sum * w * d / (N * N) as f64
}

/// Points 80 and 200 nanometres in and out of each side of the box that
/// `got` has on the wrong side, and how far each is from the boundary. A
/// cut that is missing where the solid barely goes through a side moves the
/// volume by less than any slack can show (0.02% of the shared one, with
/// points 200 nm deep wrong), so the places beside the sides are asked.
/// Points within 60 nm of a boundary are left out.
fn wrong_beside(
    op: BooleanOp,
    got: &Body,
    inside: Inside,
    size: [f64; 3],
    place: &Rigid,
) -> Vec<(Point3, f64)> {
    const N: usize = if cfg!(debug_assertions) { 3 } else { 9 };
    let mut wrong = Vec::new();
    for n in 0..N * N * 24 {
        let (i, j, side) = (n % N, n / N % N, n / (N * N) % 6);
        let out = [-2e-7, -8e-8, 8e-8, 2e-7][n / (N * N * 6)];
        let k = side / 2;
        let mut l = [0.0; 3];
        l[k] = if side % 2 == 0 { -out } else { size[k] + out };
        l[(k + 1) % 3] = (i as f64 + 0.47) / N as f64 * size[(k + 1) % 3];
        l[(k + 2) % 3] = (j as f64 + 0.53) / N as f64 * size[(k + 2) % 3];
        let p = place.apply_point(Point3::new(l[0], l[1], l[2]));
        let of_box = (0..3)
            .map(|k| l[k].min(size[k] - l[k]))
            .fold(f64::INFINITY, f64::min);
        let deep = match op {
            BooleanOp::Intersect => inside(p).min(of_box),
            BooleanOp::Subtract => inside(p).min(-of_box),
            BooleanOp::Unite => inside(p).max(of_box),
        };
        if deep.abs() < 6e-8 {
            continue;
        }
        let want = if deep > 0.0 {
            Inclusion::Inside
        } else {
            Inclusion::Outside
        };
        if got.faces().next().is_none() {
            if deep > 0.0 {
                wrong.push((p, deep));
            }
        } else if point_in_body(got, p).unwrap() != want {
            wrong.push((p, deep));
        }
    }
    wrong
}

/// The cases at `quick` in a debug build, one or two of each kind of fault,
/// and all of them in release, which `full.yml` runs.
fn cases<T>(all: impl IntoIterator<Item = T>, quick: &[usize]) -> impl Iterator<Item = T> {
    all.into_iter()
        .enumerate()
        .filter(move |(i, _)| !cfg!(debug_assertions) || quick.contains(i))
        .map(|(_, case)| case)
}

/// Cuts, keeps and joins the box, and holds each to `shared`'s volume and
/// to points beside the box's sides. The refusals, if any.
fn held(what: &str, solid: &Body, inside: Inside, size: [f64; 3], place: &Rigid) -> Vec<String> {
    let [w, d, h] = size;
    let tool = primitive::block(OpKey(2), w, d, h, place).unwrap().0;
    let both = shared(inside, size, place);
    let (whole, box_) = (volume(solid), w * d * h);
    // The estimate's own error, the tolerances of the cut's edges, and
    // the quadrature's of the whole solid.
    let slack = 2e-4 * both + 2e-8 * w * d + 1e-9 * whole;
    let mut refused = Vec::new();
    for (op, want) in [
        (BooleanOp::Intersect, both),
        (BooleanOp::Subtract, whole - both),
        (BooleanOp::Unite, whole + box_ - both),
    ] {
        match run(op, solid, &tool) {
            Ok(b) => {
                let got = volume(&b);
                assert!(
                    (got - want).abs() <= slack,
                    "{what}, {op:?}: {got:e} against {want:e}, off {:e} of a shared {both:e}",
                    got - want
                );
                let wrong = wrong_beside(op, &b, inside, size, place);
                assert!(
                    wrong.is_empty(),
                    "{what}, {op:?}: {} points on the wrong side, {:?}",
                    wrong.len(),
                    wrong[0]
                );
            }
            Err(e) => refused.push(format!("{what}, {op:?}: {e:?}")),
        }
    }
    refused
}

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn cone(r: f64, h: f64) -> (Body, impl Fn(Point3) -> f64 + Sync) {
    let body = primitive::cone(OpKey(1), r, h, &Rigid::IDENTITY).unwrap().0;
    (body, move |p: Point3| {
        let rho = math::hypot(p.x, p.y);
        (h * (1.0 - rho / r) - p.z).min(p.z)
    })
}

fn all_held(r: f64, h: f64, size: [f64; 3], o: [f64; 3]) {
    let (body, inside) = cone(r, h);
    let refused = held("cone", &body, &inside, size, &at(o[0], o[1], o[2]));
    assert_eq!(refused, Vec::<String>::new());
}

#[test]
fn a_small_box_is_cut_into_a_cones_side() {
    all_held(0.010, 0.003, [1e-4, 1e-4, 2e-3], [3e-3, -5e-5, 1.5e-3]);
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "seconds in a debug build, where the small box stands for it"
)]
fn a_two_millimetre_box_is_cut_into_a_large_cones_side() {
    all_held(0.1, 0.1, [2e-3, 2e-3, 0.03], [0.08, -1e-3, 0.01]);
}

/// The reviewer's post: uniting returned the bare cone, intersecting the
/// whole block.
#[test]
fn a_post_joined_to_a_cone_is_not_dropped() {
    all_held(0.1, 0.1, [2e-3, 2e-3, 0.2], [0.04, -3e-3, 5e-3]);
}

/// One side 0 to 0.2 mm past the plane through the axis: refused, or the
/// whole block for an intersection, on both sides of 0.1 mm.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "tens of seconds in a debug build, where the post joined to a cone stands for it"
)]
fn a_large_block_nearly_on_the_axis_plane_is_cut() {
    let all = [9e-5, 1.1e-4, 0.0, 1e-5, 5e-5, 1e-4, 2e-4];
    for past in all {
        all_held(0.1, 0.1, [0.02, 0.05, 0.2], [0.04, -past, 5e-3]);
    }
}

/// Cone, box and its corner in metres.
type Pose = ([f64; 2], [f64; 3], [f64; 3]);

fn cut(op: BooleanOp, ([r, h], [w, d, l], o): Pose) -> Result<Body, ryukei::Error> {
    let solid = cone(r, h).0;
    let tool = primitive::block(OpKey(2), w, d, l, &at(o[0], o[1], o[2]));
    run(op, &solid, &tool.unwrap().0)
}

fn uncertain(got: Result<Body, ryukei::Error>, what: &str) {
    use ryukei::{BooleanError, Error};
    assert!(
        matches!(
            got,
            Err(Error::InvalidBoolean(BooleanError::Uncertain { .. }))
        ),
        "{what}: {got:?}"
    );
}

/// A lid tens of nanometres under the height its side's plane touches the
/// cone at (#2352): the curve of the box's side passes the touch further
/// off than it was cut at, and the body had two flat faces crossing, or a
/// flat face whose outline crosses itself (#2353). The touch is on the
/// curve, and the cut is right. The last two cones less the box are refused.
#[test]
fn a_lid_just_under_a_touch_is_cut_and_joined() {
    let all = [
        ([50.0, 100.0], [2.8, 0.8, 4.0], [40.0, -0.16, 16.0], 20.0),
        ([10.0, 100.0], [3.0, 1.0, 28.0], [3.0, -0.35, 42.0], 20.0),
        ([10.0, 100.0], [3.0, 1.0, 28.0], [3.0, -0.35, 42.0], 50.0),
        ([10.0, 100.0], [2.8, 0.8, 8.0], [8.0, -0.16, 12.0], 50.0),
        ([10.0, 50.0], [1.6, 0.8, 4.0], [6.4, -0.16, 6.0], 30.0),
        ([10.0, 100.0], [1.6, 0.8, 8.0], [6.4, -0.16, 12.0], 50.0),
    ];
    for (i, ([r, h], size, [x, y, z], under)) in cases(all.into_iter().enumerate(), &[2]) {
        let (body, inside) = cone(r * 1e-3, h * 1e-3);
        let place = at(x * 1e-3, y * 1e-3, z * 1e-3 - under * 1e-9);
        let what = format!("r {r} h {h}, {under} nm under");
        let refused = held(&what, &body, &inside, size.map(|v| v * 1e-3), &place);
        if i < 4 {
            assert_eq!(refused, Vec::<String>::new());
        } else {
            assert!(
                refused.len() == 1 && refused[0].contains("Subtract"),
                "{refused:?}"
            );
        }
    }
}

/// Two bodies booleans made of a cone and a post before they looked at
/// their own cuts (#2353): the post's lid crosses its own outline, `check`
/// passes them, and no two faces cross. The checker says which face.
#[test]
fn a_crossed_lid_is_reported() {
    for bytes in [
        &include_bytes!("data/crossed-lid.body")[..],
        include_bytes!("data/crossed-lid-low.body"),
    ] {
        let body = ryukei::codec::decode_body(bytes).unwrap();
        assert_eq!(check(&body), []);
        let faults = check_intersections(&body);
        let [Fault::OutlineCrossesItself { face, edges }] = faults[..] else {
            panic!("{faults:?}");
        };
        let flat = body.surface(body.face(face).unwrap().surface);
        assert!(matches!(flat, Some(Surface::Plane(_))));
        assert!(edges[0] != edges[1]);
    }
}

/// The place of a box whose edge starts `off` metres outside a surface at
/// `p`, whose normal is `n`, and runs along the tangent `t`: its two sides
/// there are `phi` and a right angle less `phi` from the tangent plane.
fn grazing([w, l, h]: [f64; 3], p: Point3, n: Vector3, t: Vector3, phi: f64, off: f64) -> Rigid {
    let u = n.cross(t);
    let x = n * math::cos(phi) + u * math::sin(phi);
    let z = n * math::sin(phi) - u * math::cos(phi);
    let corner = p + n * off - x * w - z * h;
    // The box's own y runs along the edge, one way or the other.
    let back = z.cross(x).dot(t) < 0.0;
    let corner = if back { corner + t * l } else { corner };
    Rigid::from_frame(&Frame::new(corner, z, x).unwrap())
}

/// A box's edge about 10 nm outside a sphere, cylinder or torus (#2504).
/// The corner where it touches cuts the surface too far from the curves
/// that pass it, or a piece of curve tens of nanometres long was left out:
/// a cut ended inside a face, and an intersection gave the whole box, a
/// unite the bare solid or nothing, a subtraction the solid or nothing.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build, where the box near a sphere stands for it"
)]
fn an_edge_just_outside_a_round_surface_is_no_lost_cut() {
    let r = 0.05;
    let ball = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0;
    let in_ball = move |p: Point3| r - (p - Point3::ORIGIN).length();
    // The first report's box, its corner on the sphere.
    let size = [
        0.0008828718524182529,
        0.011058141616068901,
        0.006331813019263405,
    ];
    let mut refused = Vec::new();
    for nm in [8.0, 10.0, 11.0, 15.0] {
        let place = at(0.011617128147581748, 0.0, -0.04841229182759271 - nm * 1e-9);
        refused.extend(held(
            &format!("sphere {nm} nm"),
            &ball,
            &in_ball,
            size,
            &place,
        ));
    }
    let h = 0.2;
    let rod = primitive::cylinder(OpKey(1), r, h, &at(0.0, 0.0, -h / 2.0))
        .unwrap()
        .0;
    let in_rod = move |p: Point3| (r - math::hypot(p.x, p.y)).min(h / 2.0 - p.z.abs());
    let ring = primitive::torus(OpKey(1), r, 0.015, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let in_ring = move |p: Point3| 0.015 - math::hypot(math::hypot(p.x, p.y) - r, p.z);
    let (c, s) = (math::cos(0.3), math::sin(0.3));
    let (out, round) = (Vector3::new(c, s, 0.0), Vector3::new(-s, c, 0.0));
    let up = Vector3::new(0.0, 0.0, 1.0);
    let slim = [0.0009, 0.011, 0.0065];
    for nm in [7.0, 13.0, 20.0] {
        let place = grazing(slim, Point3::ORIGIN + out * r, out, round, 0.3, nm * 1e-9);
        refused.extend(held(
            &format!("cylinder {nm} nm"),
            &rod,
            &in_rod,
            slim,
            &place,
        ));
        // The torus's outer side, and up its tube.
        let n = out * math::cos(0.4) + up * math::sin(0.4);
        let p = Point3::ORIGIN + out * r + n * 0.015;
        let place = grazing(slim, p, n, n.cross(round), 0.3, nm * 1e-9);
        refused.extend(held(
            &format!("torus {nm} nm"),
            &ring,
            &in_ring,
            slim,
            &place,
        ));
    }
    // Round the torus's hole, where the box takes a sliver 50 micrometres
    // long and nothing else cuts the torus.
    let n = out * math::cos(2.6) + up * math::sin(2.6);
    let p = Point3::ORIGIN + out * r + n * 0.015;
    let place = grazing(slim, p, n, round, 0.9, 30e-9);
    refused.extend(held("torus's hole", &ring, &in_ring, slim, &place));
    // Refused, all three operations: the cylinder's most outside, and the
    // sliver. The torus's was too, before #2592.
    let want = ["cylinder 20 nm", "torus's hole"];
    assert_eq!(refused.len(), 6, "{refused:#?}");
    for w in want {
        assert_eq!(refused.iter().filter(|r| r.starts_with(w)).count(), 3);
    }
}

/// Boxes that took the whole sphere with them (#2504): the subtraction was
/// the box's six faces alone and the union nothing, both as successes. The
/// first has a corner 35 nm outside a sphere of 36 mm, the second an edge
/// along it 0.7 micrometres outside, the third a corner 19 nm outside; the
/// fourth is a post square to the sphere, its lid's corners half a
/// micrometre out. It is refused because the lid loses its own cut: the
/// sphere goes 226 nm through it, but the cut's circle runs 2.3 micrometres
/// past two edges that dip only 10 nm in, and nothing divides it (#2446).
/// Built without that cut, points 200 nm deep were on the wrong side and the
/// volume was 0.02% of the shared one off. The fifth stands 0.6 mm out of
/// its sphere: a union dropped it and an intersection gave it back whole.
/// The last is a post again, its lid's corners 37 nm out, whose cuts lie on
/// the box's own edges and so on no face of it (#2580).
#[test]
fn a_box_near_a_spheres_surface_does_not_lose_the_sphere() {
    // Radius, size, corner, and the box's x and z.
    let all = [
        (
            0.03584746616503467,
            [
                0.002895433158304283,
                0.0032331036508861373,
                0.0016910196653428706,
            ],
            [
                -0.021823376556176874,
                0.011841557357686208,
                0.02215688856096608,
            ],
            [-0.5739145031527818, 0.8168800619000149, 0.05769841887888535],
            [-0.5945731504613199, -0.4641041959572131, 0.6565744923810317],
            0,
        ),
        (
            0.033673980995950474,
            [
                6.752791803012263e-5,
                6.964488755109986e-5,
                4.7254578576428594e-5,
            ],
            [
                0.020169899441691688,
                2.3668693929355036e-5,
                0.026915965520360505,
            ],
            [0.7427813527082074, -0.3713906763541037, -0.5570860145311556],
            [0.3496659273183276, -0.49438582299967715, 0.7958117850908882],
            0,
        ),
        (
            0.04520625046144918,
            [
                0.000992972471508986,
                0.0008901371077347838,
                0.0013945449924838182,
            ],
            [
                0.023303606747932755,
                0.019046849815710396,
                -0.03169888488017535,
            ],
            [0.518845338308474, 0.851744989972979, -0.07300675976575999],
            [
                0.45397297922602153,
                -0.3468875182572918,
                -0.8207177248055186,
            ],
            3,
        ),
        (
            0.025637532222718223,
            [
                0.0002943000771578012,
                0.0002105473700274415,
                0.00031250367143437256,
            ],
            [
                0.002043208806741406,
                0.008232923991600265,
                -0.023881953998748408,
            ],
            [0.08401344973627856, 0.3309990732569887, -0.9398836916163746],
            [0.8733259638485523, 0.4297383563414172, 0.22940511318838125],
            3,
        ),
        (
            0.03571067119428464,
            [
                0.003101309577540291,
                0.0030858244308761967,
                0.0031287520872868937,
            ],
            [
                0.005199601727731629,
                -0.027096806210074428,
                0.016440572216677607,
            ],
            [
                -0.6146731254652787,
                -0.7833305712626994,
                -0.09257518542243716,
            ],
            [0.7007442435306661, -0.5961755810620653, 0.3918318283446911],
            3,
        ),
        (
            0.04258448981281034,
            [
                0.00023598959516925295,
                0.00011835187491951144,
                0.0001637155063194805,
            ],
            [
                0.004260519247395004,
                -0.009049987213527042,
                0.041150265516940294,
            ],
            [0.09825433245594428, -0.2134392980098014, 0.9720029589557431],
            [
                -0.877631977641449,
                -0.47905173525775174,
                -0.016478676151201174,
            ],
            3,
        ),
    ];
    // In a debug build a refused one; the micrometre-thick box is cut there.
    for (r, size, [x, y, z], a, c, refusals) in cases(all, &[3, 5]) {
        let ball = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0;
        let inside = move |p: Point3| r - (p - Point3::ORIGIN).length();
        let v = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
        let place = Rigid::from_frame(&Frame::new(Point3::new(x, y, z), v(c), v(a)).unwrap());
        let refused = held(&format!("sphere {r}"), &ball, &inside, size, &place);
        assert_eq!(refused.len(), refusals, "{refused:#?}");
    }
}

/// A box's edge 0.9 micrometres out of a cylinder, where one wall is cut 0.9
/// micrometres from the edge and the other 5.8 (#2592). The nearer cut was
/// taken for a touch along the edge, so the other three closed nothing: a
/// union gave the bare cylinder, an intersection the whole box. The sliver
/// outside is too small for a volume to show, so a point in it is asked.
#[test]
fn a_sliver_of_a_boxs_edge_out_of_a_cylinder_is_cut() {
    use ryukei::intersect::{Inclusion, point_in_body};
    let r = 0.04166116664746867;
    let h = 4.0 * r;
    let rod = primitive::cylinder(OpKey(1), r, h, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let inside = move |p: Point3| (r - math::hypot(p.x, p.y)).min(p.z).min(h - p.z);
    let size = [
        0.009098418484836165,
        0.007174110268331899,
        0.0097397478436432,
    ];
    let place = Rigid::from_frame(
        &Frame::new(
            Point3::new(
                0.004104473286522574,
                -0.031242122094007715,
                0.07176061752665258,
            ),
            Vector3::new(0.04922789531850391, -0.9987875721706345, 0.0),
            Vector3::new(-0.9987875721706345, -0.04922789531850391, 0.0),
        )
        .unwrap(),
    );
    assert_eq!(
        held("sliver", &rod, &inside, size, &place),
        Vec::<String>::new()
    );
    let [w, d, l] = size;
    let tool = primitive::block(OpKey(2), w, d, l, &place).unwrap().0;
    let out = Point3::new(
        -0.004502017238443395,
        -0.0414176573782783,
        0.0681735623924866,
    );
    for (op, faces, want) in [
        (BooleanOp::Intersect, 7, Inclusion::Outside),
        (BooleanOp::Subtract, 9, Inclusion::Outside),
        (BooleanOp::Unite, 7, Inclusion::Inside),
    ] {
        let b = run(op, &rod, &tool).unwrap();
        assert_eq!(b.faces().count(), faces, "{op:?}");
        assert_eq!(point_in_body(&b, out).unwrap(), want, "{op:?}");
    }
}

/// A post of `size` placed at `[x, y, z]`, its top the way `(c, s)` points
/// from the axis.
fn post(size: [f64; 3], [x, y, z]: [f64; 3], (c, s): (f64, f64)) -> (Rigid, Body) {
    let place = Rigid::from_frame(
        &Frame::new(
            Point3::new(x, y, z),
            Vector3::new(-s, c, 0.0),
            Vector3::new(c, s, 0.0),
        )
        .unwrap(),
    );
    let [w, d, l] = size;
    let body = primitive::block(OpKey(2), w, d, l, &place).unwrap().0;
    (place, body)
}

/// Posts up through a cylinder's side, their lids' corners 595, 51 and 75 nm
/// out of it (L423, L3460 and L3660 of #2592's comparison). Along each of the lid's long
/// edges a sliver of the post stands out; its cut down the post's side, as
/// near that edge, was a touch, the post was found wholly inside, and uniting
/// gave the bare cylinder. On the second, the cuts across the end walls run
/// within tolerance of the lid's edge, and cut those walls all the same.
#[test]
fn a_lid_whose_corners_stand_out_of_a_cylinder_is_cut() {
    for (r, size, at, turn, faces) in cases(
        [
            (
                0.04186627332915175,
                [
                    0.011719314892680268,
                    0.0071027509179489665,
                    0.008388853726428794,
                ],
                [
                    0.025049862310355196,
                    -0.016920887595585635,
                    0.05648005899428757,
                ],
                (0.8983127440513383, -0.43935659079494277),
                [9, 8, 11],
            ),
            (
                0.019652966688509632,
                [
                    8.423692713299768e-05,
                    9.214109259856766e-05,
                    9.12769167037256e-05,
                ],
                [
                    -0.0036147316402663854,
                    0.01923202824506908,
                    0.02515226642892668,
                ],
                (-0.1870108753554338, 0.9823578434047312),
                [8, 6, 10],
            ),
            // One of its cuts is between one and four tolerances off an edge.
            (
                0.012342245144838762,
                [
                    6.396596569371017e-5,
                    8.580784067327454e-5,
                    6.630319904088365e-5,
                ],
                [
                    -0.003920589052697838,
                    0.011635590562108476,
                    0.0140649616963841,
                ],
                (-0.3218664957187718, 0.94678506480284),
                [8, 6, 8],
            ),
        ],
        &[2],
    ) {
        let h = 4.0 * r;
        let rod = primitive::cylinder(OpKey(1), r, h, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let inside = move |p: Point3| (r - math::hypot(p.x, p.y)).min(p.z).min(h - p.z);
        let (place, post) = post(size, at, turn);
        assert_eq!(
            held("lid", &rod, &inside, size, &place),
            Vec::<String>::new()
        );
        let ops = [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite];
        for (op, faces) in ops.into_iter().zip(faces) {
            let b = run(op, &rod, &post).unwrap();
            assert_eq!(b.faces().count(), faces, "{r} {op:?}");
        }
    }
}

/// Lids whose corners stand 38 and 28 nm out of a cylinder, their middles on
/// it (L1347 and L2381 of #2592's comparison): the section is within
/// tolerance of edges and can't be closed, so the cuts beside the lid's edges
/// are touches, and the post is wholly inside. Taken for cuts, they were
/// refused.
#[test]
fn a_lid_within_four_tolerances_of_a_cylinder_is_not_refused() {
    for (r, size, at, turn) in [
        (
            0.025690739797392337,
            [
                3.8414907598592e-5,
                7.812942793665794e-5,
                8.844844965572864e-5,
            ],
            [
                0.009437682563687906,
                -0.023853173422283103,
                0.06506455375744241,
            ],
            (0.3695094655244111, -0.9292269662939534),
        ),
        (
            0.029494309416613955,
            [
                6.193797059935757e-5,
                5.423690134973583e-5,
                8.017292540114244e-5,
            ],
            [
                0.016562944865721876,
                0.02432971411907913,
                0.03896509031248239,
            ],
            (0.5616189362825428, 0.8273960178831327),
        ),
    ] {
        let rod = primitive::cylinder(OpKey(1), r, 4.0 * r, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let (_, post) = post(size, at, turn);
        for (op, faces) in [(BooleanOp::Intersect, 6), (BooleanOp::Unite, 3)] {
            let b = run(op, &rod, &post).unwrap();
            assert_eq!(b.faces().count(), faces, "{r} {op:?}");
        }
    }
}

/// A pocket 1.5 micrometres square and 1 deep in a flat cone's side (#2364):
/// its sides' cuts run along its floor's edges, which they were taken to
/// touch, and subtracting gave the whole cone.
#[test]
fn a_pocket_about_a_micrometre_wide_is_cut_into_a_cone() {
    let size = [1.5e-6, 1.5e-6, 1.300962145e-3];
    let pose = ([0.01, 0.001], size, [3e-3, 0.0, 0.699037855e-3]);
    for (op, faces) in [
        (BooleanOp::Subtract, 7),
        (BooleanOp::Intersect, 6),
        (BooleanOp::Unite, 7),
    ] {
        assert_eq!(cut(op, pose).unwrap().faces().count(), faces, "{op:?}");
    }
    let common = volume(&cut(BooleanOp::Intersect, pose).unwrap());
    // The side over the pocket's middle, to a percent of its depth.
    let deep = 0.001 * (1.0 - math::hypot(3.00075e-3, 0.75e-6) / 0.01) - 0.699037855e-3;
    let want = size[0] * size[1] * deep;
    assert!((common - want).abs() <= 0.01 * want, "{common:e} {want:e}");
}

/// A post square to a sphere, its lid's corners 312 nm out and the middle of
/// its longer edges 10 nm in (L101 of #2592's comparison). Those dips are
/// taken for touches (#2446), so the lid isn't cut, and with the walls' cuts
/// alone 140 nm of the sphere over the lid would be lost: refused. So is the
/// same of a smaller sphere, 62 nm of it over the lid (L5829), where points near
/// the walls' cuts are too little in to tell.
#[test]
fn a_lid_whose_own_cut_is_missing_is_refused() {
    for (r, size, [x, y, z], t, n) in [
        (
            0.04083653501446184,
            [
                0.00022553846816318073,
                0.00020583564083937695,
                0.00032438876653970335,
            ],
            [
                0.03469385119738731,
                0.012893837173120901,
                0.016714193191068965,
            ],
            [
                0.44954845778691266,
                -0.8443651472621035,
                -0.2914681495300202,
            ],
            [0.8554436789180635, 0.313023083806713, 0.41259260924459684],
        ),
        (
            0.018657470003728208,
            [
                0.00011862676527021182,
                8.912237541487102e-5,
                0.0001246247625246028,
            ],
            [
                -0.01421826158082939,
                -0.004175900725860395,
                0.011139799910184506,
            ],
            [0.31017887273749123, 0.6934976402501776, 0.650269244140252],
            [
                -0.7645462555575648,
                -0.22456667609562012,
                0.6041844346722876,
            ],
        ),
    ] {
        let ball = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0;
        let place = Rigid::from_frame(
            &Frame::new(
                Point3::new(x, y, z),
                Vector3::new(t[0], t[1], t[2]),
                Vector3::new(n[0], n[1], n[2]),
            )
            .unwrap(),
        );
        let [w, d, h] = size;
        let post = primitive::block(OpKey(2), w, d, h, &place).unwrap().0;
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
            uncertain(run(op, &ball, &post), &format!("{r} {op:?}"));
        }
    }
}

/// Several overlapping tools at once. Where two of them touch along a line,
/// or one's lid runs along the torus's top, a piece of a tool's face has a
/// cut ending inside it and lies on both sides of another body. That piece
/// is inside a third tool, or outside the result either way, so the cut is
/// right and isn't refused (#2504). The volumes are what a count of points
/// gives, to a hundredth.
#[test]
fn a_cut_by_overlapping_tools_is_not_refused() {
    let block = |x, y, z| {
        primitive::block(OpKey(2), x, y, z, &Rigid::IDENTITY)
            .unwrap()
            .0
    };
    let rod = |r, h| {
        primitive::cylinder(OpKey(2), r, h, &Rigid::IDENTITY)
            .unwrap()
            .0
    };
    let turned = |quarters: f64, x, y, z| {
        let turn = quarters * core::f64::consts::FRAC_PI_2;
        Rigid::rotation(UnitVector3::Z, turn).then_after(&at(x, y, z))
    };
    let i = &Rigid::IDENTITY;
    let all = [
        (
            primitive::cylinder(OpKey(1), 0.0125, 0.025, i).unwrap().0,
            vec![
                (
                    block(0.025, 0.010000000000000002, 0.0075),
                    at(-0.0125, -0.005000000000000001, -0.00375),
                ),
                (
                    rod(0.018750000000000003, 0.015625),
                    at(0.009375000000000001, 0.0, -0.00625),
                ),
                (
                    block(0.0012500000000000002, 0.018750000000000003, 0.0125),
                    at(-0.009375000000000001, -0.009375000000000001, -0.0125),
                ),
            ],
            4.225e-6,
            8.047e-6,
        ),
        (
            primitive::frustum(OpKey(1), 0.02, 0.01, 0.02, i).unwrap().0,
            vec![
                (block(0.005, 0.02, 0.025), turned(1.0, -0.0025, 0.012, 0.0)),
                (block(0.002, 0.01, 0.012), turned(2.0, -0.001, -0.01, 0.012)),
                (rod(0.012, 0.03), turned(0.5, 0.015, 0.0, -0.01)),
            ],
            4.203e-6,
            1.0458e-5,
        ),
        (
            primitive::torus(OpKey(1), 0.002, 0.0005, i).unwrap().0,
            vec![
                (
                    block(0.0002, 0.0025, 0.0025),
                    at(-0.0002, -0.00125, -0.0005),
                ),
                (rod(0.0015, 0.0015), at(0.0015, 0.0, -0.001)),
                (block(0.004, 0.0016, 0.004), at(-0.002, 0.0, -0.002)),
            ],
            3.936e-9,
            5.934e-9,
        ),
    ];
    for (solid, tools, common, rest) in &all {
        let tools: Vec<Tool> = tools
            .iter()
            .enumerate()
            .map(|(k, (body, place))| Tool {
                key: ToolKey(k as u128 + 1),
                body,
                place: *place,
            })
            .collect();
        for (op, want) in [(BooleanOp::Intersect, common), (BooleanOp::Subtract, rest)] {
            let got = volume(&boolean(OpKey(9), op, solid, &tools).unwrap().0);
            assert!(
                (got - want).abs() < 1e-3 * want,
                "{op:?}: {got:e} against {want:e}"
            );
        }
    }
}

/// Cuts, keeps and joins a box so small that the solid's own volume hides
/// it: the shared part against `shared` alone, and points of the box, clear
/// of its faces and the solid's, against where they lie in each result.
fn held_small(what: &str, solid: &Body, inside: Inside, size: [f64; 3], place: &Rigid) {
    let tool = primitive::block(OpKey(2), size[0], size[1], size[2], place)
        .unwrap()
        .0;
    let made = [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite].map(|op| {
        let b = run(op, solid, &tool).unwrap_or_else(|e| panic!("{what}, {op:?}: {e:?}"));
        let wrong = wrong_beside(op, &b, inside, size, place);
        assert!(wrong.is_empty(), "{what}, {op:?}: {wrong:?}");
        b
    });
    let (got, want) = (volume(&made[0]), shared(inside, size, place));
    assert!(
        (got - want).abs() < 2e-4 * want,
        "{what}: {got:e} against {want:e}"
    );
    let (mut held, mut outside) = (0, 0);
    // Three by three, and twenty along the box.
    for n in 0..180 {
        let mid = |i: usize, of: f64| (i as f64 + 0.5) / of;
        let t = [mid(n % 3, 3.0), mid(n / 3 % 3, 3.0), mid(n / 9, 20.0)];
        let q = place.apply_point(Point3::new(size[0] * t[0], size[1] * t[1], size[2] * t[2]));
        let deep = inside(q);
        if deep.abs() < 6e-8 {
            continue;
        }
        let is_in = deep > 0.0;
        for (body, want) in made.iter().zip([is_in, false, true]) {
            let want = if want {
                Inclusion::Inside
            } else {
                Inclusion::Outside
            };
            assert_eq!(point_in_body(body, q).unwrap(), want, "{what}: {q:?}");
        }
        held += usize::from(is_in);
        outside += usize::from(!is_in);
    }
    assert!(held > 5 && outside > 5, "{what}: {held} in, {outside} out");
}

/// Boxes about a micrometre thick, half in a sphere, a cylinder or a torus
/// (#2522): the cut across the thin side runs within a touch's reach of
/// that side's own edge, and was taken for a touch along it. The box came
/// back whole from an intersection, and a union dropped it.
#[test]
fn a_box_a_micron_thick_is_cut_by_a_round_surface() {
    let ball = |r: f64| primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0;
    let framed = |at: [f64; 3], z: [f64; 3], x: [f64; 3]| {
        let v = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
        let at = Point3::new(at[0], at[1], at[2]);
        Rigid::from_frame(&Frame::new(at, v(z), v(x)).unwrap())
    };
    let r = 0.0024631818623543893;
    let place = framed(
        [
            0.0014748039606846885,
            -1.3832730607973012e-7,
            0.001965340331834671,
        ],
        [
            -0.033286015467937996,
            -0.8515051120793252,
            0.5232887207622996,
        ],
        [0.7051373027036365, 0.3510427729705731, 0.6160765828052311],
    );
    let size = [
        6.491028495393833e-6,
        1.107317485059628e-6,
        1.596848469372302e-5,
    ];
    let inside = move |p: Point3| r - (p - Point3::ORIGIN).length();
    held_small("the first", &ball(r), &inside, size, &place);
    if cfg!(debug_assertions) {
        return; // Minutes: the rest are release's.
    }
    let r = 0.005;
    let rod = primitive::cylinder(OpKey(1), r, 0.02, &at(0.0, 0.0, -0.01));
    let ring = primitive::torus(OpKey(1), r, 0.0015, &Rigid::IDENTITY);
    let (rod, ring) = (rod.unwrap().0, ring.unwrap().0);
    let in_ball = move |p: Point3| r - (p - Point3::ORIGIN).length();
    let in_rod = move |p: Point3| r - math::hypot(p.x, p.y);
    let in_ring = move |p: Point3| 0.0015 - math::hypot(math::hypot(p.x, p.y) - r, p.z);
    let solids: [(&str, &Body, Inside, f64); 3] = [
        ("sphere", &ball(r), &in_ball, r),
        ("cylinder", &rod, &in_rod, r),
        ("torus", &ring, &in_ring, r + 0.0015),
    ];
    for (what, solid, inside, top) in solids {
        for lean in [0.0, 0.1, 0.4] {
            for deep in [1.5e-6, 4e-6, 9e-6] {
                // Along the box, out of the surface, leaning up.
                let out = [math::cos(lean), 0.0, math::sin(lean)];
                let side = [0.0, math::cos(0.3), math::sin(0.3)];
                let size = [1.1e-6, 6e-6, 1.4e-5];
                let start = [top - deep, 2e-6, 1e-6];
                let what = format!("{what}, leaning {lean}, {deep} deep");
                held_small(&what, solid, inside, size, &framed(start, out, side));
            }
        }
    }
}

/// A block one of whose corners a cone's side cuts off within a touch's
/// reach (#2351): the cuts were taken for touches, one point spoke for the
/// whole block, and an intersection gave all of it, a unite none, or a
/// subtraction the whole cone, as successes. No operation may lose a corner
/// silently: here all three are refused, and a little further off, right.
#[test]
fn a_corner_cut_off_within_a_touch_is_refused_not_lost() {
    // Cone, block and its corner in millimetres, and nanometres up.
    let all = [
        (
            [100.0, 100.0],
            [46.4, 60.7, 45.0],
            [-36.4, -60.7, 45.0],
            50.0,
        ),
        ([10.0, 10.0], [0.1, 1.2, 4.0], [1.9, 0.0, 4.0], 40.0),
        ([100.0, 50.0], [13.4, 10.2, 23.8], [-8.4, -10.2, 23.7], 15.0),
        ([100.0, 50.0], [9.7, 94.4, 3.0], [60.3, 0.0, 12.0], 15.0),
        ([10.0, 10.0], [0.9, 7.2, 4.0], [1.1, -7.2, 4.0], 40.0),
        ([20.0, 10.0], [0.3, 9.0, 1.6], [3.7, 0.0, 6.4], 15.0),
        ([100.0, 100.0], [26.1, 27.7, 20.0], [33.9, 0.0, 20.0], 40.0),
    ];
    for ([r, h], size, [x, y, z], up) in cases(all, &[1]) {
        let pose = (
            [r * 1e-3, h * 1e-3],
            size.map(|v| v * 1e-3),
            [x * 1e-3, y * 1e-3, z * 1e-3 + up * 1e-9],
        );
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
            uncertain(cut(op, pose), &format!("r {r} h {h}, {up} nm up, {op:?}"));
        }
    }
    for up in cases([0.0, 10.0, 200.0, 1000.0], &[2]) {
        let z = 0.045 + up * 1e-9;
        all_held(0.1, 0.1, [0.0464, 0.0607, 0.045], [-0.0364, -0.0607, z]);
    }
}

/// Tall boxes with an edge through a cone's tip, or up to 5 um beside it:
/// the section on a side turns so sharply there that it is a spline of
/// several spans, and the search couldn't place where it meets the cone's
/// base. That was taken for an outline crossing itself (#2408), so every
/// unite here was refused, and all three of the fifth's. None crosses.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "minutes in a debug build, where the edge tangent at a vertex stands for it"
)]
fn a_box_with_its_edge_beside_a_tip_is_not_crossed() {
    for (k, row) in BESIDE_A_TIP.into_iter().enumerate() {
        let ([r, h], [w, d, l], turn, about, lean, [dx, dy], under) = row;
        // As they were found: the tip at the origin of a frame, and the box
        // placed as a tool.
        let whole = TURNED
            .iter()
            .find(|t| t.0 == k)
            .map_or(Rigid::IDENTITY, |t| {
                let [x, y, z, a, b, c] = t.1;
                let (up, ahead) = (Vector3::new(a, b, 0.2), Vector3::new(1.0, -c, 0.3));
                Rigid::from_frame(&Frame::new(Point3::new(x, -y, z), up, ahead).unwrap())
            });
        let solid = primitive::cone(OpKey(1), r, h, &whole.then_after(&at(0.0, 0.0, -h)));
        let solid = solid.unwrap().0;
        let post = primitive::block(OpKey(2), w, d, l, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let place = at(dx, dy, 0.0)
            .then_after(&Rigid::rotation(UnitVector3::Z, turn))
            .then_after(&Rigid::rotation(about, lean))
            .then_after(&at(0.0, 0.0, -under));
        let tool = [Tool {
            key: ToolKey(1),
            body: &post,
            place: whole.then_after(&place),
        }];
        let go = |op| {
            let (body, _) = boolean(OpKey(9), op, &solid, &tool)?;
            assert_eq!(check(&body), [], "{k}, {op:?}");
            assert_eq!(check_intersections(&body), [], "{k}, {op:?}");
            Ok::<f64, ryukei::Error>(volume(&body))
        };
        let (all, both) = (volume(&solid), volume(&solid) + w * d * l);
        let kept = go(BooleanOp::Intersect).unwrap();
        let joined = go(BooleanOp::Unite).unwrap();
        let want = SHARED[k];
        assert!((kept / want - 1.0).abs() <= 1e-6, "{k}: {kept:e}");
        // 10 nm on faces a metre across.
        let off = joined + kept - both;
        assert!(off.abs() <= 2e-9 * both, "{k}: {off:e} of {both:e}");
        match go(BooleanOp::Subtract) {
            Ok(left) => assert!(
                (left + kept - all).abs() <= 1e-8 * all,
                "{k}: {left:e} {kept:e}"
            ),
            // Refused before too.
            Err(e) => assert!(
                k == 1 && format!("{e:?}").contains("NonManifold"),
                "{k}: {e:?}"
            ),
        }
    }
}

/// What cone and box share, in m³. Quadrature by formula agrees with each to
/// between 4e-7 and 7e-4 of it, most within its own error.
const SHARED: [f64; 11] = [
    2.538890636e-04,
    9.819788023e-06,
    2.994280916e-06,
    4.411316648e-05,
    1.203320153e-05,
    1.587817158e-04,
    3.051282473e-04,
    1.280697383e-04,
    3.136440859e-06,
    2.994067820e-06,
    2.941117210e-04,
];

/// The poses above that are turned as a whole.
const TURNED: [(usize, [f64; 6]); 4] = [
    (
        0,
        [
            0.7430335631184222,
            0.4669740812866934,
            0.09585292506091092,
            0.400555587325945,
            0.8512783464887707,
            0.5733662447461927,
        ],
    ),
    (
        3,
        [
            0.4342473836861681,
            0.22071405311013548,
            0.05115557920852587,
            0.5213534654501376,
            0.9993571000036703,
            0.6746515613402825,
        ],
    ),
    (
        6,
        [
            0.5581144697002947,
            0.8187486662609319,
            0.34897096986281617,
            0.5932264093522192,
            0.24972797814904257,
            0.1903319241295962,
        ],
    ),
    (
        7,
        [
            0.09606488190252693,
            0.572365963966798,
            0.12710474153217333,
            0.2326287358039778,
            0.6820438140926443,
            0.3839019223636668,
        ],
    ),
];

/// Cone, box, turn about the axis, lean and what about, the axis off the
/// tip, and how far down the box begins.
type Beside = ([f64; 2], [f64; 3], f64, UnitVector3, f64, [f64; 2], f64);

const BESIDE_A_TIP: [Beside; 11] = [
    (
        [0.06066011913274065, 0.8474581898569526],
        [3.632473235958773, 2.063866303802509, 1.1483332392192802],
        5.757634937043848,
        UnitVector3::Y,
        0.0,
        [0.0, 1.1466445815250889e-06],
        0.5741666196096401,
    ),
    (
        [0.014326864221516548, 0.3107144290445392],
        [1.300165173064223, 1.2479766796247387, 0.5206515207953407],
        4.724426017633301,
        UnitVector3::Y,
        0.0,
        [4.169353871155489e-09, 4.129384578649663e-08],
        0.26032576039767036,
    ),
    (
        [0.03962854397867401, 0.01737655444110066],
        [
            0.22802039367909868,
            0.19893993520707784,
            0.02600547795357904,
        ],
        1.577020800271954,
        UnitVector3::Y,
        0.0,
        [4.645976010175699e-06, 9.268185277354118e-09],
        0.01300273897678952,
    ),
    (
        [0.07497823192752946, 0.048421916314804525],
        [0.49360059296933595, 0.2249984258766116, 0.08253429372810092],
        0.4788952470076118,
        UnitVector3::Y,
        0.0,
        [3.050200845118425e-08, 0.0],
        0.04126714686405046,
    ),
    (
        [0.026377612066208634, 1.2594616197246669],
        [5.143356927163502, 1.7861469753628345, 0.7292126866540114],
        4.133916043159728,
        UnitVector3::Y,
        0.22678490117300654,
        [2.4266668678457127e-08, 0.0],
        0.3646063433270057,
    ),
    (
        [0.028728943125790937, 0.43462439866822783],
        [1.853413367176075, 1.280143431845392, 0.8561303771096941],
        4.289731139817055,
        UnitVector3::X,
        -0.04281637360542123,
        [0.0, 5.667287100442324e-07],
        0.42806518855484704,
    ),
    (
        [0.06651812497909662, 0.8144838770356442],
        [3.524008008058963, 3.2013088915958674, 1.1181516467671806],
        5.993315007836022,
        UnitVector3::Y,
        0.0,
        [0.0, 1.0938261018626956e-06],
        0.5590758233835903,
    ),
    (
        [0.06262261183312934, 2.0],
        [8.250490447332517, 5.812807587617056, 1.2778471851693645],
        1.4798578701383467,
        UnitVector3::X,
        -0.025673531657749743,
        [1.0989149858144027e-06, 0.0],
        0.6389235925846822,
    ),
    (
        [0.027374125406223894, 0.5502664890907012],
        [2.3105624579877, 1.1987412599804916, 0.26884537908014766],
        0.7761956609019657,
        UnitVector3::Y,
        0.047178538083924776,
        [0.0, 5.092230232121154e-08],
        0.13442268954007383,
    ),
    (
        [0.02871473722406921, 0.03554308594931929],
        [0.257031292693554, 0.107925346402155, 0.05052578496110615],
        2.0852486550312066,
        UnitVector3::Y,
        0.03228907466774905,
        [0.0, 5.5163905286521656e-08],
        0.025262892480553075,
    ),
    (
        [0.05317284898920254, 0.27326215382582386],
        [1.3057400112601056, 1.284462460224128, 2.675372990638313],
        5.814919845490815,
        UnitVector3::X,
        -0.0708870589203451,
        [3.7696967554398225e-07, 1.3665493865754488e-08],
        1.3376864953191565,
    ),
];

/// A post whose lid's edge touches a cone's side: the side's curve is
/// tangent to that edge where they share a vertex, and nothing crosses.
/// (The cone less the post is refused: it touches itself there.)
#[test]
fn edges_tangent_at_a_vertex_are_not_crossed() {
    let (solid, inside) = cone(0.01, 0.01);
    for ([w, d, l], [x, y, z]) in cases(
        [
            ([1e-3, 3e-3, 2e-3], [1e-3, -1.5e-3, 6e-3]),
            ([1e-3, 3e-3, 3.2e-3], [1e-3, -1.5e-3, 4.8e-3]),
            ([2e-3, 2e-3, 2e-3], [0.0, -1e-3, 6e-3]),
        ],
        &[0],
    ) {
        let place = at(x, y, z);
        let both = shared(&inside, [w, d, l], &place);
        let tool = primitive::block(OpKey(2), w, d, l, &place).unwrap().0;
        let kept = volume(&run(BooleanOp::Intersect, &solid, &tool).unwrap());
        let joined = volume(&run(BooleanOp::Unite, &solid, &tool).unwrap());
        let whole = volume(&solid);
        assert!((kept / both - 1.0).abs() < 1e-3, "{kept:e} {both:e}");
        let sum = whole + w * d * l;
        assert!(
            (joined + kept - sum).abs() <= 1e-8 * sum,
            "{joined:e} {kept:e}"
        );
    }
}

/// A box's side leaning along a flat cone's own, 0.87 um off its axis: the
/// section leaves the box's corner beside its edge, and turns across it
/// under a nanometre off before they part. The edges are together within
/// tolerance all that way, so no curve was missed and nothing crosses.
#[test]
fn a_turn_within_tolerance_is_kept_where_no_curve_was_missed() {
    let (r, h) = (6.95e-3, 9.25e-4);
    let solid = cone(r, h).0;
    let [w, d, l] = [4.8e-3, 2.84e-3, 2e-3];
    let turned = Rigid::rotation(UnitVector3::Z, core::f64::consts::FRAC_PI_2);
    let place = at(8.7e-7, 0.0, 0.0)
        .then_after(&turned)
        .then_after(&Rigid::rotation(UnitVector3::Y, math::atan2(r, h)))
        .then_after(&at(0.0, 0.0, -1.3e-3));
    let place = at(0.0, 0.0, h).then_after(&place);
    let tool = primitive::block(OpKey(2), w, d, l, &place).unwrap().0;
    let kept = volume(&run(BooleanOp::Intersect, &solid, &tool).unwrap());
    let joined = volume(&run(BooleanOp::Unite, &solid, &tool).unwrap());
    let sum = volume(&solid) + w * d * l;
    // `shared`'s lines run along the cone here: its grid is too coarse, and
    // this is what 800 by 800 of them come to.
    assert!((kept / 4.0833e-9 - 1.0).abs() < 1e-3, "{kept:e}");
    assert!(
        (joined + kept - sum).abs() <= 1e-6 * sum,
        "{joined:e} {kept:e} {sum:e}"
    );
}

/// A box's floor or lid a nanometre to a micrometre off the height a side's
/// plane touches the cone at: the sides' curves are found and the floor's
/// isn't, so the section stays open and every piece of the box is taken for
/// one in the cone. The unite dropped the box and the intersect kept the
/// whole of it, sound bodies both; neither is returned now. In a debug
/// build the unite of the quick one.
/// The second's own missing curve, a side's beside its edge, is kept (#2592),
/// and its intersection is right.
#[test]
fn a_section_left_open_is_refused() {
    let poses: [Pose; 3] = [
        (
            [0.1, 0.04624173064532193],
            [
                0.0001659202751571061,
                0.0001241938939150163,
                0.006204897220011764,
            ],
            [
                0.03274211394609792,
                -2.483877878300326e-5,
                0.03102448710005882,
            ],
        ),
        (
            [0.01, 0.002519340271858545],
            [
                0.0010662395738868127,
                4.5001860764681135e-5,
                8.270372937014658e-7,
            ],
            [
                0.006717246562762436,
                -4.5001860764681135e-5,
                0.0008260372937014658,
            ],
        ),
        (
            [0.01, 0.0020578043345748625],
            [
                2.1898314275086267e-5,
                2.3135433841140396e-5,
                0.0003320364532836264,
            ],
            [
                0.0019103654169065197,
                -1.1567716920570198e-5,
                0.001660187266418132,
            ],
        ),
    ];
    let all = [BooleanOp::Unite, BooleanOp::Intersect, BooleanOp::Subtract];
    let (some, ops) = if cfg!(debug_assertions) {
        (&[0][..], &all[..1])
    } else {
        (&[0, 1, 2][..], &all[..])
    };
    for &i in some {
        let pose = poses[i];
        for &op in ops {
            let (what, got) = (format!("{i} {op:?}"), cut(op, pose));
            match (i, op) {
                // What the box and the cone share, by their formulas.
                (1, BooleanOp::Intersect) => {
                    let (got, want) = (volume(&got.expect(&what)), 8.47714e-17);
                    assert!((got - want).abs() <= 1e-5 * want, "{got:e} {want:e}");
                }
                (1, _) => assert!(
                    matches!(
                        got,
                        Err(ryukei::Error::InvalidBoolean(
                            ryukei::BooleanError::NonManifold { .. }
                        ))
                    ),
                    "{what}: {got:?}"
                ),
                _ => uncertain(got, &what),
            }
        }
    }
}

/// Boxes whose section was left open by a cut between one and four
/// tolerances off an edge, taken for a touch (#2592): one's floor is 30 nm out
/// of the cone at its far edge. What box and cone share is from the formulas.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "tens of seconds in a debug build, where the lid whose corners stand out stands for it"
)]
fn a_cut_between_one_and_four_tolerances_off_an_edge_closes_the_section() {
    let poses: [(Pose, f64, [usize; 3]); 2] = [
        (
            (
                [0.1, 0.023010208670266895],
                [
                    0.0003437101904328223,
                    0.0006326435629442164,
                    0.0013288334009762858,
                ],
                [
                    0.07078142344007257,
                    -0.0003163217814721082,
                    0.006644197004881429,
                ],
            ),
            8.580463e-12,
            [5, 6, 8],
        ),
        (
            (
                [0.01, 0.0022870152536818133],
                [
                    8.293332318407933e-5,
                    3.046536750917178e-5,
                    6.047259461181979e-7,
                ],
                [
                    0.00735582897777064,
                    -6.093073501834357e-6,
                    0.0006040812201720798,
                ],
            ),
            2.73779e-17,
            [6, 7, 7],
        ),
    ];
    for (pose, want, faces) in poses {
        let ops = [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite];
        let [both, less, joined] = ops.map(|op| cut(op, pose).unwrap());
        assert!((volume(&both) - want).abs() <= 1e-5 * want);
        assert_eq!([&both, &less, &joined].map(|b| b.faces().count()), faces);
        let ([r, h], [w, d, l], _) = pose;
        let (cone, post) = (core::f64::consts::PI * r * r * h / 3.0, w * d * l);
        for (b, v) in [(&less, cone - want), (&joined, cone + post - want)] {
            assert!((volume(b) - v).abs() <= 1e-12 * cone + 1e-3 * want, "{v:e}");
        }
    }
}

/// A lid 60 nm under that height, whose section closes: a stretch of the
/// side's curve runs past the side itself, off its corner, so it cuts the
/// cone nowhere and leaves the box's corner cut off as it should be.
#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn a_curve_past_a_sides_corner_is_no_open_section() {
    let top = 0.03 * (1.0 - 0.8);
    let l = 0.4 * top;
    let size = [2.8e-3, 8e-4, l];
    let pose = |op| {
        let o = [0.08 - 2.8e-3, -1.6e-4, top - l - 6e-8];
        cut(op, ([0.1, 0.03], size, o))
    };
    let kept = volume(&pose(BooleanOp::Intersect).unwrap());
    let joined = volume(&pose(BooleanOp::Unite).unwrap());
    let (solid, post) = (volume(&cone(0.1, 0.03).0), size[0] * size[1] * size[2]);
    assert!(kept < post, "{kept:e} of {post:e}");
    assert!(
        (joined + kept - solid - post).abs() <= 1e-9 * solid,
        "{joined:e} {kept:e}"
    );
}

/// A box's side 1 um past the plane through the axis: the base's arc
/// touches the box's edge 1 um from their corner and parts again, so the
/// bottom face is pinched and meshes only at some chords. Refused where
/// that face is kept, and right where it isn't.
#[test]
fn a_face_pinched_beside_a_corner_is_refused() {
    let pose = ([0.1, 0.1], [0.02, 0.05, 0.085], [0.06, -1e-6, 0.02]);
    let solid = cone(pose.0[0], pose.0[1]).0;
    let [w, d, l] = pose.1;
    let tool = primitive::block(OpKey(2), w, d, l, &at(pose.2[0], pose.2[1], pose.2[2]));
    let tool = tool.unwrap().0;
    uncertain(run(BooleanOp::Unite, &solid, &tool), "unite");
    uncertain(run(BooleanOp::Subtract, &tool, &solid), "box less cone");
    let kept = volume(&run(BooleanOp::Intersect, &solid, &tool).unwrap());
    let left = volume(&run(BooleanOp::Subtract, &solid, &tool).unwrap());
    let whole = volume(&solid);
    assert!(
        (kept + left - whole).abs() <= 1e-9 * whole,
        "{kept:e} {left:e}"
    );
    assert!((kept / 5.640335243725394e-6 - 1.0).abs() < 1e-3, "{kept:e}");
}

/// A row of the issue's table: boxes of `widths` standing `rho` from the
/// axis, square to the radius and turned about their own axis. In a debug
/// build the first two widths, square.
fn row(r: f64, h: f64, rho: f64, widths: &[f64]) {
    let (body, inside) = cone(r, h);
    let some = if cfg!(debug_assertions) { 1 } else { 2 };
    for &w in &widths[..some + 1] {
        for turn in &[0.0, 30.0_f64][..some] {
            let (s, c) = math::sin_cos(turn.to_radians());
            let (x, y) = (Vector3::new(c, s, 0.0), Vector3::new(-s, c, 0.0));
            let (up, top) = (3.0 * w * (1.0 + h / r), h * (1.0 - rho / r));
            let floor = (top - up).max(top / 2.0);
            let o = Point3::new(rho, 0.0, floor) - (x + y) * (w / 2.0);
            let place = Rigid::from_frame(&Frame::new(o, Vector3::new(0.0, 0.0, 1.0), x).unwrap());
            let what = format!("cone {r} x {h}, {w} box at {rho}, turned {turn}");
            let refused = held(&what, &body, &inside, [w, w, top + up - floor], &place);
            assert_eq!(refused, Vec::<String>::new());
        }
    }
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "seconds in a debug build, where the small box stands for it"
)]
fn boxes_near_a_flat_cones_axis() {
    row(0.010, 0.003, 1e-3, &[2e-5, 5e-5, 1e-4]);
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "ten seconds in a debug build, where the small box stands for it"
)]
fn boxes_a_third_out_on_a_steep_cone() {
    row(0.010, 0.020, 3e-3, &[1e-5, 1e-4, 2e-4]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn boxes_near_a_steep_cones_rim() {
    row(0.010, 0.020, 8e-3, &[1e-4, 3e-4, 5e-4]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn boxes_near_a_large_cones_axis() {
    row(0.100, 0.100, 0.010, &[1e-4, 7e-4, 1e-3]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn boxes_a_third_out_on_a_large_cone() {
    row(0.100, 0.100, 0.030, &[1e-4, 1e-3, 2e-3]);
}

#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn boxes_near_a_large_cones_rim() {
    row(0.100, 0.100, 0.080, &[1e-4, 2e-3, 5e-3]);
}

/// A solid, a point on its side and the outward normal there.
fn curved(
    kind: usize,
    k: f64,
    t: f64,
) -> (Body, Box<dyn Fn(Point3) -> f64 + Sync>, Point3, Vector3) {
    let r = 0.02;
    let id = Rigid::IDENTITY;
    match kind {
        // Cones, from flat to steep.
        0 => {
            let h = r * k;
            let (body, inside) = cone(r, h);
            let p = Point3::new(r * t, 0.0, h * (1.0 - t));
            (body, Box::new(inside), p, Vector3::new(k, 0.0, 1.0))
        }
        // Frustums.
        1 => {
            let (h, r1) = (r * k, 0.4 * r);
            let body = primitive::frustum(OpKey(1), r, r1, h, &id).unwrap().0;
            let at = move |z: f64| r + (r1 - r) * z / h;
            let inside = move |p: Point3| (at(p.z) - math::hypot(p.x, p.y)).min(p.z).min(h - p.z);
            let p = Point3::new(at(h * t), 0.0, h * t);
            (body, Box::new(inside), p, Vector3::new(h, 0.0, r - r1))
        }
        2 => {
            let h = r * k;
            let body = primitive::cylinder(OpKey(1), r, h, &id).unwrap().0;
            let inside = move |p: Point3| (r - math::hypot(p.x, p.y)).min(p.z).min(h - p.z);
            (
                body,
                Box::new(inside),
                Point3::new(r, 0.0, h * t),
                Vector3::new(1.0, 0.0, 0.0),
            )
        }
        3 => {
            let body = primitive::sphere(OpKey(1), r, &id).unwrap().0;
            let inside = move |p: Point3| r - p.to_vector().length();
            let (s, c) = math::sin_cos(1.4 * t);
            let n = Vector3::new(c, 0.0, s);
            (body, Box::new(inside), Point3::ORIGIN + n * r, n)
        }
        _ => {
            let q = 0.3 * r;
            let body = primitive::torus(OpKey(1), r, q, &id).unwrap().0;
            let inside = move |p: Point3| {
                let d = math::hypot(p.x, p.y) - r;
                q - math::hypot(d, p.z)
            };
            let (s, c) = math::sin_cos(3.0 * t);
            let n = Vector3::new(c, 0.0, s);
            (body, Box::new(inside), Point3::new(r, 0.0, 0.0) + n * q, n)
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 60,
        ..ProptestConfig::default()
    })]

    /// Small boxes standing in every curved primitive, tilted off the
    /// normal and turned. A refusal is skipped, a wrong volume never.
    #[test]
    #[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
    fn small_boxes_cut_curved_sides_truly(
        kind in 0usize..5,
        steep in -1.2f64..1.2,
        t in 0.1f64..0.9,
        size in -3.5f64..-1.0,
        slim in 0.3f64..1.0,
        turn in 0.0f64..6.3,
        tilt in (-0.4f64..0.4, -0.4f64..0.4),
        off in (0.0f64..1.0, 0.0f64..1.0),
        square in any::<bool>(),
    ) {
        let (body, inside, p, n) = curved(kind, math::exp(steep), t);
        let w = 0.02 * math::exp(size * core::f64::consts::LN_10);
        let (d, h) = (w * slim, 6.0 * w);
        // Square: standing along the axis, its sides radial, as a feature
        // modelled on a base plane does.
        let up = if square && n.z > 0.2 {
            Vector3::new(0.0, 0.0, 1.0)
        } else {
            n * (1.0 / n.length()) + Vector3::new(0.0, tilt.0, tilt.1)
        };
        let across = Vector3::new(0.0, 1.0, 0.0);
        let f = Frame::new(p, up, across).unwrap();
        let a = if square { 0.0 } else { turn };
        let x = f.x().get() * math::cos(a) + f.y().get() * math::sin(a);
        let o = p - f.z().get() * (h / 2.0);
        let g = Frame::new(o, up, x).unwrap();
        let o = o - g.x().get() * (w * off.0) - g.y().get() * (d * off.1);
        let place = Rigid::from_frame(&Frame::new(o, up, x).unwrap());
        held(&format!("kind {kind}"), &body, &inside, [w, d, h], &place);
    }
}

/// A small box whose edge stands 20 nm out of a sphere, and a cube that
/// holds the box whole: the box can't matter, so the result is the cube's
/// own, whichever tool comes first (#2504).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "most of a minute in a debug build, where the cut past a face's edge stands for it"
)]
fn a_grazing_box_inside_another_tool_is_not_refused() {
    let (r, w) = (0.05f64, 0.03);
    let (s, c) = (math::sin(0.3), math::cos(0.3));
    let (out, t) = (Vector3::new(c, s, 0.0), Vector3::new(-s, c, 0.0));
    let up = Vector3::new(0.0, 0.0, 1.0);
    let n = out * math::cos(0.4) + up * math::sin(0.4);
    let u = n.cross(t);
    let i = &Rigid::IDENTITY;
    let sphere = primitive::sphere(OpKey(1), r, i).unwrap().0;
    let (x, z) = (n * c + u * s, n * s - u * c);
    let slim = [0.0009, 0.011, 0.0065];
    let square = [0.004, 0.004, 0.004];
    for size in [slim, square] {
        let near = Point3::ORIGIN + n * r;
        let mut corner = near + n * 20e-9 - x * size[0] - z * size[2];
        if z.cross(x).dot(t) < 0.0 {
            corner += t * size[1];
        }
        let at = Rigid::from_frame(&Frame::new(corner, z, x).unwrap());
        let small = primitive::block(OpKey(2), size[0], size[1], size[2], &at);
        let small = small.unwrap().0;
        let from = near + t * (size[1] / 2.0 - w / 2.0) - (n + u) * (w / 2.0);
        let at = Rigid::from_frame(&Frame::new(from, u, n).unwrap());
        let cube = primitive::block(OpKey(3), w, w, w, &at).unwrap().0;
        let cut = |op, bodies: &[&Body]| {
            let tools: Vec<Tool> = bodies
                .iter()
                .enumerate()
                .map(|(k, body)| Tool {
                    key: ToolKey(k as u128 + 1),
                    body,
                    place: Rigid::IDENTITY,
                })
                .collect();
            volume(&boolean(OpKey(9), op, &sphere, &tools).unwrap().0)
        };
        for op in [BooleanOp::Subtract, BooleanOp::Unite, BooleanOp::Intersect] {
            let want = cut(op, &[&cube]);
            for both in [[&small, &cube], [&cube, &small]] {
                let got = cut(op, &both);
                assert!((got - want).abs() < 1e-9 * want, "{op:?}: {got:e}");
            }
        }
    }
}

/// A box whose end face stands 0.56 um off a cylinder at one edge and 34 um
/// at the other: the sliver between is cut off, or the operation is refused,
/// but the box is never taken whole (#2504). The volumes are from exact
/// chords; the whole box's differs by 1.8e-11 m3, which a count of points
/// doesn't show.
#[test]
fn a_thin_sliver_past_a_cylinder_is_not_kept_or_dropped() {
    let i = &Rigid::IDENTITY;
    let (r, h) = (0.019594518827919228, 0.0165);
    let rod = primitive::cylinder(OpKey(1), r, h, i).unwrap().0;
    let from = Point3::new(
        -0.013855812338543182,
        -0.013855812338543176,
        0.005062245059053836,
    );
    let x = Vector3::new(0.6753778330920894, 0.7374718859508027, 0.0);
    let at = Rigid::from_frame(&Frame::new(from, Vector3::new(0.0, 0.0, 1.0), x).unwrap());
    let (dx, dy, dz) = (
        0.018579264333529202,
        0.0005702785181493903,
        0.0020166823777047604,
    );
    let slab = primitive::block(OpKey(2), dx, dy, dz, &at).unwrap().0;
    let tools = [Tool {
        key: ToolKey(1),
        body: &slab,
        place: Rigid::IDENTITY,
    }];
    let (inside, outside) = (2.134921615e-8, 1.825024e-11);
    let whole = core::f64::consts::PI * r * r * h;
    for (op, want) in [
        (BooleanOp::Intersect, inside),
        (BooleanOp::Subtract, whole - inside),
        (BooleanOp::Unite, whole + outside),
    ] {
        if let Ok((body, _)) = boolean(OpKey(9), op, &rod, &tools) {
            let got = volume(&body);
            assert!((got - want).abs() < 1e-12, "{op:?}: {got:e}, not {want:e}");
        }
    }
}

/// `solid` with `tools`, each a body and its place, in one boolean.
fn together(op: BooleanOp, solid: &Body, tools: &[(Body, Rigid)]) -> Result<Body, ryukei::Error> {
    let tools: Vec<Tool> = (1..)
        .zip(tools)
        .map(|(k, (body, place))| Tool {
            key: ToolKey(k),
            body,
            place: *place,
        })
        .collect();
    boolean(OpKey(9), op, solid, &tools).map(|(b, _)| b)
}

/// A quarter turn about `tip`, then a move.
fn laid(tip: UnitVector3, [x, y, z]: [f64; 3]) -> Rigid {
    at(x, y, z).then_after(&Rigid::rotation(tip, core::f64::consts::FRAC_PI_2))
}

/// A sphere swallows the place where the cut of a cylinder's wall and a
/// cone's side runs on past the cone's base. What lies beside the cut out
/// there, 14 mm from the cone, once had the unite refused (#2504).
#[test]
fn a_cut_past_a_faces_edge_inside_another_tool_is_not_refused() {
    let i = &Rigid::IDENTITY;
    let rod = primitive::cylinder(OpKey(1), 0.04, 0.04, i).unwrap().0;
    let ball = primitive::sphere(OpKey(10), 0.055, i).unwrap().0;
    let cone = primitive::cone(OpKey(11), 0.0225, 0.02, i).unwrap().0;
    let disc = primitive::cylinder(OpKey(12), 0.015, 0.005, i).unwrap().0;
    let tools = [
        (ball, at(0.03, -0.02, 0.015)),
        (cone, laid(UnitVector3::Y, [0.03, 0.005, 0.0075])),
        (disc, at(-0.03, 0.01, 0.0175)),
    ];
    let body = together(BooleanOp::Unite, &rod, &tools).unwrap();
    // By a count of 520³ points, to within 1e-8 m³.
    let got = volume(&body);
    assert!((got - 7.59914e-4).abs() < 1e-8, "{got:e}");
    assert!(check(&body).is_empty() && check_intersections(&body).is_empty());
}

/// Two cylinders leave a strip of a torus 0.3 mm long and 3 µm deep
/// outside both, one part in 10⁸ of what is left. The kernel once took it
/// for inside one of them, in every operation: refused, or right at a
/// point 1.4 µm inside the strip (#2504).
#[test]
fn a_strip_a_volume_cannot_show_is_not_lost() {
    let i = &Rigid::IDENTITY;
    let ring = primitive::torus(OpKey(1), 0.0125, 0.003125, i).unwrap().0;
    let upright = primitive::cylinder(OpKey(10), 0.021875, 0.01625, i)
        .unwrap()
        .0;
    let lying = primitive::cylinder(OpKey(11), 0.0171875, 0.015625, i)
        .unwrap()
        .0;
    let small = primitive::torus(OpKey(12), 0.0046875, 0.001171875, i)
        .unwrap()
        .0;
    let tools = [
        (upright, at(-0.0078125, -0.015625, -0.008125)),
        (
            lying,
            laid(UnitVector3::X, [0.00234375, 0.01796875, 0.0015625]),
        ),
        (small, at(-0.00625, -0.01171875, 0.003125)),
    ];
    let strip = Point3::new(
        -0.014742710238867045,
        0.005124732399591897,
        -0.0003114961861375314,
    );
    right_at_or_refused(&ring, &tools, strip);
}

/// A sphere under a torus, a frustum, a block and a larger sphere, one
/// hundred nanometres off a grid: a strip of it some 20 µm across is
/// outside all four. The unite once lost it and the intersect kept it
/// (#2504, layout 84319 of its comparison).
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "tens of seconds in a debug build, where the strip between two stands for it"
)]
fn a_strip_between_four_tools_is_not_lost() {
    let i = &Rigid::IDENTITY;
    let ball = primitive::sphere(OpKey(1), 0.04, i).unwrap().0;
    let turned = |by: f64| Rigid::rotation(UnitVector3::Z, by);
    let ring = primitive::torus(OpKey(10), 0.048, 0.012, i).unwrap().0;
    let stub = primitive::frustum(OpKey(11), 0.02, 0.01, 0.016, i)
        .unwrap()
        .0;
    let block = primitive::block(OpKey(12), 0.0075, 0.0275, 0.03, i)
        .unwrap()
        .0;
    let large = primitive::sphere(OpKey(13), 0.065, i).unwrap().0;
    let tools = [
        (ring, at(0.01, 0.015, 0.0)),
        (
            stub,
            laid(UnitVector3::X, [-0.03, 0.0179998, 0.005])
                .then_after(&turned(core::f64::consts::FRAC_PI_2)),
        ),
        (
            block,
            laid(UnitVector3::X, [0.01375, 0.04000005, 0.01375])
                .then_after(&turned(core::f64::consts::PI)),
        ),
        (large, at(0.005, 0.025, -0.0199999)),
    ];
    let strip = Point3::new(
        -0.007131337679130683,
        -0.03819302314782108,
        -0.009462358798759275,
    );
    right_at_or_refused(&ball, &tools, strip);
}

/// Each operation has `p` on the right side, or is refused as uncertain.
/// The point is chosen where a volume, or points at random, show nothing.
fn right_at_or_refused(solid: &Body, tools: &[(Body, Rigid)], p: Point3) {
    let given: Vec<Tool> = (1..)
        .zip(tools)
        .map(|(k, (body, place))| Tool {
            key: ToolKey(k),
            body,
            place: *place,
        })
        .collect();
    for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Unite] {
        match together(op, solid, tools) {
            Ok(b) => assert_eq!(
                misplaced(op, solid, &given, &b, &[p]),
                (vec![], 1),
                "{op:?}"
            ),
            Err(e) => assert!(format!("{e:?}").contains("Uncertain"), "{op:?}: {e:?}"),
        }
    }
}

/// A cylinder as thick as a torus is high, its ends touching the torus all
/// round, and a ball: where a face is in several pieces, a point of it
/// speaks for its own piece only (#2504). The intersect comes out wrong,
/// before #2504 too.
#[test]
fn a_point_of_another_piece_refuses_nothing() {
    let i = &Rigid::IDENTITY;
    let ring = primitive::torus(OpKey(1), 0.02, 0.005, i).unwrap().0;
    let plug = primitive::cylinder(OpKey(10), 0.035, 0.01, i).unwrap().0;
    let ball = primitive::sphere(OpKey(11), 0.02, i).unwrap().0;
    let turn = Rigid::rotation(UnitVector3::Z, core::f64::consts::FRAC_PI_6);
    let tools = [
        (plug, at(-0.00625, -0.01875, -0.005)),
        (ball, at(-0.00625, -0.00625, 0.0).then_after(&turn)),
    ];
    for (op, want, within) in [
        // By an integral of exact chords, and a count of 520³ points.
        (BooleanOp::Subtract, 3.0540315e-6, 1e-10),
        (BooleanOp::Unite, 6.2744e-5, 2e-9),
    ] {
        let got = volume(&together(op, &ring, &tools).unwrap());
        assert!((got - want).abs() < within, "{op:?}: {got:e}");
    }
}

/// A plain notch in a block's edge, its tool overshooting both faces by
/// less than a micrometre (#2957): the block came back whole.
#[test]
fn a_notch_that_barely_overshoots_flat_faces_is_cut() {
    let block = primitive::block(OpKey(1), 20e-3, 20e-3, 20e-3, &Rigid::IDENTITY)
        .unwrap()
        .0;
    for (size, x) in [
        ([4e-3, 3e-3, 5e-3], 8e-3),
        ([2.34e-3, 0.117e-3, 0.705e-3], 8e-3),
    ] {
        let [w, d, h] = size;
        for out in [1e-7, 5e-7, 9e-7] {
            let place = at(x, -out, 20e-3 - h + out);
            let tool = primitive::block(OpKey(2), w, d, h, &place).unwrap().0;
            let notch = w * (d - out) * (h - out);
            for (op, right) in [
                (BooleanOp::Subtract, 8e-6 - notch),
                (BooleanOp::Intersect, notch),
                (BooleanOp::Unite, 8e-6 + w * d * h - notch),
            ] {
                let got = run(op, &block, &tool).unwrap();
                let off = volume(&got) - right;
                assert!(
                    off.abs() < 1e-6 * notch,
                    "{size:?} out {out:e} {op:?}: {off:e}"
                );
            }
        }
    }
}
