//! Inputs the `sweep` fuzz target found while the self-intersection check
//! was being made robust, and the `boolean` target while booleans were,
//! replayed: each sweep must come out sound, and not cross or overlap
//! itself; each boolean must also mesh without faults. The `heal` target's
//! finds must heal into a body that checks, and their mild faults back
//! into the body they were written from.

use ryukei::Error;
use ryukei::boolean::boolean;
use ryukei::check::{Fault, check, check_intersections};
use ryukei::geom::{KnotVector, NurbsSurface, Point3};
use ryukei::heal::{HealOptions, heal};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::OpKey;
use ryukei::offset::{offset_body_with, shell_with};
use ryukei_testkit::boolean_bytes::boolean_case;
use ryukei_testkit::crossing::{SelfUnionRun, self_union_run};
use ryukei_testkit::heal_bytes::heal_case;
use ryukei_testkit::nurbs_bytes::{self, Case};
use ryukei_testkit::offset_bytes::{Op, offset_case_past};
use ryukei_testkit::right::{assert_right, volume};
use ryukei_testkit::sweep_bytes::sweep;
use ryukei_testkit::tolerant_bytes::{TolerantRun, tolerant_case, tolerant_run};

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// A boolean from the bytes, which must succeed, come out sound and right,
/// and mesh.
fn boolean_sound(hex: &str) {
    let case = boolean_case(&bytes(hex)).expect("operands");
    let (body, _) = boolean(OpKey(9), case.op, &case.target, &case.tools()).unwrap();
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
    let m = tessellate(&body, &MeshParams::new(1e-2, 0.5)).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(&body, &m), Ok(()));
    assert_right("the case", case.op, &case.target, &case.tools(), &body);
}

/// The `tolerant` target's run of the bytes; a boolean it builds must be
/// right. The target itself asks only for a sound one.
fn tolerant_right(hex: &str) -> TolerantRun {
    let data = bytes(hex);
    let out = tolerant_run(&data);
    if matches!(out, TolerantRun::Built) && data[0].is_multiple_of(2) {
        let case = tolerant_case(&data[1..]).expect("it ran").tolerant;
        let (body, _) = boolean(OpKey(9), case.op, &case.target, &case.tools()).unwrap();
        assert_right("the case", case.op, &case.target, &case.tools(), &body);
    }
    out
}

/// A shape from the bytes, which must heal into a body that checks, the
/// body it was written from where its faults are mild.
fn heals(hex: &str) {
    let case = heal_case(&bytes(hex)).expect("a shape");
    let (body, _, _) = heal(OpKey(0x4ea1), &case.shape, &HealOptions::default()).unwrap();
    assert_eq!(check(&body), []);
    if case.mild {
        assert_eq!(body.counts(), case.body.counts());
        let (got, right) = (volume(&body), volume(&case.body));
        assert!(
            (got - right).abs() <= 1e-6 * right,
            "{got:e}, not {right:e}"
        );
    }
}

fn sound(hex: &str) {
    let (body, _) = sweep(&bytes(hex)).expect("a body");
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
}

/// A slot turned part way: its lines touch the swept arcs' tori at their vertices, in contacts only rounding can place.
#[test]
fn a_slot_turned_part_way() {
    sound(concat!(
        "312f15f660bf7e39922f4a7c7784af12ac8d0ef38a968448aa4e78b7d54c62fd9a0f9c13",
        "111267c8b191ac37bf7bf837cc21e7c7008b8cb7073c9f8ae35b89d8895fdd9969f5438a",
        "acb13be55cc2487ce0b5a3997daf3d7fa5ecd7867099bf5847dcb5501469c114f3a552cf",
        "03b821a50bcb22a122912c079dac8e9537820deb158c6630adc0238251ddd336c6d26099",
        "7efd74baa0c517d40e4990d982ae7e8a79fc4de923a5844b6404ff769646a4d1097ad126",
        "d9",
    ));
}

/// A slot turned part way: a cap meets a torus face where the face's boundary line, run on, would lie, and crossings fall at the middles of brackets.
#[test]
fn a_slot_whose_cap_meets_a_torus_side() {
    sound(concat!(
        "253f9f391434a4c0502f9f35381bf99ca3acb3e774051030533230c88c793974076db26a",
        "044a7f1b13bf98d9e4cf4711c659821397ba12a62faaa5bb6c39daeaeebd00d053be8a48",
        "c38977c8a2404011af041712bb9b1a528b45deb1923383ef3ac375223b9cfb8494448982",
        "c1cc8e5e6ab562749a",
    ));
}

/// A NURBS blob turned part way: rays must not be aimed at the joints between a pcurve's pieces.
#[test]
fn a_blob_turned_part_way() {
    sound(concat!(
        "e47e0d144cb08a6401afa080b1074e79b315fd9b615e5bd798f6293c16058668608392da",
        "4de057e31a6331f76a5d390ec50fdf111c7303190338504231f717d1729ebde7a9c5f676",
        "ced8ef9f8e3ebf40a9a7f24593d6c8a015a264753980f0744a12e57ad3e92c93eefddd81",
        "4e9527193c8f5d1e660bb223ff12914c71622a96d1dcc73492a8bbebd3bdbd1ed7a2fcd9",
        "a17a861847b10614dd2deafc9f8cb6406559d4a115dd7f85c5b9fd1b08c4d12e46f49e11",
        "466fa0f45f639361062357b52760fe4186190d",
    ));
}

/// A torus minus a coaxial cone touching its tube all round: the circle
/// where they touch is an edge alone in two loops of the torus face, which
/// merging must remove.
#[test]
fn a_torus_touched_all_round_by_a_cone() {
    boolean_sound(concat!(
        "0aafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafafaf",
        "afafafafafafafafafafaf0aff03",
    ));
}

/// A torus minus two blocks: the torus face's loop passes through one
/// vertex twice, and its two visits must be one point of the mesh.
#[test]
fn a_torus_face_whose_loop_passes_a_vertex_twice() {
    boolean_sound("a319191919191919191919191919191919191919191919191919ff5b");
}

/// A block minus a cone and a block: a quarter of the cone from its apex,
/// one edge along the seam, the apex exactly at the strip's edge.
#[test]
fn a_cone_wedge_along_its_seam() {
    boolean_sound("970700001e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e1e20");
}

