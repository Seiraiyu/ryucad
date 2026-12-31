//! Thin regions (ryucad 36, design 1230, #1293): faces of one body that
//! don't touch yet lie closer than a threshold, found and told apart.

use ryukei::boolean::{BooleanOp, Tool, ToolKey, boolean};
use ryukei::geom::{Rigid, Vector3};
use ryukei::measure::{ThinKind, ThinOptions, Value, thin};
use ryukei::name::OpKey;
use ryukei::primitive;
use ryukei::topo::Body;
use ryukei_testkit::right::volume;

const MM: f64 = 1e-3;
const UM: f64 = 1e-6;

fn at(x: f64, y: f64, z: f64) -> Rigid {
    Rigid::translation(Vector3::new(x, y, z))
}

fn run(op: BooleanOp, target: &Body, tools: &[(&Body, Rigid)]) -> Body {
    let tools: Vec<Tool> = tools
        .iter()
        .enumerate()
        .map(|(i, (b, place))| Tool {
            key: ToolKey(i as u128 + 1),
            body: b,
            place: *place,
        })
        .collect();
    boolean(OpKey(100), op, target, &tools).unwrap().0
}

/// Asserts a body's volume, so that finding nothing thin says something.
fn holds(b: &Body, right: f64) {
    let got = volume(b);
    assert!(
        (got - right).abs() <= 1e-9 * right,
        "{got:e}, not {right:e}"
    );
}

/// The plate #1293 found: 20 × 20 × 6 mm, a ⌀6 mm bore cut up from
/// below and stopping `skin` short of the top.
fn skinned(skin: f64) -> Body {
    let plate = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), 3.0 * MM, 7.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let top = 6.0 * MM - skin;
    run(
        BooleanOp::Subtract,
        &plate,
        &[(&bore, at(10.0 * MM, 10.0 * MM, top - 7.0 * MM))],
    )
}

fn ten_um() -> ThinOptions {
    ThinOptions {
        threshold: 10.0 * UM,
    }
}

#[test]
fn a_skin_three_microns_thick_is_a_wall_found_exactly() {
    let r = thin(&skinned(3.0 * UM), &ten_um()).unwrap();
    assert!(r.unchecked.is_empty(), "{r:?}");
    assert_eq!(r.thin.len(), 1, "{r:?}");
    let t = r.thin[0];
    assert_eq!(t.kind, ThinKind::Wall);
    assert!(t.distance.holds(3.0 * UM, 1e-12), "{:?}", t.distance);
    assert!(matches!(t.distance, Value::Exact(_)), "{:?}", t.distance);
}

#[test]
fn a_clean_through_bore_and_a_millimetre_skin_are_not_thin() {
    // The bore through the top (no skin), and one stopping 1 mm short.
    for skin in [-0.5 * MM, 1.0 * MM] {
        let b = skinned(skin);
        let deep = (6.0 * MM - skin).min(6.0 * MM);
        let bore = core::f64::consts::PI * 9.0 * MM * MM * deep;
        holds(&b, 20.0 * MM * 20.0 * MM * 6.0 * MM - bore);
        let r = thin(&b, &ten_um()).unwrap();
        assert!(r.thin.is_empty() && r.unchecked.is_empty(), "{skin}: {r:?}");
    }
    // A threshold of zero finds nothing, even the skin.
    let none = thin(&skinned(3.0 * UM), &ThinOptions { threshold: 0.0 }).unwrap();
    assert!(none.thin.is_empty());
}

#[test]
fn a_cut_three_microns_short_of_the_far_side_is_a_wall() {
    // The bore cut down from above the top, stopping 3 µm over the floor.
    let plate = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), 3.0 * MM, 10.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let b = run(
        BooleanOp::Subtract,
        &plate,
        &[(&bore, at(10.0 * MM, 10.0 * MM, 3.0 * UM))],
    );
    let r = thin(&b, &ten_um()).unwrap();
    assert_eq!(r.thin.len(), 1, "{r:?}");
    assert_eq!(r.thin[0].kind, ThinKind::Wall);
    assert!(r.thin[0].distance.holds(3.0 * UM, 1e-12));
}

