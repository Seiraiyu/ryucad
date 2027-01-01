//! Bodies `heal::seamed` cuts open for export.

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::check::check;
use ryukei::geom::{Frame, Point3, Rigid, Surface, Vector3};
use ryukei::heal::{HealOptions, Loop, heal, seamed};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::right::{assert_right, volume};

/// Issue #298: NIST STC 07 (AP242 edition 3) heals and checks, but
/// heal::seamed couldn't cut its countersink cone (half-angle about 59
/// degrees, a reversed face) open: the face is a lune between two rulings
/// through the apex, and the rulings stop 3.4 nm short of it, so their
/// samples weren't on the pole and the loop read as winding round the
/// cone. The body is NIST's (public domain), as ryustep read it with key
/// 7, encoded.
#[test]
fn nist_stc_07_s_countersink_is_cut_open() {
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/nist_stc_07_countersink.body"),
    )
    .unwrap();
    let body = ryukei::codec::decode_body(&bytes).unwrap();
    ryukei::heal::seamed(&body, 1e-7).unwrap();
}

/// Issue #620: race body 1318 (boolean seed 731) has a cylinder face of
/// one loop that touches itself at a vertex: a whole circle and a path
/// round the other way, so the loop winds round nothing and covers the
/// whole turn, and `seamed` leaves it whole. `seamed_with_origins_unpinched`
/// (USD's) cuts it at that vertex into the two pieces, which wind one each
/// way, and seams the face between them; every other face is cut as
/// `seamed` cuts it.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "seconds in a debug build: CI runs it in release"
)]
fn a_loop_touching_itself_round_a_cylinder_is_seamed_for_usd() {
    let body = ryukei_testkit::race::boolean_body(731).expect("it builds");
    let (whole, o) = ryukei::heal::seamed_with_origins(&body, 1e-7).unwrap();
    let (cut, p) = ryukei::heal::seamed_with_origins_unpinched(&body, 1e-7).unwrap();
    let seams = |o: &ryukei::heal::Origins| o.edges.iter().filter(|e| e.is_none()).count();
    assert_eq!(seams(&p), seams(&o) + 1);
    assert_eq!(cut.faces.len(), whole.faces.len());
    let loops = |s: &ryukei::heal::Shape| s.faces.iter().map(|f| f.loops.len()).sum::<usize>();
    assert_eq!(loops(&cut), loops(&whole));
}

/// `b` as a file holds it, healed again: checked, and the same faces,
/// edges and vertices, each within resolution (a file states no
/// tolerances).
fn comes_back(what: &str, b: &Body) {
    let s = seamed(b, 1e-7).unwrap_or_else(|e| panic!("{what}: {e}"));
    let (h, ..) =
        heal(OpKey(90), &s, &HealOptions::default()).unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(check(&h), [], "{what}");
    assert_eq!(h.counts(), b.counts(), "{what}");
    let (got, right) = (volume(&h), volume(b));
    assert!(
        (got - right).abs() <= 1e-6 * right,
        "{what}: {got:e}, not {right:e}"
    );
    for v in h.vertices() {
        let t = h.vertex(v).unwrap().tolerance.get();
        assert!(t < 1.5e-8, "{what}: a vertex's tolerance is {t:e}");
    }
    for e in h.edges() {
        let t = h.edge(e).unwrap().tolerance.get();
        assert!(t < 1.5e-8, "{what}: an edge's tolerance is {t:e}");
    }
}

/// The tests' cone of base radius `r` and height `2 r`, its base on
/// `z = 0`, with `flats` planed off its upper half: planes through its
/// apex, `lean` out from its axis, stopping at half its height. Its
/// base circle stays whole.
fn planed_cone(r: f64, flats: &[f64], lean: f64) -> Body {
    let (cone, _) = primitive::cone(OpKey(80), r, 2.0 * r, &Rigid::IDENTITY).unwrap();
    // A block whose side `x = 0` is the flat, clear of the cone's others.
    let (block, _) =
        primitive::block(OpKey(81), 4.0 * r, 8.0 * r, 4.0 * r, &Rigid::IDENTITY).unwrap();
    let apex = Vector3::new(0.0, 0.0, 2.0 * r);
    let turned = |axis: Vector3, angle: f64| Rigid::rotation(axis.normalize().unwrap(), angle);
    let (y, z) = (Vector3::new(0.0, 1.0, 0.0), Vector3::new(0.0, 0.0, 1.0));
    let tools: Vec<Tool> = flats
        .iter()
        .enumerate()
        .map(|(i, &turn)| Tool {
            key: ToolKey(i as u128 + 1),
            body: &block,
            place: Rigid::translation(apex)
                .then_after(&turned(z, turn))
                .then_after(&turned(y, -lean))
                .then_after(&Rigid::translation(Vector3::new(0.0, -4.0 * r, -r))),
        })
        .collect();
    let (b, _) = boolean(OpKey(82), BooleanOp::Subtract, &cone, &tools).unwrap();
    assert_eq!(check(&b), []);
    assert_right("planed", BooleanOp::Subtract, &cone, &tools, &b);
    b
}

