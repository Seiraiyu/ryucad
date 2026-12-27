//! Seeded offsets through a fold (ryukei 31.D, #1720): star prisms, a
//! periodic cubic B-spline through 8 to 12 radii extruded 2, each shrunk
//! at fractions of the way from its first fold (its least radius of
//! convex curvature) to where it vanishes (its section's inradius). Each
//! case builds and checks clean or refuses with a typed error; built
//! volumes fall as the distance grows, and lie within the grid's bound of
//! the section's erosion times the height less twice the distance.
//!
//! A census, not a share: plan 1669's bar of three quarters built was cut
//! to the measured floor by the coxswain (2026-12-23). Stars have several
//! folds and concave stretches whose parts cross in ways the elliptic
//! prism doesn't, and most refuse `Uncertain` (the follow-up issue). The
//! seeds are pinned, so the floor measures regressions, and no case may
//! refuse `Topology(Inconsistent)`.
//!
//! Two sizes (#2066). By default, the gate: every case but the 17 in
//! [`SLOW`], 103 cases, 6 built (floor 6). With `RYUKEI_FOLD_CENSUS=1`,
//! all 120 (floor 10). The census runs on bars.yml (crate
//! `ryukei`, test `fold_offset_props`, bars `RYUKEI_FOLD_CENSUS`, runs 1)
//! until refusals cost seconds (#2073), when the switch goes.
//!
//! The spline ellipsoids of plan 1669's Task 7 are left to the follow-up
//! with its end-to-end case (their regular part's offset crosses
//! itself). Release only: its own step in full.yml.

use ryukei::Error;
use ryukei::check::{check, check_intersections};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::OpKey;
use ryukei::offset::{OffsetSpec, offset_body};
use ryukei::topo::Body;
use ryukei_testkit::folds::{elliptic_prism, fold_prism};
use std::collections::BTreeMap;

const SEEDS: u64 = 24;
/// The census's cases that each took 10 s or more of `offset_body` on
/// cox-worker-3 after ryukei 36.B, as `(seed, fraction)` with their
/// seconds, left out of the gate (#2066): 13 refusals (636 s) and the 4
/// built cases past 60 s (268 s), of the census's 1,042 s. Every other
/// case stays, 6 built among them (seeds 1, 7, 9 and 17 at 0.9, 4 at 0.9,
/// 6 at 0.7). The refusals' cost is #2073's; the census runs them all.
const SLOW: [(u64, f64); 17] = [
    (0, 0.7),  // 11.4 s, refused
    (1, 0.3),  // 71.0 s, refused
    (2, 0.9),  // 30.0 s, refused
    (3, 0.9),  // 65.1 s, built
    (5, 0.7),  // 62.1 s, built
    (8, 0.7),  // 78.4 s, built
    (12, 0.9), // 38.8 s, refused
    (14, 0.5), // 25.1 s, refused
    (15, 0.3), // 26.1 s, refused
    (17, 0.5), // 55.0 s, refused
    (18, 0.3), // 31.5 s, refused
    (18, 0.5), // 28.5 s, refused
    (19, 0.7), // 24.3 s, refused
    (20, 0.7), // 71.1 s, refused
    (20, 0.9), // 204.5 s, refused
    (21, 0.7), // 62.8 s, built
    (22, 0.3), // 18.9 s, refused
];

/// Whether the whole census runs (`RYUKEI_FOLD_CENSUS=1`), not the gate.
fn census() -> bool {
    std::env::var("RYUKEI_FOLD_CENSUS").as_deref() == Ok("1")
}
const FRACTIONS: [f64; 5] = [0.1, 0.3, 0.5, 0.7, 0.9];
const H: f64 = 2.0;