/// A cylinder minus a cone touching it near a point: out of the shared
/// vertex at the tangent wedge's tip, both faces' edges run together.
#[test]
fn a_cylinder_minus_a_cone_touching_it() {
    boolean_sound("0a0a060606060606060606060606060606d3c806060606060606060609000000adae");
}

/// Blocks united on a grid: out of a tangent wedge's tip, one face's edge
/// lies on the other face within the touch rule's reach.
#[test]
fn an_edge_lying_on_a_face_out_of_a_tangent_tip() {
    boolean_sound(concat!(
        "0108ffbfffffffffffffffffffffffffffffffffffffffff3effffffffffffffffffffff",
        "ffffffffffffffffffffffffffffffff2408",
    ));
}

/// The same tangent tip, mirrored.
#[test]
fn the_same_tip_seen_from_the_other_side() {
    boolean_sound("29faf700000000000000047a7f7f7f7f7f7f7f7f2a");
}

/// A ball united with a tilted block whose face plane holds the ball's
/// axis: the hemisphere left is a lune exactly half a turn wide, and the
/// jumps across both poles round the same way, so its ring seemed to wind.
#[test]
fn a_hemisphere_cut_through_both_poles() {
    boolean_sound(concat!(
        "0f00000000000000000a000026000000000400007e7e7e7e7e7e7e7e7e7e7e7e7e7e7e7e",
        "7e7e7e7e7e7e7e2400000000000000000a00",
    ));
}

/// A ball united with two blocks, its centre on a face plane holding its
/// axis: the half left runs through one pole, half a turn across it, and
/// straddles the seam, which its jump along the pole crosses.
#[test]
fn a_hemisphere_through_one_pole_across_the_seam() {
    boolean_sound("0f0000005d000000000a000026000000000400002400000000000000000a00");
}

/// A cylinder, a cone's frustum and a ball written with no faults: a
/// vertex of the cylinder lies in the plane of the frustum's base, so
/// every ray from it was taken as grazing that face's triangles, and
/// which shell held which was uncertain.
#[test]
fn a_vertex_in_the_plane_of_another_shells_face() {
    heals(concat!(
        "08fc383430366131323038303166663166356133383838356238383133643137393266",
        "396438336262330000000000000000343532326530316537313032623732",
        "00f7",
    ));
}

/// A square a centimetre across carried 3 m beyond a 0.2 m bend's centre:
/// it runs back over itself round the bend, so it is refused at once,
/// where its ribbon-like sides took about 150 s a body to trace (issue
/// #133).
#[test]
fn a_profile_carried_back_over_itself_round_a_bend() {
    let _timed = timed();
    let start = std::time::Instant::now();
    let data = [47, 38, 26, 0, 49, 26, 0, 49, 26, 0, 0, 31, 31, 31, 31, 31];
    assert!(ryukei_testkit::along_bytes::carried(&data).is_none());
    eprintln!("{:?}", start.elapsed());
    assert!(
        !bars() || start.elapsed().as_secs() < 10,
        "{:?}",
        start.elapsed()
    );
}

/// A slot swept askew along three collinear legs a tenth of a metre each
/// (issue #160): each straight side lies on one plane with the next leg's
/// across their joint. Faces on one surface can't be certified apart
/// beside the edge they share, and trying it exhausted the search's
/// budget both ways, about five seconds a pair in release, four pairs; in
/// the fuzzer, under its sanitizer, that churn took the process past its
/// 2 GB limit. They are now intersected as coincident faces at once.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn a_slot_swept_along_three_collinear_legs() {
    let data = [
        0x2e, 0x31, 0x43, 0x1a, 0x2e, 0x31, 0x43, 0x43, 0x60, 0x1a, 0x00, 0x43, 0x43, 0x23,
    ];
    let (body, _, along) = ryukei_testkit::along_bytes::carried(&data).expect("a body");
    assert!(along);
    assert_eq!(body.counts().faces, 14);
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
}

/// The `boolean` target's general case (plan 8.F's campaign): spline,
/// swept and lofted operands whose trace once ran past libFuzzer's 1,200 s
/// (under its sanitizer), pairing thousands of singular leaves two by
/// two (now swept in order instead). It is refused, typed, in about half
/// a minute in release.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn a_general_boolean_with_thousands_of_singular_leaves() {
    let _timed = timed();
    use ryukei::{BooleanError, Error};
    use ryukei_testkit::boolean_bytes::general_case;
    let start = std::time::Instant::now();
    let case = general_case(&bytes(concat!(
        "000000000000090a00000000ffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "ffffffffffffffffffffff0000000000000000000000000000000000000500000000",
    )))
    .expect("operands");
    match boolean(OpKey(9), case.op, &case.target, &case.tools()) {
        Err(Error::InvalidBoolean(BooleanError::Uncertain { .. })) => {}
        Ok((body, _)) => {
            assert_eq!(check(&body), []);
            assert_eq!(check_intersections(&body), []);
        }
        Err(e) => panic!("unexpected {e:?}"),
    }
    eprintln!("{:?}", start.elapsed());
    assert!(
        !bars() || start.elapsed().as_secs() < 300,
        "{:?}",
        start.elapsed()
    );
}

/// The `blend` target's spline case (plan 8.F's campaign): fillets on
/// spline faces whose rails' pcurves took 34 minutes to certify under the
/// fuzzer's sanitizer and debug assertions, past libFuzzer's 1,200 s. It
/// builds and checks clean in seconds in release. Its pipe face stalled
/// the mesher at 1 cm and 0.3 rad (#255): its plane was stretched round
/// the tube, and refinement split the longest plane edge of triangles
/// that turned too far round it. Now it meshes at every chord and angle
/// tried, within the chord.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn a_spline_fillet_whose_rails_took_half_an_hour() {
    let _timed = timed();
    use ryukei::blend::blend;
    use ryukei_testkit::blend_bytes::spline_case;
    let start = std::time::Instant::now();
    let case = spline_case(&bytes(concat!(
        "4e4f4f4f4f4f4f4f4f4f4f4f4f4f4ffc4f4f4f4f204f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f",
        "4f4f4f4f0000004f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f4f",
        "4f4f4f4f4f0000004f584f4f200000004f4f4f4f4f4f4f0a",
    )))
    .expect("a case");
    let (body, _) = blend(OpKey(9), &case.body, &case.blends).unwrap();
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
    for chord in [1e-3, 1e-2, 3e-2] {
        for angle in [0.3, 0.5, 1.0] {
            let p = MeshParams::new(chord, angle);
            let m = tessellate(&body, &p).unwrap();
            assert_eq!(m.faults, [], "{chord} m, {angle} rad");
            check_mesh(&body, &m).unwrap();
            let d = ryukei_testkit::mesh::deviation(&body, &m, 4, 40);
            assert!(d <= chord, "{chord} m, {angle} rad: {d}");
        }
    }
    eprintln!("{:?}", start.elapsed());
    assert!(
        !bars() || start.elapsed().as_secs() < 300,
        "{:?}",
        start.elapsed()
    );
}

