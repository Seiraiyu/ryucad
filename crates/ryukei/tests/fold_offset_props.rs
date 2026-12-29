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
//! The gate runs the cases side by side, all but the [`SLOW`] ones, which
//! run with the rest on bars.yml under `RYUKEI_FOLD_CENSUS=1` (ryukei
//! 38.E, #2073: until refusals stopped repeating work, 17 cases ran only
//! there). Each has a bound in work units, [`most_units`], so a case that
//! turns slow fails the gate and names itself: none joins the list
//! silently.
//!
//! The spline ellipsoids of plan 1669's Task 7 are left to the follow-up
//! with its end-to-end case (their regular part's offset crosses
//! itself). Release only: its own step in full.yml.

use ryukei::Error;
use ryukei::check::{check, check_intersections};
use ryukei::mesh::{MeshParams, check_mesh, tessellate};
use ryukei::name::OpKey;
use ryukei::offset::{OffsetSpec, offset_body, offset_body_with};
use ryukei::topo::Body;
use ryukei::work::Work;
use ryukei_testkit::folds::{FoldPrism, elliptic_prism, fold_prism};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

const SEEDS: u64 = 24;
/// The cases left out of the gate, slowest first, as `(seed, fraction)`
/// with their seconds on windows-latest (4 cores, all busy, 2026-12-29):
/// both refuse. They were a third of the census's 3,975 s there.
const SLOW: [(u64, f64); 2] = [
    (20, 0.9), // 865 s, 701,742,517 units
    (1, 0.3),  // 421 s, 189,743,685 units
];

/// Whether the whole census runs (`RYUKEI_FOLD_CENSUS=1`), not the gate.
fn whole() -> bool {
    std::env::var("RYUKEI_FOLD_CENSUS").as_deref() == Ok("1")
}

/// The most units a case may spend, about twice the largest's: of the
/// gate's, seed 14 at 0.5 (346,121,966), and of the [`SLOW`] ones, seed 20
/// at 0.9. Units don't depend on the machine or the threads, so a case
/// past this does more work than any did.
fn most_units(seed: u64, fraction: f64) -> u64 {
    if SLOW.contains(&(seed, fraction)) {
        1_400_000_000
    } else {
        700_000_000
    }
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

/// One case of the census: what it built or refused, and its units.
struct Case {
    seed: u64,
    fraction: f64,
    units: u64,
    seconds: f64,
    /// The volume built, its body checked.
    got: Result<f64, Error>,
}

/// Prism `p`, seed `seed`'s, shrunk at `fraction`: a body built is
/// checked, and its volume held to the eroded section's.
fn case(seed: u64, p: &FoldPrism, fraction: f64) -> Case {
    let d = p.min_radius + fraction * (p.inradius - p.min_radius);
    let spec = OffsetSpec {
        distance: -d,
        faces: Vec::new(),
    };
    let started = Instant::now();
    let work = Work::unlimited().with_budget(most_units(seed, fraction));
    let got = offset_body_with(OpKey(0xf1), &p.body, &spec, &work);
    let (units, seconds) = (work.spent(), started.elapsed().as_secs_f64());
    let got = got.map(|(o, _)| {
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
        got
    });
    Case {
        seed,
        fraction,
        units,
        seconds,
        got,
    }
}

/// The gate's cases, or the whole census's, in order of seed and
/// fraction. They run side by side, the [`SLOW`] ones first,
/// one to a core and each on a pool of one thread: more do no less work,
/// and on a shared pool a case waiting for its own jobs takes up
/// another's, so its seconds are the other's too.
fn census() -> Vec<Case> {
    let prisms: Vec<(u64, FoldPrism)> = (0..SEEDS)
        .map(|seed| {
            (
                seed,
                fold_prism(OpKey(0xf0), seed, H).expect("a star prism"),
            )
        })
        .filter(|(seed, p)| {
            let folds = p.min_radius < p.inradius;
            if !folds {
                println!("seed {seed}: no fold before it vanishes");
            }
            folds
        })
        .collect();
    let mut queue: Vec<(u64, &FoldPrism, f64)> = prisms
        .iter()
        .flat_map(|(seed, p)| FRACTIONS.map(|f| (*seed, p, f)))
        .filter(|&(seed, _, f)| whole() || !SLOW.contains(&(seed, f)))
        .collect();
    queue.sort_by_key(|&(seed, _, f)| !SLOW.contains(&(seed, f)));
    let next = AtomicUsize::new(0);
    let mut all: Vec<Case> = std::thread::scope(|s| {
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        let workers: Vec<_> = (0..cores)
            .map(|_| {
                s.spawn(|| {
                    let alone = rayon::ThreadPoolBuilder::new().num_threads(1).build();
                    let alone = alone.unwrap();
                    let mut mine = Vec::new();
                    while let Some(&(seed, p, f)) = queue.get(next.fetch_add(1, Relaxed)) {
                        mine.push(alone.install(|| case(seed, p, f)));
                    }
                    mine
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    all.sort_by(|a, b| {
        (a.seed, a.fraction)
            .partial_cmp(&(b.seed, b.fraction))
            .unwrap()
    });
    all
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "slow in a debug build: CI runs it in release"
)]
fn star_prisms_shrunk_through_their_folds() {
    let started = Instant::now();
    let all = census();
    let took = started.elapsed().as_secs_f64();
    let mut outcomes: BTreeMap<String, usize> = BTreeMap::new();
    let mut slow = Vec::new();
    let mut last = (SEEDS, f64::INFINITY);
    for c in &all {
        let (seed, f) = (c.seed, c.fraction);
        let said = match &c.got {
            Ok(_) => "built".to_string(),
            Err(Error::InvalidOffset(o)) => format!("{o:?}")
                .split([' ', '(', '{'])
                .next()
                .unwrap_or("")
                .to_string(),
            Err(other) => format!("{other:?}"),
        };
        println!(
            "seed {seed} at {f}: {} units, {:.1} s, {said}",
            c.units, c.seconds
        );
        match &c.got {
            Err(Error::BudgetExceeded { .. }) => slow.push((seed, f)),
            Err(e) => assert!(
                !matches!(e, Error::Topology(_)),
                "seed {seed} at {f}: {e:?}"
            ),
            // Volumes fall as the distance grows.
            Ok(got) => {
                let (of, before) = last;
                assert!(
                    of != seed || *got <= before,
                    "seed {seed} at {f}: {got} after {before}"
                );
                last = (seed, *got);
            }
        }
        *outcomes.entry(said).or_default() += 1;
    }
    let units: u64 = all.iter().map(|c| c.units).sum();
    println!(
        "{} cases in {took:.1} s, {units} units: {outcomes:?}",
        all.len()
    );
    assert!(slow.is_empty(), "past their most units: {slow:?}");
    assert_eq!(all.len(), if whole() { 120 } else { 120 - SLOW.len() });
    let built = outcomes.get("built").copied().unwrap_or(0);
    assert!(built >= 10, "built {built}: {outcomes:?}");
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