fn volume(b: &Body) -> f64 {
    let m = tessellate(b, &MeshParams::new(5e-4, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    check_mesh(b, &m).unwrap();
    m.welded_triangles()
        .map(|t| {
            let [a, b, c] = t.map(|i| m.positions[i as usize].to_vector());
            a.dot(b.cross(c)) / 6.0
        })
        .sum()
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn star_prisms_shrunk_through_their_folds() {
    let (mut built, mut refused) = (0usize, 0usize);
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let census = census();
    for seed in 0..SEEDS {
        let p = fold_prism(OpKey(0xf0), seed, H).expect("a star prism");
        if p.min_radius >= p.inradius {
            println!("seed {seed}: no fold before it vanishes");
            continue;
        }
        let mut last = f64::INFINITY;
        for f in FRACTIONS {
            if !census && SLOW.contains(&(seed, f)) {
                continue;
            }
            let d = p.min_radius + f * (p.inradius - p.min_radius);
            let spec = OffsetSpec {
                distance: -d,
                faces: Vec::new(),
            };
            match offset_body(OpKey(0xf1), &p.body, &spec) {
                Ok((o, _)) => {
                    assert_eq!(check(&o), [], "seed {seed}, by -{d}");
                    assert_eq!(check_intersections(&o), [], "seed {seed}, by -{d}");
                    let got = volume(&o);
                    let (area, bound) = p.eroded_area(d);
                    let slab = H - 2.0 * d;
                    assert!(
                        (got - area * slab).abs() <= bound * slab + 2e-3 * area * slab,
                        "seed {seed}, by -{d}: {got} against {} ± {}",
                        area * slab,
                        bound * slab
                    );
                    assert!(got <= last, "seed {seed}, by -{d}: {got} after {last}");
                    last = got;
                    built += 1;
                }
                Err(e) => {
                    println!("seed {seed}, by -{d}: {e:?}");
                    let kind = match &e {
                        Error::InvalidOffset(o) => format!("{o:?}")
                            .split([' ', '(', '{'])
                            .next()
                            .unwrap_or("")
                            .to_string(),
                        other => format!("{other:?}"),
                    };
                    *outcomes.entry(kind).or_default() += 1;
                    assert!(
                        !matches!(e, Error::Topology(_)),
                        "seed {seed}, by -{d}: {e:?}"
                    );
                    refused += 1;
                }
            }
        }
    }
    println!("built {built}, refused {refused}: {outcomes:?}");
    let floor = if census { 10 } else { 6 };
    assert!(built >= floor, "built {built}, refused {refused}");
}

/// The control points of a curve, a line's, circle's or ellipse's taken
/// as 4.
fn points3(c: &ryukei::geom::Curve) -> usize {
    match c {
        ryukei::geom::Curve::Nurbs(n) => n.control_points().len(),
        _ => 4,
    }
}

fn points2(c: &ryukei::geom::Curve2) -> usize {
    match c {
        ryukei::geom::Curve2::Nurbs2(n) => n.control_points().len(),
        _ => 4,
    }
}

/// Every fin's pcurve within `max(3,073, 8 ×)` its edge's control points:
/// a pcurve fitted at resolution in at most 1,024 samples (offsets' own
/// cap, `intersect::fit_pcurve_lean`) has at most 3,073. Fits of 685
/// points on an offset face are ordinary.
fn lean_pcurves(b: &Body, what: &str) {
    for fin in b.fins() {
        let f = b.fin(fin).unwrap();
        let Some(pc) = f.pcurve else { continue };
        let e = b.edge(f.edge).unwrap();
        let (n2, n3) = (
            points2(b.curve2(pc.curve).unwrap()),
            points3(b.curve(e.curve).unwrap()),
        );
        let face = b.loop_(f.loop_).unwrap().face;
        let surface = b.surface(b.face(face).unwrap().surface).unwrap();
        let kind = format!("{surface:?}");
        let kind = kind.split(['(', ' ', '{']).next().unwrap_or("");
        assert!(
            n2 <= 3_073.max(8 * n3),
            "{what}: edge {:?} on a {kind}: its pcurve has {n2} points, its curve {n3}",
            e.name
        );
    }
}

/// #2066 (ryukei 36.B): a body offset through its folds and grown back
/// keeps its pcurves near its edges' sizes. Star seed 9 grown back by its
/// shrink (0.9 of the way) gave a pipe's fin 45,064 points against its
/// edge's 73, and the self-intersection check spent minutes crossing
/// them.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn grown_fold_bodies_keep_their_pcurves_lean() {
    let p = fold_prism(OpKey(0xf0), 9, H).expect("a star prism");
    let d = p.min_radius + 0.9 * (p.inradius - p.min_radius);
    let by = |distance| OffsetSpec {
        distance,
        faces: Vec::new(),
    };
    let (shrunk, _) = offset_body(OpKey(0xf1), &p.body, &by(-d)).unwrap();
    let _ = ryukei::timing::take_rays();
    let (back, _) = offset_body(OpKey(0xc2), &shrunk, &by(d)).unwrap();
    // [cast, pieces, in box, roots]; zeros without `ray-counts`.
    println!("star 9 grown back: rays {:?}", ryukei::timing::take_rays());
    lean_pcurves(&back, "star 9");
    let prism = elliptic_prism(OpKey(0xc0), 1.0, 0.6, 1.0).unwrap();
    let (shrunk, _) = offset_body(OpKey(0xc1), &prism, &by(-0.45)).unwrap();
    let (back, _) = offset_body(OpKey(0xc2), &shrunk, &by(0.45)).unwrap();
    println!("prism grown back: rays {:?}", ryukei::timing::take_rays());
    lean_pcurves(&back, "elliptic prism by 0.45");
}