/// A profile swept along a path (issue #222, from the `sweep` target): it
/// lies wholly beyond the path's centre of curvature, so its section runs
/// backwards all along. It was built inside out (its loops laid out for a
/// section moving forwards, its faces' senses taken from the geometry),
/// which `check` doesn't see on curved faces, and four faces stalled the
/// mesher. It is refused as `PathTooCurved`, as a fold is.
#[test]
fn a_sweep_carried_backwards_whole_is_refused() {
    let data = bytes("3d01ff00e5000e00000000000000002b");
    let (made, _, along) = ryukei_testkit::along_bytes::outcome(&data).expect("a sweep");
    assert!(along);
    assert!(
        matches!(
            made,
            Err(ryukei::Error::InvalidSweep(
                ryukei::SweepError::PathTooCurved { .. }
            ))
        ),
        "{made:?}"
    );
}

/// The sweep fuzz target's timeout, in seconds: a find past it ran away.
const RUNAWAY: f64 = 600.0;

/// #260's two sweep finds, as the sweep fuzz target read them.
const RUNAWAY_SWEEPS: [&str; 2] = [
    // sweep/timeout-1c7ea944cd423ea6d97ae931e51c0305782a55ed
    concat!(
        "0adfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdf0000000000000008dfdfdfdfdfdfdfdfdfdfdf",
        "dfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdf",
        "dfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdfdf",
    ),
    // sweep/timeout-a73041963ed854e33b70395d83be635a32f8982c
    concat!(
        "8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8caf8c8c8c8c8c8c8c8c8c8c8c8c",
        "8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c",
        "8c8c8c8c8c8c8c8c8c8c0a0a",
    ),
];

/// Whether this file's time limits are asserted: only with
/// `RYUKEI_BARS=1`, on the machine they were recorded on, since one case's
/// time varies 7 to 160 times between CPUs and with load (plan 15.C's
/// review: a Xeon E5-2650 and an Opteron 6380 passed the 300 s limits
/// below). Times are always printed; what bounds a case on every machine
/// is the kernel's caps, in units (`runaway_finds_end_under_the_caps`).
fn bars() -> bool {
    std::env::var("RYUKEI_BARS").as_deref() == Ok("1")
}

/// Held by the tests that time themselves, so in a bars run none shares
/// the machine with a sibling.
static TIMED: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn timed() -> std::sync::MutexGuard<'static, ()> {
    TIMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// #260's two sweep finds build and check clean, each under 30 s on one
/// thread (cox-worker-2: about 6 and 2 s), not refused at a cap: the
/// second's cone legs part at their straight section (plan 15.C).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_runaway_sweeps_build_and_check_clean() {
    let _timed = timed();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    for hex in RUNAWAY_SWEEPS {
        let s = pool.install(|| {
            let t = std::time::Instant::now();
            let (made, _, _) = ryukei_testkit::along_bytes::outcome(&bytes(hex)).expect("a sweep");
            let body = made.expect("builds");
            assert_eq!(check(&body), []);
            assert_eq!(check_intersections(&body), []);
            t.elapsed().as_secs_f64()
        });
        eprintln!("{}…: {s:.1} s", &hex[..8]);
        assert!(!bars() || s < 30.0, "{}: {s} s", &hex[..8]);
    }
}

/// #918: the sweep corpus seed 143f5e74 (removed from the corpus by
/// #949) took 88 s plain release in along's self-check
/// (`general::Tracer::subdivide`, cox-worker-4). It must build sound or
/// refuse typed, under 10 s on one thread under the bars.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_sweep_143f5e74_checks_itself_quickly() {
    let _timed = timed();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let s = pool.install(|| {
        let t = std::time::Instant::now();
        let (made, _, _) =
            ryukei_testkit::along_bytes::outcome(&bytes("ffff598888888888888888888888888888"))
                .expect("a sweep");
        if let Ok(body) = made {
            assert_eq!(check(&body), []);
            assert_eq!(check_intersections(&body), []);
        }
        t.elapsed().as_secs_f64()
    });
    eprintln!("143f5e74: {s:.1} s");
    assert!(!bars() || s < 10.0, "{s} s");
}

/// #919: the sweep corpus seed 56382b47 (removed from the corpus by
/// #949) took 17-20 s plain release in `general::Face::search`
/// (cox-worker-4). As the `sweep` target reads it, a sweep and a sweep
/// along a path, each checked: sound or refused typed, under 5 s on one
/// thread under the bars.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_sweep_56382b47_searches_quickly() {
    let _timed = timed();
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let s = pool.install(|| {
        let t = std::time::Instant::now();
        let data = bytes("5b001d7a00000000000000080000fb002b");
        if let Some((body, _)) = sweep(&data) {
            assert_eq!(check(&body), []);
            for fault in check_intersections(&body) {
                assert!(matches!(fault, Fault::CannotCheck { .. }), "{fault:?}");
            }
        }
        if let Some((Ok(body), _, _)) = ryukei_testkit::along_bytes::outcome(&data) {
            assert_eq!(check(&body), []);
            for fault in check_intersections(&body) {
                assert!(matches!(fault, Fault::CannotCheck { .. }), "{fault:?}");
            }
        }
        t.elapsed().as_secs_f64()
    });
    eprintln!("56382b47: {s:.1} s");
    assert!(!bars() || s < 5.0, "{s} s");
}