#[test]
fn a_slot_three_microns_wide_is_a_gap() {
    let plate = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    // A slit 3 µm wide, 4 mm deep, right across the plate in y.
    let slit = primitive::block(OpKey(2), 3.0 * UM, 30.0 * MM, 5.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let b = run(
        BooleanOp::Subtract,
        &plate,
        &[(&slit, at(10.0 * MM, -5.0 * MM, 2.0 * MM))],
    );
    let r = thin(&b, &ten_um()).unwrap();
    let gaps: Vec<_> = r.thin.iter().filter(|t| t.kind == ThinKind::Gap).collect();
    assert_eq!(gaps.len(), 1, "{r:?}");
    assert!(gaps[0].distance.holds(3.0 * UM, 1e-12));
}

#[test]
fn a_join_seated_three_microns_low_is_a_narrow_step() {
    let a = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    // Beside it, 10 mm wide in y, its top 3 µm under a's.
    let b = primitive::block(
        OpKey(2),
        10.0 * MM,
        10.0 * MM,
        6.0 * MM - 3.0 * UM,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let joined = run(BooleanOp::Unite, &a, &[(&b, at(20.0 * MM, 5.0 * MM, 0.0))]);
    let r = thin(&joined, &ten_um()).unwrap();
    assert!(!r.thin.is_empty(), "{r:?}");
    assert!(r.thin.iter().any(|t| t.kind == ThinKind::Narrow), "{r:?}");
    for t in &r.thin {
        assert!(
            t.distance.value() <= 3.0 * UM + t.distance.bound() + 1e-12,
            "{t:?}"
        );
    }
}

/// A plate with a ⌀`2r` bore whose wall comes within `gap` of the plate's
/// x = 0 side.
fn bored_near_the_side(r: f64, gap: f64) -> Body {
    let plate = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), r, 10.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    run(
        BooleanOp::Subtract,
        &plate,
        &[(&bore, at(r + gap, 10.0 * MM, -2.0 * MM))],
    )
}

/// A tube 10 mm long: outer radius 5 mm, a coaxial bore leaving `wall`.
fn tube(wall: f64) -> Body {
    let outer = primitive::cylinder(OpKey(1), 5.0 * MM, 10.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), 5.0 * MM - wall, 14.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    run(
        BooleanOp::Subtract,
        &outer,
        &[(&bore, at(0.0, 0.0, -2.0 * MM))],
    )
}

#[test]
fn a_bore_five_microns_from_the_side_is_a_wall_by_the_mesh() {
    let r = thin(&bored_near_the_side(4.0 * MM, 5.0 * UM), &ten_um()).unwrap();
    assert_eq!(r.thin.len(), 1, "{r:?}");
    let t = r.thin[0];
    assert_eq!(t.kind, ThinKind::Wall);
    assert!(t.distance.holds(5.0 * UM, 0.0), "{:?}", t.distance);
    assert!(t.distance.bound() <= 2.5 * UM, "{:?}", t.distance);
}

#[test]
fn a_tube_five_microns_thick_is_a_wall_by_the_mesh() {
    let r = thin(&tube(5.0 * UM), &ten_um()).unwrap();
    assert_eq!(r.thin.len(), 1, "{r:?}");
    assert_eq!(r.thin[0].kind, ThinKind::Wall);
    assert!(
        r.thin[0].distance.holds(5.0 * UM, 0.0),
        "{:?}",
        r.thin[0].distance
    );
}

#[test]
fn a_tube_a_millimetre_thick_clears_in_one_round() {
    // Its two walls' boxes overlap, so the pair is a candidate. The one
    // mesh of the body clears it unmeasured: 1,396 work units, where
    // measuring it took 3,081 with the cut-off and 19,617 without
    // (cox-worker-3).
    let w = ryukei::work::Work::unlimited().with_budget(2_000);
    let b = tube(1.0 * MM);
    holds(
        &b,
        core::f64::consts::PI * (25.0 - 16.0) * MM * MM * 10.0 * MM,
    );
    let r = ryukei::measure::thin_with(&b, &ten_um(), &w).unwrap();
    assert!(r.thin.is_empty() && r.unchecked.is_empty(), "{r:?}");
}

#[test]
fn thin_gives_the_same_bits_on_one_thread_and_four() {
    let bodies = [
        skinned(3.0 * UM),
        bored_near_the_side(4.0 * MM, 5.0 * UM),
        tube(5.0 * UM),
        tube(1.0 * MM),
    ];
    let work = || {
        bodies
            .iter()
            .map(|b| thin(b, &ten_um()).unwrap())
            .collect::<Vec<_>>()
    };
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    assert_eq!(pool(1).install(work), pool(4).install(work));
}

#[test]
fn a_cancel_stops_thin() {
    let flag = std::sync::atomic::AtomicBool::new(true);
    let w = ryukei::work::Work::unlimited().with_cancel(&flag);
    let e = ryukei::measure::thin_with(&tube(5.0 * UM), &ten_um(), &w).unwrap_err();
    assert!(matches!(e, ryukei::Error::Cancelled), "{e:?}");
}

/// #1494: faces whose tolerances are wider than the gap between them
/// can't be certified clear of the threshold (the lower bound stays at
/// zero). A pair measured at or past the threshold is unchecked, never
/// thin; one measured under it is still thin.
#[test]
fn tolerances_wider_than_the_gap_leave_a_far_pair_unchecked_not_thin() {
    let x = Vector3::new(1.0, 0.0, 0.0);
    // A bore's wall beside the plate's side: a cylinder and a plane, which
    // only the mesh measures (planes alone have a closed form).
    let wide = |gap: f64| {
        let body = bored_near_the_side(4.0 * MM, gap);
        ryukei_testkit::tolerant_bytes::tolerant_with(OpKey(9), &body, 3e-5, |_| x, |_| x).unwrap()
    };
    let far = thin(&wide(50.0 * UM), &ten_um()).unwrap();
    assert!(
        far.thin.iter().all(|t| t.distance.value() < 10.0 * UM),
        "a pair measured at or past 10 µm is thin: {far:?}"
    );
    assert!(!far.unchecked.is_empty(), "{far:?}");
    let near = thin(&wide(3.0 * UM), &ten_um()).unwrap();
    assert!(
        near.thin.iter().any(|t| t.distance.value() < 10.0 * UM),
        "{near:?}"
    );
}

/// A plate with a row of `n` ⌀2 mm bores, each wall `gap` from the next.
fn bores_in_a_row(n: usize, gap: f64) -> Body {
    let plate = primitive::block(
        OpKey(1),
        4.0 * MM + n as f64 * 2.1 * MM,
        20.0 * MM,
        6.0 * MM,
        &Rigid::IDENTITY,
    )
    .unwrap()
    .0;
    let bore = primitive::cylinder(OpKey(2), 1.0 * MM, 10.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let tools: Vec<(&Body, Rigid)> = (0..n)
        .map(|i| {
            (
                &bore,
                at(3.0 * MM + i as f64 * (2.0 * MM + gap), 10.0 * MM, -2.0 * MM),
            )
        })
        .collect();
    run(BooleanOp::Subtract, &plate, &tools)
}

/// #1496: a pass past its cap stops, the pairs left unmeasured once its
/// chunks have spent it: on a row of 12 bores (11 thin pairs) measured
/// two pairs at a time under a quarter of the whole pass's work, it
/// spends under half of it, leaves at least half its pairs unchecked and
/// says it was capped; the same bits on one thread and four.
#[test]
fn a_capped_pass_stops_within_its_cap() {
    use ryukei::measure::{thin_with, thin_with_cap};
    use ryukei::work::Work;
    let x = Vector3::new(1.0, 0.0, 0.0);
    // Tolerances wider than the walls: every pair goes to the mesh.
    let body = ryukei_testkit::tolerant_bytes::tolerant_with(
        OpKey(9),
        &bores_in_a_row(12, 5.0 * UM),
        3e-5,
        |_| x,
        |_| x,
    )
    .unwrap();
    let free = Work::unlimited();
    let whole = thin_with(&body, &ten_um(), &free).unwrap();
    assert!(!whole.capped, "{whole:?}");
    assert_eq!(whole.thin.len(), 11, "{whole:?}");
    let all = free.spent();
    let cap = all / 4;
    let run = || {
        let w = Work::unlimited();
        let r = thin_with_cap(&body, &ten_um(), &w, cap, 2).unwrap();
        (r, w.spent())
    };
    let (r, spent) = run();
    assert!(r.capped, "{r:?}");
    assert!(r.skipped.len() >= 5, "{r:?}");
    assert!(
        spent < all / 2,
        "spent {spent} under a cap of {cap} ({all} uncapped)"
    );
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    assert_eq!(pool(1).install(run), pool(4).install(run));
}

/// The index, in `seamed(body)`, of the edge whose midpoint is nearest `p`.
fn edge_at(body: &Body, p: ryukei::geom::Point3) -> usize {
    let s = ryukei::heal::seamed(body, 1e-7).unwrap();
    (0..s.edges.len())
        .min_by(|&i, &j| {
            let mid = |k: usize| {
                let e = &s.edges[k];
                s.curves[e.curve].point(0.5 * (e.interval[0] + e.interval[1]))
            };
            mid(i).distance(p).total_cmp(&mid(j).distance(p))
        })
        .unwrap()
}

/// A plate with two ⌀2 mm bores, their walls `gap` apart on a diagonal,
/// so their boxes overlap: bore A at (8, 8) mm, bore B down and left.
fn bores_on_a_diagonal(gap: f64) -> Body {
    let plate = primitive::block(OpKey(1), 20.0 * MM, 20.0 * MM, 6.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let bore = primitive::cylinder(OpKey(2), 1.0 * MM, 10.0 * MM, &Rigid::IDENTITY)
        .unwrap()
        .0;
    let d = (2.0 * MM + gap) / 2f64.sqrt();
    run(
        BooleanOp::Subtract,
        &plate,
        &[
            (&bore, at(8.0 * MM, 8.0 * MM, -2.0 * MM)),
            (&bore, at(8.0 * MM - d, 8.0 * MM - d, -2.0 * MM)),
        ],
    )
}

/// #1498: a face's widest tolerance no longer reaches across it. Two
/// bores' walls 80 µm apart: the pre-filter (a chord of 29 µm, a reach of
/// 68 µm) clears the pair unmeasured, as it does with no wide tolerance,
/// when bore A's one 30 µm edge is its seam, on its far side from B. When
/// the wide edge is A's top rim, which passes 80 µm from B, the triangles
/// there reach 98 µm and the pair is measured. Each is clear.
#[test]
fn a_wide_edge_widens_only_the_triangles_beside_it() {
    use ryukei::geom::Point3;
    use ryukei::measure::thin_with;
    use ryukei::work::Work;
    let body = bores_on_a_diagonal(80.0 * UM);
    let x = Vector3::new(1.0, 0.0, 0.0);
    let zero = Vector3::new(0.0, 0.0, 0.0);
    let wide = |at: Point3| {
        let e = edge_at(&body, at);
        ryukei_testkit::tolerant_bytes::tolerant_with(
            OpKey(9),
            &body,
            3e-5,
            |k| if k == e { x } else { zero },
            |_| zero,
        )
        .unwrap()
    };
    let spent = |b: &Body| {
        let w = Work::unlimited();
        let r = thin_with(b, &ten_um(), &w).unwrap();
        assert!(r.thin.is_empty() && r.unchecked.is_empty(), "{r:?}");
        w.spent()
    };
    let plain = spent(&body);
    // A's seam, on its far side from B.
    let far = spent(&wide(Point3::new(9.0 * MM, 8.0 * MM, 3.0 * MM)));
    // A's top rim, nearest B.
    let s = 1.0 * MM / 2f64.sqrt();
    let near = spent(&wide(Point3::new(8.0 * MM - s, 8.0 * MM - s, 6.0 * MM)));
    assert!(far <= plain + plain / 10, "far {far}, plain {plain}");
    assert!(near > 2 * far, "near {near}, far {far}");
}

/// #1498: the pass costs about linearly in the pairs it measures. A
/// tolerant row of 48 bores 5 µm apart takes at most 2.2 times the units
/// of a row of 24 (main: 6.8 M and 27.4 M, each pair meshing the whole
/// body every round), and each row the same bits on one thread and four.
#[test]
fn a_row_of_bores_costs_about_linearly() {
    use ryukei::measure::thin_with;
    use ryukei::work::Work;
    let x = Vector3::new(1.0, 0.0, 0.0);
    let pool = |n| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(n)
            .build()
            .unwrap()
    };
    let units: Vec<u64> = [24usize, 48]
        .into_iter()
        .map(|n| {
            let body = ryukei_testkit::tolerant_bytes::tolerant_with(
                OpKey(9),
                &bores_in_a_row(n, 5.0 * UM),
                3e-5,
                |_| x,
                |_| x,
            )
            .unwrap();
            let run = || {
                let w = Work::unlimited();
                (thin_with(&body, &ten_um(), &w).unwrap(), w.spent())
            };
            let (r, spent) = pool(1).install(run);
            assert_eq!((r.clone(), spent), pool(4).install(run));
            assert_eq!(r.thin.len(), n - 1, "{r:?}");
            assert!(r.unchecked.is_empty() && r.skipped.is_empty(), "{r:?}");
            spent
        })
        .collect();
    assert!(10 * units[1] <= 22 * units[0], "{units:?}");
}