/// A cone cut to its apex from one side, its base circle left whole: the
/// cone face has a loop through its apex and one winding round it, and
/// no lone vertex since #2285 (#2320). `seamed` found it no seam, since it read
/// the loop's angle at the apex, where there is none. Healing then took
/// the rulings to lie off the cone by a 4,096th of their length, past
/// the cap from 0.41 m on. At a part's size and past it, at every turn.
#[test]
fn a_cone_planed_to_its_apex_comes_back() {
    for r in [0.01, 0.5] {
        for turn in [0.0, 0.7, 2.0, 3.5, 5.0] {
            for lean in [0.1, 0.3] {
                let b = planed_cone(r, &[turn], lean);
                comes_back(&format!("{r} m, {turn}, {lean}"), &b);
            }
        }
    }
}

/// Two flats: the cone face meets its apex in two sectors, its loop
/// passing the apex twice. The seam runs in one of them.
#[test]
fn a_cone_planed_twice_to_its_apex_comes_back() {
    for turn in [0.0, 0.7, 2.0, 3.5, 5.0] {
        let b = planed_cone(0.01, &[turn, turn + 2.0], 0.3);
        comes_back(&format!("{turn}"), &b);
    }
}

/// #2320: heal_props' boolean seed 300, here so a debug build runs it: a cone
/// with another cut from it, their apexes at one point.
#[test]
fn a_cone_notched_by_a_cone_at_its_apex_comes_back() {
    let mut g = ryukei_testkit::Lcg::new(300);
    let d: Vec<u8> = (0..96).map(|_| (g.next_u64() >> 56) as u8).collect();
    let case = ryukei_testkit::boolean_bytes::boolean_case(&d).unwrap();
    let (b, _) = boolean(OpKey(9), case.op, &case.target, &case.tools()).unwrap();
    assert_right("seed 300", case.op, &case.target, &case.tools(), &b);
    comes_back("seed 300", &b);
}

/// heal_props' blend seed 178, here so a debug build runs it: a block
/// with a steep cone (half-angle 0.245) lying on its top, their axis in
/// the top's plane, and one edge chamfered. Main refused the union until
/// #2293. The cone's face is half a cone, its two rulings 1.03 m long
/// from the apex, which healing took to lie 0.25 mm off it (#2320).
#[test]
fn a_block_with_a_steep_cone_on_its_top_comes_back() {
    let mut g = ryukei_testkit::Lcg::new(178);
    let d: Vec<u8> = (0..96).map(|_| (g.next_u64() >> 56) as u8).collect();
    let case = ryukei_testkit::blend_bytes::blend_case(&d).expect("the union builds (#2293)");
    comes_back("seed 178's union", &case.body);
    let (b, _) = ryukei::blend::blend(OpKey(9), &case.body, &case.blends).unwrap();
    comes_back("seed 178", &b);
}