/// #260's two sweep finds, whose self-intersection check ran past 600 s,
/// and the boolean whose trace's clusters did: each ends under the
/// kernel's caps, built (and sound) or refused as uncertain. What ends
/// them is the caps' units, the same on every machine; the seconds are
/// printed, and held only under the sweep target's timeout (`RUNAWAY`),
/// so a slow or loaded machine doesn't fail it. The bytes are the fuzz
/// targets' own (branch `cox/ryukei-8f-fuzz-finds-CABN934E`,
/// `fuzz/finds`), read as the targets read them. Release only: in a debug build a cap takes minutes to spend.
#[cfg_attr(debug_assertions, ignore = "release only")]
#[test]
fn runaway_finds_end_under_the_caps() {
    use ryukei::{BooleanError, Error};
    use std::time::Instant;
    for hex in RUNAWAY_SWEEPS {
        let t = Instant::now();
        let data = bytes(hex);
        if let Some((body, _)) = sweep(&data) {
            assert_eq!(check(&body), []);
        }
        if let Some((made, _, _)) = ryukei_testkit::along_bytes::outcome(&data) {
            match made {
                Ok(body) => {
                    assert_eq!(check(&body), []);
                    for f in check_intersections(&body) {
                        assert!(
                            matches!(f, ryukei::check::Fault::CannotCheck { .. }),
                            "{f:?}"
                        );
                    }
                }
                Err(e) => assert!(
                    matches!(
                        e,
                        Error::InvalidSweep(_)
                            | Error::InvalidLoft(_)
                            | Error::Degenerate
                            | Error::NonFinite
                    ),
                    "{e:?}"
                ),
            }
        }
        let s = t.elapsed().as_secs_f64();
        eprintln!("{}…: {s:.1} s", &hex[..8]);
        assert!(s < RUNAWAY, "{s} s");
    }
    // boolean/timeout-62012e0e3b836318f71aaacd91893e13589b15cc: its first
    // byte, odd, takes the rest as a general case.
    let t = Instant::now();
    let data = bytes(concat!(
        "01000000000000090a00000000ffffffffffffffffffffffffffffffffffffffffffffff",
        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
        "ffffffffffffffffffffffffffffffffffffffffffff0000000000000000000000000000",
        "000000000500000000",
    ));
    let case = ryukei_testkit::boolean_bytes::general_case(&data[1..]).expect("operands");
    match boolean(OpKey(9), case.op, &case.target, &case.tools()) {
        Ok((body, _)) => assert_eq!(check(&body), []),
        Err(e) => assert!(
            matches!(
                e,
                Error::InvalidBoolean(
                    BooleanError::Uncertain { .. }
                        | BooleanError::AtConeTip { .. }
                        | BooleanError::Unsupported { .. }
                        | BooleanError::NonManifold { .. }
                )
            ),
            "{e:?}"
        ),
    }
    let s = t.elapsed().as_secs_f64();
    eprintln!("boolean: {s:.1} s");
    assert!(s < RUNAWAY, "{s} s");
}

/// The `sheet_metal` target's slow input (cox-worker-4, plan 11.D's fuzz
/// hour: 1,225 s under the fuzzer's instrumentation at a load of 43):
/// `0x0f` and 95 bytes of `0xfa`, a flanged plate cut across two bend
/// lines. Its round trip holds; what took the time is the judge's full
/// self-intersection check of the refolded parts (about 10 s on one
/// thread in release). Under a fuzz case's watchdog it ends at the
/// deadline with nothing found, and in release the whole judge passes.
#[test]
fn the_slow_sheet_metal_input_is_bounded_and_holds() {
    let _timed = timed();
    use ryukei_testkit::sheet_metal_bytes::{case, judge, judge_within, trip};
    use std::time::{Duration, Instant};
    let mut data = vec![0x0f];
    data.extend([0xfa; 95]);
    let c = case(&data).expect("enough bytes").expect("a part");
    let r = trip(&c).expect("a round trip");
    let t = Instant::now();
    let deadline = Duration::from_millis(500);
    let within = ryukei_testkit::fuzz_case_within(deadline, |w| judge_within(&c, &r, w));
    assert_eq!(within, Ok(()));
    let s = t.elapsed().as_secs_f64();
    eprintln!("sheet_metal within {deadline:?}: {s:.1} s");
    assert!(!bars() || s < 60.0, "{s} s");
    if !cfg!(debug_assertions) {
        assert_eq!(judge(&c, &r), Ok(()));
    }
}

/// The `sweep` target's committed seed `9e6a35a6` (issue #359): a lone
/// periodic spline carried along an arc. Placing the profile cut its whole
/// period to a clamped spline whose ends meet, so the side was a tube
/// closing in no direction, which the mesher refuses (`BadDomain`). The
/// side's profile is periodic again, and the body meshes as the target
/// meshes it.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in a debug build: run it in release")]
fn a_lone_periodic_spline_carried_round_an_arc_meshes() {
    let data = [
        0x3d, 0x01, 0xff, 0x00, 0xa7, 0xe5, 0x00, 0x0e, 0, 0, 0, 0, 0, 0, 0, 0, 0x2b,
    ];
    let (body, small, along) = ryukei_testkit::along_bytes::carried(&data).expect("a body");
    assert!(along);
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
    let params = MeshParams {
        max_triangles: 20_000,
        ..MeshParams::new((small / 8.0).clamp(1e-3, 0.05), 0.5)
    };
    let m = tessellate(&body, &params).unwrap();
    assert_eq!(m.faults, []);
    assert_eq!(check_mesh(&body, &m), Ok(()));
}

/// #260's second sweep find: neighbouring legs' cone sides tangent along a
/// straight section. Neither keeps off the other's surface, and the
/// section plane was only a circle's, an ellipse's or a planar spline's;
/// the plane through the line square to their tangent plane parts them.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn neighbouring_legs_part_at_their_straight_section() {
    let data = bytes(concat!(
        "8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8caf8c8c8c8c8c8c8c8c8c8c8c8c",
        "8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c8c",
        "8c8c8c8c8c8c8c8c8c8c0a0a",
    ));
    let (made, _, _) = ryukei_testkit::along_bytes::outcome(&data).expect("a sweep");
    let body = made.expect("builds: its cone legs part at their section");
    assert_eq!(check(&body), []);
    assert_eq!(check_intersections(&body), []);
}

/// The `projection` fuzz target's finds, as `(name, bytes)`: none yet.
const PROJECTION_FINDS: &[(&str, &[u8])] = &[];

#[test]
fn projection_finds_view_and_cut_cleanly() {
    for (name, bytes) in PROJECTION_FINDS {
        eprintln!("projection find {name}");
        ryukei_testkit::projection::check_bytes(bytes);
    }
}

