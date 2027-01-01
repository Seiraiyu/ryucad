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
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Frame, Point3, Rigid, UnitVector3, Vector3};
use ryukei::intersect::{Inclusion, point_in_body};
use ryukei::math;
use ryukei::measure::{MassOptions, mass};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;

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
    const N: usize = 48;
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

/// Cuts, keeps and joins the box, and holds each to `shared`'s volume.
/// The refusals, if any.
fn held(what: &str, solid: &Body, inside: Inside, size: [f64; 3], place: &Rigid) -> Vec<String> {
    let [w, d, h] = size;
    let tool = primitive::block(OpKey(2), w, d, h, place).unwrap().0;
    let both = shared(inside, size, place);
    let (whole, box_) = (volume(solid), w * d * h);
    // The estimate's own error, the tolerances of the cut's edges, and
    // the quadrature's of the whole solid.
    let slack = 2e-3 * both + 2e-8 * w * d + 1e-9 * whole;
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
fn a_large_block_nearly_on_the_axis_plane_is_cut() {
    let all = [9e-5, 1.1e-4, 0.0, 1e-5, 5e-5, 1e-4, 2e-4];
    for &past in &all[..if cfg!(debug_assertions) { 2 } else { 7 }] {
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
    // 0.13 has no second look, which builds most of these on main: here
    // every one is refused.
    assert_eq!(refused.len(), 33, "{refused:#?}");
}

/// Boxes that took the whole sphere with them (#2504): the subtraction was
/// the box's six faces alone and the union nothing, both as successes. The
/// first has a corner 35 nm outside a sphere of 36 mm, the second an edge
/// along it 0.7 micrometres outside, the third a corner 19 nm outside; the
/// fourth is a post square to the sphere, its lid's corners half a
/// micrometre out. The fifth stands 0.6 mm out of its sphere: a union
/// dropped it and an intersection gave it back whole. The last is a post
/// again, its lid's corners 37 nm out, whose cuts lie on the box's own edges
/// and so on no face of it (#2580).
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
            3,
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
            3,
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
    for (r, size, [x, y, z], a, c, refusals) in all {
        let ball = primitive::sphere(OpKey(1), r, &Rigid::IDENTITY).unwrap().0;
        let inside = move |p: Point3| r - (p - Point3::ORIGIN).length();
        let v = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
        let place = Rigid::from_frame(&Frame::new(Point3::new(x, y, z), v(c), v(a)).unwrap());
        let refused = held(&format!("sphere {r}"), &ball, &inside, size, &place);
        assert_eq!(refused.len(), refusals, "{refused:#?}");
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

/// A lid tens of nanometres under the height its side's plane touches the
/// cone at (#2352): the body the steps after the cut would make has two
/// flat faces crossing, or a flat face whose outline crosses itself, which
/// `check` and `check_intersections` pass (#2353). Refused, not returned.
#[test]
fn a_cut_whose_faces_would_cross_is_refused() {
    let steep = |e: f64| -> Pose {
        let (size, z) = ([1.6e-3, 8e-4, 4e-3], 6e-3 + e);
        ([0.01, 0.05], size, [6.4e-3, -1.6e-4, z])
    };
    for op in [BooleanOp::Intersect, BooleanOp::Subtract, BooleanOp::Unite] {
        uncertain(cut(op, steep(-3e-8)), &format!("{op:?}"));
    }
    let pose = (
        [0.01, 0.1],
        [1.6e-3, 8e-4, 8e-3],
        [6.4e-3, -1.6e-4, 0.012 - 5e-8],
    );
    uncertain(cut(BooleanOp::Unite, pose), "steeper");
}

/// A box's floor or lid a nanometre to a micrometre off the height a side's
/// plane touches the cone at: the sides' curves are found and the floor's
/// isn't, so the section stays open and every piece of the box is taken for
/// one in the cone. The unite dropped the box and the intersect kept the
/// whole of it, sound bodies both; neither is returned now. In a debug
/// build the unite of the three quick ones.
#[test]
fn a_section_left_open_is_refused() {
    let poses: [Pose; 5] = [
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
        (&[0, 1, 3][..], &all[..1])
    } else {
        (&[0, 1, 2, 3, 4][..], &all[..])
    };
    for &i in some {
        let pose = poses[i];
        for &op in ops {
            uncertain(cut(op, pose), &format!("{i} {op:?}"));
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
fn boxes_near_a_flat_cones_axis() {
    row(0.010, 0.003, 1e-3, &[2e-5, 5e-5, 1e-4]);
}

#[test]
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
    for (op, want) in [
        (BooleanOp::Subtract, Inclusion::Inside),
        (BooleanOp::Intersect, Inclusion::Outside),
        (BooleanOp::Unite, Inclusion::Inside),
    ] {
        match together(op, &ring, &tools) {
            Ok(body) => assert_eq!(point_in_body(&body, strip).unwrap(), want, "{op:?}"),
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