/// #2706: a hole leaving a cone at half a degree, and one at 1.2 degrees.
/// Nearly half a turn round such a hole is at the tips of the long thin
/// oval it ends in, between two of the seam's samples, which read as a
/// step past the far side: no line crossed the oval and the hole's wall
/// was refused. Which turns of the bore about its own axis that hit was
/// chance: 9 and 12 of 24.
#[test]
fn a_long_shallow_holes_wall_is_cut_open_at_every_turn() {
    for ([base, tall], r, up, z) in [
        (
            [0.026329738756867394, 0.04645184839334678],
            0.00011516943527531999,
            0.39048500270350706,
            [
                -0.49901246595562804,
                -0.0317160581592322,
                0.8660142322593338,
            ],
        ),
        (
            [0.03033059719708982, 0.07737317868458407],
            0.0009709806915510693,
            0.7835200456525782,
            [
                -0.38504261423346403,
                0.023009096097047297,
                0.922611926392162,
            ],
        ),
    ] {
        let cone = primitive::cone(OpKey(1), base, tall, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let len = 6.0 * (base + tall);
        let middle = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
        let rod = primitive::cylinder(OpKey(5), r, len, &middle).unwrap().0;
        let at = Point3::new(base * (1.0 - up), 0.0, up * tall);
        let z = Vector3::new(z[0], z[1], z[2]);
        let x = z.cross(Vector3::new(0.0, 0.0, 1.0));
        let x = x / x.length();
        let (mut made, mut refused) = (0, Vec::new());
        for k in 0..24 {
            let (s, c) = ryukei::math::sin_cos(f64::from(k) * core::f64::consts::TAU / 24.0 + 0.01);
            let place = Rigid::from_frame(&Frame::new(at, z, x * c + z.cross(x) * s).unwrap());
            let tool = Tool {
                key: ToolKey(1),
                body: &rod,
                place,
            };
            // Some turns' cuts are refused (#2583).
            let Ok((cut, _)) = boolean(OpKey(9), BooleanOp::Subtract, &cone, &[tool]) else {
                continue;
            };
            made += 1;
            assert_eq!(check(&cut), []);
            if let Err(e) = seamed(&cut, 1e-7) {
                refused.push((k, e));
            }
        }
        assert!(made > 0 && refused.is_empty(), "{made} made, {refused:?}");
    }
}

/// #2706 as well: a hole through a cone's rim, whose edge passes 0.06 to
/// 0.4 mm from the cone's tip. There it turns nearly half way round the
/// tip between two samples, so whether the wall goes round the cone was
/// misread both ways: a seam where none belongs, or none where one does.
/// With its rim cut open the wall needs one just where it holds the tip.
#[test]
fn a_cone_with_its_rim_cut_has_a_seam_just_where_it_holds_its_tip() {
    let mut seen = [0, 0];
    for (base, tall, r, o, z, x) in [
        (
            0.017366710090985362,
            0.012113918848472677,
            0.0009836025910664541,
            [
                -0.0004682343399935374,
                0.006204356660216588,
                0.007773845016465468,
            ],
            [0.02587331646156575, 0.7886024714505394, -0.6143587824043706],
            [0.35181006882897153, -0.58243211367337, -0.7328045499534819],
        ),
        (
            0.009350325105207929,
            0.008221705713782383,
            0.0009881080559239839,
            [
                0.004327806325925165,
                0.0036249337721381454,
                0.0032577647766194573,
            ],
            [0.5621763962131741, 0.3893929072696582, -0.729610076211158],
            [0.8226961834800779, -0.1732449903234865, 0.5414398978789143],
        ),
        (
            0.06222009034061982,
            0.0632563260681096,
            0.00489453684241768,
            [
                -0.04524663606411351,
                -0.02703367295516393,
                0.009671045443118179,
            ],
            [0.6029998302393365, 0.42063072451410466, 0.6778355245382695],
            [
                0.7437264926259998,
                0.010923540466521109,
                -0.6683947788769039,
            ],
        ),
        (
            0.010627994986062386,
            0.01627829303367826,
            0.0025331829337842007,
            [
                -0.0006304523527689387,
                -0.0033561371475558373,
                0.011047978836207699,
            ],
            [
                -0.47256841562700963,
                -0.3385960490032674,
                -0.8136533710070616,
            ],
            [-0.1355892623757641, 0.9401899825587031, -0.3125033577814197],
        ),
    ] {
        let cone = primitive::cone(OpKey(1), base, tall, &Rigid::IDENTITY)
            .unwrap()
            .0;
        let len = 14.0 * base;
        let middle = Rigid::translation(Vector3::new(0.0, 0.0, -len / 2.0));
        let rod = primitive::cylinder(OpKey(5), r, len, &middle).unwrap().0;
        let [z, x] = [z, x].map(|[a, b, c]| Vector3::new(a, b, c));
        let o = Point3::new(o[0], o[1], o[2]);
        let place = Rigid::from_frame(&Frame::new(o, z, x).unwrap());
        let tip = Point3::new(0.0, 0.0, tall) - o;
        let drilled = (tip - z * tip.dot(z)).length() < r;
        for (op, holds) in [
            (BooleanOp::Subtract, !drilled),
            (BooleanOp::Intersect, drilled),
        ] {
            let tool = Tool {
                key: ToolKey(1),
                body: &rod,
                place,
            };
            let (cut, _) = boolean(OpKey(9), op, &cone, &[tool]).unwrap();
            let shape = seamed(&cut, 1e-7).unwrap();
            let seams = shape
                .faces
                .iter()
                .filter(|f| matches!(shape.surfaces[f.surface], Surface::Cone(_)))
                .map(|f| {
                    let mut edges: Vec<usize> = f
                        .loops
                        .iter()
                        .flat_map(|l| match l {
                            Loop::Edges(uses) => uses.iter().map(|u| u.edge).collect(),
                            Loop::Vertex(_) => vec![],
                        })
                        .collect();
                    edges.sort_unstable();
                    edges.windows(2).filter(|w| w[0] == w[1]).count()
                })
                .sum::<usize>();
            assert_eq!(seams, usize::from(holds), "{op:?} with a bore of {r:e}");
            seen[usize::from(holds)] += 1;
            comes_back(&format!("{op:?} with a bore of {r:e}"), &cut);
        }
    }
    assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
}