/// The `edit` fuzz target's first find (plan 13.D,
/// `timeout-1a4a7c7895f1c268a0bd659fc316719704850480`): an offset with
/// `Topology::Change` and `Blends::Rebuild` of a face of a 16-face body.
/// The re-trim's third rung grew its region onto a spline face, whose
/// working sheet fitted its sides on a free meter for 26 s: cancelled at
/// 20 s, it answered at 42 s, and under the fuzzer's instrumentation past
/// libFuzzer's 600 s. Its sides now charge the re-trim's meter and stop
/// at its cancel: cancelled 5 s in, it answers within 5 s more (at once
/// on cox-worker-4, an AMD Opteron 6380; uncancelled it refused
/// `Uncertain` after about 200 s there, #647). Since plan 16.C's carry
/// cap the spline face is no longer carried far, and the case refuses
/// before the cancel (3.4 s on cox-worker-2, an AMD Ryzen 7 9700X), so
/// either answer is taken within the bound. Release only.
///
/// The case is built and edited in a rayon pool of its own: on the global
/// pool, a worker waiting on one of its joins steals another test's tasks
/// (this file's `a_general_boolean_with_thousands_of_singular_leaves`) and
/// runs them to the end, so the cancel waited for that boolean: 52 s on full.yml's
/// macOS, Windows and ARM runners, and 254 s beside it on two threads on
/// cox-worker-1 (Intel Xeon E5-2650). The edit itself stops at its cancel
/// whenever it comes (15 to 180 s in, within 0.2 s there).
#[cfg_attr(debug_assertions, ignore = "release only")]
#[test]
fn a_cancel_stops_an_edits_working_sheets() {
    use ryukei::work::Work;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    let data = bytes(concat!(
        "213f3f3f3f3f3f3f3f3f3f3f3f3f91919191919191919191919191919191919191919191",
        "9191919191913f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f13131313131313131313131313",
        "131313131313131313131313131313131313131313131313131313131313131313131313",
        "13131313133f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f",
    ));
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(2)
        .build()
        .expect("a pool");
    let case = pool
        .install(|| ryukei_testkit::edit_bytes::edit_case(&data))
        .expect("an edit");
    let flag = AtomicBool::new(false);
    let start = Instant::now();
    let (r, stopped) = std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_secs(5));
            flag.store(true, Ordering::Relaxed);
        });
        let r = pool.install(|| {
            ryukei_testkit::edit_bytes::run(
                &case,
                OpKey(0xed1),
                &Work::unlimited().with_cancel(&flag),
            )
        });
        (r, start.elapsed())
    });
    // Since plan 16.C's carry cap it answers before the cancel (3.4 s on
    // cox-worker-2); either way it stops within the bound below. The
    // cancel itself is held by ryustep's `a_cancel_stops_deleting_ftc_10s_blends`.
    assert!(
        matches!(
            r,
            Err(ryukei::Error::Cancelled | ryukei::Error::InvalidTweak(_)) | Ok(_)
        ),
        "{:?}",
        r.map(|_| ())
    );
    assert!(
        stopped < Duration::from_secs(10),
        "stopped after {stopped:?}"
    );
}

/// The `edit` fuzz target's first find (#647): an offset with
/// `Topology::Change` and `Blends::Rebuild` on a 16-face body, uncancelled,
/// answers on one thread: a typed refusal, under 60 s on the bar machine
/// with `RYUKEI_BARS=1` (3.4 s on cox-worker-2 with plan 16.C's carry
/// cap, 26.7 s before it; about 200 s on cox-worker-4, an AMD Opteron
/// 6380). Release only.
#[cfg_attr(debug_assertions, ignore = "release only")]
#[test]
fn the_edit_targets_first_find_answers() {
    let _t = timed();
    let data = bytes(concat!(
        "213f3f3f3f3f3f3f3f3f3f3f3f3f91919191919191919191919191919191919191919191",
        "9191919191913f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f13131313131313131313131313",
        "131313131313131313131313131313131313131313131313131313131313131313131313",
        "13131313133f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f3f",
    ));
    let one = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let case = one
        .install(|| ryukei_testkit::edit_bytes::edit_case(&data))
        .expect("an edit");
    let w = ryukei::work::Work::unlimited();
    let start = std::time::Instant::now();
    let r = one.install(|| ryukei_testkit::edit_bytes::run(&case, OpKey(0xed1), &w));
    let s = start.elapsed().as_secs_f64();
    println!(
        "#647: {:?} in {s:.1} s, {} units",
        r.as_ref().map(|_| ()),
        w.spent()
    );
    assert!(
        matches!(r, Ok(_) | Err(ryukei::Error::InvalidTweak(_))),
        "{:?}",
        r.map(|_| ())
    );
    if bars() {
        assert!(s < 60.0, "{s} s");
    }
}

/// #746's unit: an outward shell past its body's curvature, refused in
/// about 6 s in release (cox-worker-5) but run for 418 s in the fuzz
/// build, where it overran `FUZZ_DEADLINE` by about 23 s. Its 1 GB in the
/// fuzz build is ASan's quarantine (41 MB without the sanitizer, 199 MB
/// with a 16 MB quarantine: plan 17.B, cox-worker-4); the offset target
/// runs with `ASAN_OPTIONS=quarantine_size_mb=64`.
const UNIT_746: &str = concat!(
    "f3b128d721a9a85c56e881a85cd6aefe355eed202bdeedcc2fdc9bd1650f3e20198ec973",
    "b33676957d0019ec672007899dfd4376df07b682b06fdf0c4410fb997f165218d3eb164370b5",
);

/// When #746's cancel is set, in seconds: the point plan 17.B's Task 14
/// found slowest to stop (0.010 s after it, cox-worker-4, release; every
/// cancel from 0.5 to 8 s stopped within 0.01 s).
const CANCEL_AT: f64 = 2.0;

/// #746's unit run under a cancel at `at` seconds: what it returned and
/// how long it took.
fn unit_746_cancelled_at(at: f64) -> (Result<(), Error>, f64) {
    let data = bytes(UNIT_746);
    let (&first, rest) = data.split_first().unwrap();
    assert!(first >= 0xf0);
    let case = offset_case_past(rest).unwrap();
    let start = std::time::Instant::now();
    let deadline = std::time::Duration::from_secs_f64(at);
    let r = ryukei_testkit::fuzz_case_within(deadline, |work| match &case.op {
        Op::Offset(spec) => work
            .run(|w| offset_body_with(OpKey(0x0f5), &case.body, spec, w))
            .map(|_| ()),
        Op::Shell(spec) => work
            .run(|w| shell_with(OpKey(0x5e1), &case.body, spec, w))
            .map(|_| ()),
    });
    (r, start.elapsed().as_secs_f64())
}

/// #746: cancelled at its slowest stage, the unit stops within 0.1 s
/// with `RYUKEI_BARS=1` on the bar machine, a second otherwise.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn offset_past_curvature_stops_soon_after_its_cancel() {
    let _t = timed();
    let (r, secs) = unit_746_cancelled_at(CANCEL_AT);
    eprintln!("#746: {r:?} in {secs:.3} s, the cancel at {CANCEL_AT} s");
    assert!(
        matches!(
            r,
            Err(Error::Cancelled | Error::InvalidOffset(_) | Error::BudgetExceeded { .. })
        ),
        "{r:?}"
    );
    let latency = (secs - CANCEL_AT).max(0.0);
    let bar = if bars() { 0.1 } else { 1.0 };
    assert!(latency <= bar, "stopped {latency:.3} s after its cancel");
}

/// The nearest of an `(n + 1) × (n + 1)` grid of samples of `s` to `p`.
fn sampled(s: &NurbsSurface, p: Point3, n: u32) -> f64 {
    let [[u0, u1], [v0, v1]] = s.domain();
    let mut best = f64::INFINITY;
    for i in 0..=n {
        for j in 0..=n {
            let u = u0 + (u1 - u0) * f64::from(i) / f64::from(n);
            let v = v0 + (v1 - v0) * f64::from(j) / f64::from(n);
            best = best.min(s.point(u, v).distance(p));
        }
    }
    best
}

/// The `nurbs` target's surface for both finds: degree 1 along `u` and 2
/// along `v`, both over `[3, 5]`, one patch; control points row-major.
fn patch(points: [Point3; 6], weights: [f64; 6]) -> NurbsSurface {
    let ku = KnotVector::clamped(1, &[3.0, 5.0], &[2, 2]).unwrap();
    let kv = KnotVector::clamped(2, &[3.0, 5.0], &[3, 3]).unwrap();
    NurbsSurface::new([ku, kv], points.to_vec(), Some(weights.to_vec())).unwrap()
}

/// What the target asserts (the foot is a point of the surface, beaten by
/// none of its 9 × 9 samples), the same against a 401 × 401 grid, and the
/// true foot's parameters, which a dense sample found.
fn projects_to(s: &NurbsSurface, p: Point3, param: (f64, f64)) {
    let eps = ryukei::tol::LINEAR_RESOLUTION;
    let foot = s.project(p);
    assert_eq!(s.point(foot.param.0, foot.param.1), foot.point);
    assert!(foot.distance <= sampled(s, p, 8) + eps, "{foot:?}");
    assert!(foot.distance <= sampled(s, p, 400) + eps, "{foot:?}");
    assert!(
        (foot.param.0 - param.0).abs() < 1e-3 && (foot.param.1 - param.1).abs() < 1e-3,
        "{foot:?}"
    );
}

/// The `nurbs` target's find of 2026-11-04 (`crash-5d33ef6d…`): a patch
/// 5 cm across seen from a kilometre away. The nearest point lies inside
/// the edge `v = 5`, a linear rational segment with weights 5 and 0.05,
/// whose light end's coefficient fell under the curve search's one zero
/// threshold, so the edge's end `(5, 5)` stood for it, 5.3e-7 farther.
#[test]
fn a_far_point_and_an_edge_crushed_by_its_weights() {
    let q = Point3::new(6.0, 6.0, 6.0);
    let s = patch(
        [
            q,
            q,
            Point3::new(6.0, 6.0, 5.952941176470588),
            q,
            q,
            Point3::new(5.952941176470588, 6.0, 6.0),
        ],
        [5.0, 0.9429411764705884, 5.0, 5.0, 5.0, 0.05],
    );
    projects_to(&s, Point3::new(-600.0, -600.0, -600.0), (4.9802, 5.0));
}

/// The `nurbs` target's find of 2026-11-06 (`crash-1263609a…`): each row
/// is a parabola whose ends coincide, so the patch is a triangle folded
/// back on itself along `v = 4`, and the nearest point is an ordinary
/// minimum on that fold, the patch's first split line. The search found
/// only the edge `u = 5`'s foot, 0.0138 farther.
#[test]
fn a_minimum_on_a_fold_along_the_first_split() {
    let q = Point3::new(6.0, 6.0, 6.0);
    let s = patch(
        [
            q,
            Point3::new(6.0, 5.905882352941177, 6.0),
            q,
            q,
            Point3::new(-3.835294117647059, -6.0, -5.576470588235294),
            q,
        ],
        [5.0; 6],
    );
    projects_to(&s, Point3::new(6.0, -3.835294117647059, 6.0), (4.2514, 4.0));
}

/// #907: the `nurbs` target's find of 2026-11-15 (run 43751287168,
/// `crash-a6856677…`). A grid sample lies at the query point itself, but
/// the search answered a foot 1.23e-8 away at `(4.99936, 3.00001)`,
/// beside the domain's corner, where the patch is crushed and Newton's
/// steps stopped a resolution short.
#[test]
fn a_point_on_a_crushed_corner() {
    let Some(Case::Surface(s, p)) = nurbs_bytes::case(&bytes(concat!(
        "ffff012000ffffffffff3ddfff26ffffffffff241dffffffffffffffffffffd9d9d9d9d9d9",
        "57555555a35555550578d9d9d9d9d9d9d9d9d9d9ffffdad1",
    ))) else {
        panic!("a surface");
    };
    let eps = ryukei::tol::LINEAR_RESOLUTION;
    let foot = s.project(p);
    assert_eq!(s.point(foot.param.0, foot.param.1), foot.point);
    assert!(foot.distance <= sampled(&s, p, 8) + eps, "{foot:?}");
    assert!(foot.distance <= sampled(&s, p, 400) + eps, "{foot:?}");
}

/// The `edit` target's find of 2026-11-11 (run 42952227583,
/// `crash-7c8b16c0…`): a delete on a blended body whose re-trim resolved
/// to a body with an inward region, which `repair::resolve`'s debug
/// assertion caught ("a resolved body is invalid: [NotOutward { region:
/// RegionId(1) }]"). Since 16.C (#745) `resolve` leaves an inside-out
/// result to its caller and the re-trim refuses it as `FaceCollapses`.
/// The edit answers: a typed refusal, or a body that checks.
#[test]
fn the_edit_targets_inward_region_find_answers() {
    let data = bytes("000b000b000b000b00000b000b40000b000b000000");
    let case = ryukei_testkit::edit_bytes::edit_case(&data).expect("an edit");
    let w = ryukei::work::Work::unlimited();
    let start = std::time::Instant::now();
    let r = ryukei_testkit::edit_bytes::run(&case, OpKey(0xed1), &w);
    println!(
        "edit 2026-11-11: {:?} in {:.1} s",
        r.as_ref().map(|_| ()),
        start.elapsed().as_secs_f64()
    );
    match r {
        Ok((body, _)) => assert_eq!(check(&body), []),
        Err(Error::InvalidTweak(_)) => {}
        Err(e) => panic!("unexpected {e:?}"),
    }
}

/// What a fuzz case ended as, for the tables below.
fn ended(refused: Option<&Error>, built: bool) -> &'static str {
    use ryukei::Error as E;
    match (refused, built) {
        (None, true) => "built",
        (None, false) => "no case",
        (Some(E::InvalidHeal(_)), _) => "heal",
        (Some(E::InvalidRepair(_)), _) => "repair",
        (Some(E::InvalidBoolean(_)), _) => "boolean",
        (Some(E::InvalidBlend(_)), _) => "blend",
        (Some(E::BudgetExceeded { .. }), _) => "budget",
        (Some(E::Cancelled), _) => "cancelled",
        (Some(_), _) => "other",
    }
}

/// The `self_union` target's out-of-memory units: #832 (`840a`), its
/// comment's 1,151 s input (`f52b`), the nightly OOMs of 2026-11-14
/// (`ac0a25`, `9e`, `c6310a2b`) and #884's runaway (`ff`). Each first
/// byte has its top bit set, so each case holds the flat-span twin's
/// spline prism among primitives. Under ASan each passed 2 GB (`ff` ran
/// 1,129 s); in release at 3fafe85e each builds a sound body in 19 to
/// 31 s (`840a` refused with `FacesOverlap` in 2.6 s when #832 was filed),
/// under the fuzz case's budget, well inside the target's timeout (plan
/// 30.C, measured on cox-worker-4 at a load of 10 to 12).
const SELF_UNION_OOMS: [(&str, &str); 6] = [
    ("840a", "built"),
    ("f52b", "built"),
    ("ac0a25", "built"),
    ("9e", "built"),
    ("c6310a2b", "built"),
    ("ff", "built"),
];

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn self_unions_that_ran_out_of_memory_end_typed() {
    let _timed = timed();
    for (hex, want) in SELF_UNION_OOMS {
        let t = std::time::Instant::now();
        let out = self_union_run(&bytes(hex));
        let s = t.elapsed().as_secs_f64();
        let got = match &out {
            SelfUnionRun::NoCase => ended(None, false),
            SelfUnionRun::Refused(e) => ended(Some(e), false),
            SelfUnionRun::Built => ended(None, true),
        };
        eprintln!("{hex}: {out:?} ({got}) in {s:.1} s");
        assert_eq!(got, want, "{hex}");
        assert!(s < RUNAWAY, "{hex}: {s} s");
    }
}

/// The `tolerant` target's out-of-memory unit of 2026-11-14 (dispatch
/// 43587881903, `oom-7b0210a2…`): an even first byte, so a tolerant
/// boolean. Under ASan it passed 2 GB; in release it refuses as
/// non-manifold in under a second.
const TOLERANT_OOM: (&str, &str) = (
    "0a27626666303030303931346238323033612c626666303030303931346238323033612c626666303030303931346238323033610a05ff1f",
    "boolean",
);

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_tolerant_boolean_that_ran_out_of_memory_ends_typed() {
    let _timed = timed();
    let (hex, want) = TOLERANT_OOM;
    let t = std::time::Instant::now();
    let out = tolerant_right(hex);
    let s = t.elapsed().as_secs_f64();
    let got = match &out {
        TolerantRun::NoCase => ended(None, false),
        TolerantRun::Refused(e) => ended(Some(e), false),
        TolerantRun::Built => ended(None, true),
    };
    eprintln!("{}…: {out:?} ({got}) in {s:.1} s", &hex[..8]);
    assert_eq!(got, want);
    assert!(s < RUNAWAY, "{s} s");
}

/// The `tolerant` target's out-of-memory unit in 30.D's third branch
/// dispatch (run 44041318442, `oom-cc5efaca…`, 4,106 MB against its
/// 4,096 MB limit under ASan): a tolerant boolean (first byte `0xfe`,
/// even). In release it builds in 0.1 s at 10 MB: the session's RSS was
/// ASan's (`kernel-work.md`, Fuzzing memory). It must refuse typed or
/// build a sound body, in bounded time.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_tolerant_boolean_of_the_third_dispatch_ends() {
    let _timed = timed();
    let hex = concat!(
        "fefefe0a17171717171717171717171717171717171717171717171717171717",
        "171717171717171717c6171717171717171717171717171717",
    );
    let t = std::time::Instant::now();
    let out = tolerant_right(hex);
    let s = t.elapsed().as_secs_f64();
    eprintln!("{}…: {out:?} in {s:.1} s", &hex[..8]);
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
    assert!(s < RUNAWAY, "{s} s");
}

/// #890: the `tolerant` target's find of 2026-11-14 (run 43551143856,
/// `crash-d32c30b9…`): a tolerant boolean (first byte `0x1a`, even)
/// whose result had face 0's domain bad (`BadDomain`). It must refuse
/// typed or build a sound body.
#[test]
fn a_tolerant_boolean_whose_face_lost_its_domain() {
    let out = tolerant_right(concat!(
        "1a4949ebebebebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb",
        "ebebebebebebebebebebebebebebebff05ebebebebebebebebebebebebeb",
    ));
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// #1029: the `tolerant` target's find of 2026-11-20 (run 44655303525,
/// at 9f3d30420): an intersect with a tolerance move of 1e-5, of a
/// three-face target and two six-face tools. The result passed `check`
/// and the self-intersection check but meshed with face 2's domain bad
/// (`BadDomain`). It must refuse typed or build a sound body that meshes.
#[test]
fn a_tolerant_intersect_whose_face_meshed_with_a_bad_domain() {
    let out =
        tolerant_right("3a35376362326432396238343735613938616463376163613262373732663935332505");
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// #909: the `tolerant` target's find of 2026-11-15 (run 43751287168,
/// `crash-a723a281…`), a mutation of #890's input: the same
/// torus and cone, with other tolerant directions. The result's faces 0
/// and 1 overlapped (`check_intersections`: `FacesOverlap`). It must
/// refuse typed or build a sound body.
#[test]
fn a_tolerant_cone_on_a_torus_whose_faces_overlapped() {
    let out = tolerant_right(concat!(
        "1a4949ebebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb",
        "ebebebebebebebebebebebebebebebebebffffffffffdfffffffebebebebebeb",
    ));
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// The `tolerant` target's find in 30.D's second branch dispatch (run
/// 43941742240, `crash-78d2ac85…`): a block less a sphere on its corner,
/// tolerant by 1e-7. A meridian edge of the sphere runs into a vertex
/// 1.03e-7 off its pole, within the vertex's 1.55e-7 tolerance; the
/// sphere face asked for boundary samples ever nearer the pole, round
/// after round, and ended `BoundaryNotResolved`. A face still asking after
/// the last round now takes the mesher's second try (the vertex on the
/// pole), with a few rounds more.
#[test]
fn a_tolerant_vertex_beside_a_pole_meshes() {
    let out = tolerant_right(
        "f8f8f8d8f8f8f8f8f8f8f8f8f8f8f8f8f8f8f825f8f8f8f8f8f8f8f8f8f8f8f8f8f8f80a303d",
    );
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// #905: the `tolerant` target's finds in 30.C's hour-long sessions
/// (`crash-269db946…` minimised to 38 bytes, and `crash-fa0042c1…`).
/// Tolerant unions of a block and a sphere of radius 0.75 on one of its
/// corners: the exact boolean meshes watertight, but the tolerant one's
/// mesh had a non-manifold edge and two open ones where the sphere's
/// three arcs meet the block's faces at tolerant vertices. It must refuse
/// typed or build a sound body that meshes watertight.
#[test]
fn tolerant_unions_whose_meshes_opened() {
    for hex in [
        "2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a282a2a2a2a2a2a2a2a2a2a2a2a282a2a28",
        "363636363636363636363636363636363636363636363636363636363636363636f6cf79cfc7",
        // #904: the nightly's crash-903ba247 (run 43672013789), the same
        // family.
        "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5afa2c0a",
    ] {
        let out = tolerant_right(hex);
        assert!(!matches!(out, TolerantRun::NoCase), "{hex}: {out:?}");
    }
}

/// #1031's find of 2026-11-22 without its tolerances: a torus less a
/// cone whose rim lies all along the torus's inner equator, and a block
/// with a corner on that rim. The rim was left as an edge with the torus
/// face on both sides, in a loop of its own and in the loop round the
/// block's cut, pinched at the corner, and the face meshed `BadDomain`.
#[test]
fn a_cone_rim_along_a_torus_equator_is_merged_away() {
    boolean_sound(concat!(
        "ebebebebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb",
        "ebebebebebebebebebebebebebebebffffffffffdf2cffffffebebebebebeb",
    ));
}

/// #1031: the `tolerant` target's find of 2026-11-22 (run 44980312155,
/// `crash-26669866…`), a mutation of #909's torus and cone: the result
/// meshed with face 0's domain bad (`BadDomain`). It must refuse typed or
/// build a sound body that meshes.
#[test]
fn a_tolerant_cone_on_a_torus_whose_face_meshed_with_a_bad_domain() {
    let out = tolerant_right(concat!(
        "1a4949ebebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb",
        "ebebebebebebebebebebebebebebebebebffffffffffdf2cffffffebebebebebeb",
    ));
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// #1031: the find of 2026-11-29 (run 46102497959, `crash-18b72c17…`), a
/// mutation of #1029's intersect: face 2's domain bad when meshed
/// (`BadDomain`).
#[test]
fn a_tolerant_intersect_mutant_whose_face_meshed_with_a_bad_domain() {
    let out =
        tolerant_right("1a35376362326432396238343735613938616463376163613262373732663935330549");
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// #1031: the find of 2026-11-30 (run 46346969105, `crash-214c0492…`),
/// another of #909's mutants: the result's faces 1 and 2 crossed
/// (`check_intersections`: `FacesCross`).
#[test]
fn a_tolerant_cone_on_a_torus_whose_faces_crossed() {
    let out = tolerant_right(concat!(
        "1a4949ebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb6b",
        "ebebebebebebebebebebebebebebebebebffffffffffdfffffffebebebebebeb",
    ));
    assert!(!matches!(out, TolerantRun::NoCase), "{out:?}");
}

/// The `offset` target's first find on bodies with poles (plan 29.B,
/// `crash-2e3008ba531902e829853d44bad809bf9739308b`): a spline dome of
/// radius 0.5 shrunk by 0.45 is empty, but tracing its rim on the offset
/// ran off to `v = −7e83`, past the pole's row, where the base has no
/// normal, and `Offset::jets_at` panicked. A point past a pole's row is
/// read on the row.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_dome_shrunk_nearly_to_its_centre_is_empty() {
    let data = bytes(
        "f4f45c1f3df5f4e606de259b623328caf77e5489f40fef4acae18b081705341388bff8356b59597af014",
    );
    let (&first, rest) = data.split_first().unwrap();
    assert!(first >= 0xf0);
    let case = offset_case_past(rest).unwrap();
    let Op::Offset(spec) = &case.op else {
        panic!("an offset")
    };
    let r = offset_body_with(
        OpKey(0x0f5),
        &case.body,
        spec,
        &ryukei::work::Work::unlimited(),
    );
    assert!(
        matches!(r, Err(Error::InvalidOffset(ryukei::OffsetError::Empty))),
        "{:?}",
        r.map(|_| ())
    );
}

/// #1767: the `tolerant` target's find in fuzz.yml run 50252032024
/// (`crash-7d7d0f21…`): a subtract of a torus by two tools, tolerant by
/// 1e-6. Face 0 of both the exact and the tolerant result is a torus band
/// closed along its own arcs on `v = π`, which the mesher seamed in the
/// band's middle: both fins of those arcs fell on one line and the
/// triangles beside it were marked inside and outside (`BadDomain`). It
/// must build a sound body that meshes.
#[test]
fn a_tolerant_subtract_whose_torus_band_closed_along_its_own_arcs() {
    let out = tolerant_right(concat!(
        "1a4949ebebebebebebebebebebebebebebebebebebebebebebebebebebebebebebeb",
        "ffffebebebebebebebebebebebebebebebebff0000043eebebebebebebebebebeb",
    ));
    assert!(matches!(out, TolerantRun::Built), "{out:?}");
}
