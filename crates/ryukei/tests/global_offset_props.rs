//! Seeded offsets against their definition (design 299, plan 14.D): the
//! `offset` fuzz target's bodies ([`ryukei_testkit::offset_bytes`]),
//! each offset by one distance either way, local or global as the kernel
//! chooses. Every result checks clean, and every vertex of it lies at the
//! distance from the original's boundary (its faces, edges and vertices),
//! within the result's tolerances and a micron of rounding; a shrunk body
//! lies inside the original and a grown one holds it.
//!
//! Release only (minutes in a debug build): its own step in full.yml.

use ryukei::Error;
use ryukei::check::{check, check_intersections};
use ryukei::geom::{Point2, Point3};
use ryukei::intersect::{Inclusion, Place, point_in_body, point_in_face};
use ryukei::name::OpKey;
use ryukei::offset::{OffsetSpec, offset_body_with};
use ryukei::topo::Body;
use ryukei::work::Work;
use ryukei_testkit::Lcg;
use ryukei_testkit::offset_bytes::{Op, offset_case};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{PoisonError, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

/// The distance from `q` to `b`'s boundary: each face's nearest point
/// where its surface's projection lies inside it, and each edge's
/// nearest point (its ends included).
fn boundary_distance(b: &Body, q: Point3) -> f64 {
    let mut best = f64::INFINITY;
    for f in b.faces() {
        let face = b.face(f).unwrap();
        let s = b.surface(face.surface).unwrap();
        let foot = s.project(q);
        let uv = Point2::new(foot.param.0, foot.param.1);
        if matches!(point_in_face(b, f, uv), Ok(Place::Inside)) {
            best = best.min(foot.point.distance(q));
        }
    }
    for e in b.edges() {
        let edge = b.edge(e).unwrap();
        let c = b.curve(edge.curve).unwrap();
        let [t0, t1] = edge.interval;
        let t = c.project(q).param;
        let mut cands = vec![c.point(t0), c.point(t1)];
        if (t0..=t1).contains(&t) {
            cands.push(c.point(t));
        }
        for x in cands {
            best = best.min(x.distance(q));
        }
    }
    best
}

/// Seeds known to run past the deadline: 14 (since the 0.8.x burn-down
/// caps the check's last grown trace, about 390 s on one thread on a Xeon
/// E5-2650, from 616), whose envelope's
/// self-intersection check runs about 11 minutes to end `CannotCheck` on a
/// shared Xeon E5-2650 (inside the deadline on an Apple M4), issue #416:
/// three pipe–torus pairs touching at shared vertices, each trace ending
/// `Uncertain` after about 24 s on one thread (plan 15.C's measurement).
/// Seed 3 (#408): since plan 15.C traces its closing edge from the fins'
/// own parameters it ends, refused `Uncertain`, in 19 to 26 s on
/// cox-worker-2's Ryzen 7 9700X, but past the deadline on an Intel Xeon
/// E5-2650 and an AMD Opteron 6380 (120.6 and 138.6 s), so it stays
/// listed; `offsets.rs`' `a_closing_edge_on_a_spline_offset_traces_quickly`
/// bounds it in work units instead.
const KNOWN_SLOW: &[u64] = &[3, 14];

/// How long a case may run before it is cancelled.
const DEADLINE: Duration = Duration::from_secs(120);

/// How long after [`DEADLINE`] a cancelled case may take to stop: far more
/// than the longest stretch between two looks at the cancel, so past it
/// some loop doesn't look (ryukei 38.E: seed 36's folds were found 94 s
/// after its deadline, and its answer counted as in time).
const OVERRUN: Duration = Duration::from_secs(15);

/// Held whole by [`offsets_lie_at_their_distance`] and shared by this
/// file's other tests, so nothing here runs beside the timed seeds
/// (#1980: seed 36 took 243 s in a gate beside them). A test that panics
/// doesn't fail the rest: the lock guards no data.
static ALONE: RwLock<()> = RwLock::new(());

/// Says `what` at once: the harness holds a failed test's own output until
/// every test of the file is done, minutes later.
fn say_now(what: std::fmt::Arguments) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "{what}");
}

/// Names the seed whose assertion fails, as it fails.
struct Seed(u64);

impl Drop for Seed {
    fn drop(&mut self) {
        if std::thread::panicking() {
            say_now(format_args!("seed {} failed", self.0));
        }
    }
}

/// This test's share of [`ALONE`].
fn beside_the_untimed() -> RwLockReadGuard<'static, ()> {
    ALONE.read().unwrap_or_else(PoisonError::into_inner)
}

/// `f` under a cancel set at [`DEADLINE`], on a pool of its own, so the
/// clock doesn't count waiting for other tests. This file's tests run at
/// once, and on the shared pool a case's jobs wait until a worker has
/// nothing left of another test's to do: an empty job waited 27 s, and a
/// seed that takes 0.2 s passed the deadline on a Windows runner (#1980).
fn within_deadline<T: Send>(f: impl FnOnce(&Work) -> Result<T, Error> + Send) -> Result<T, Error> {
    let pool = rayon::ThreadPoolBuilder::new().build().unwrap();
    let flag = AtomicBool::new(false);
    let done = AtomicBool::new(false);
    let start = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            while !done.load(Ordering::Relaxed) && start.elapsed() < DEADLINE {
                std::thread::sleep(Duration::from_millis(100));
            }
            flag.store(true, Ordering::Relaxed);
        });
        let r = pool.install(|| f(&Work::unlimited().with_cancel(&flag)));
        done.store(true, Ordering::Relaxed);
        r
    })
}

/// #1980: a case runs on a worker of its own pool. On the test's thread
/// its jobs would go to the shared pool, behind the other tests'.
#[test]
fn a_case_runs_on_its_own_pool() {
    assert_eq!(rayon::current_thread_index(), None);
    let on = within_deadline(|_| Ok(rayon::current_thread_index()));
    assert!(matches!(on, Ok(Some(_))), "{on:?}");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn offsets_lie_at_their_distance() {
    let _alone = ALONE.write().unwrap_or_else(PoisonError::into_inner);
    let mut rng = Lcg::new(0x14d);
    let (mut built, mut refused) = (0, 0);
    let mut slow = Vec::new();
    let mut overran = Vec::new();
    for seed in 0..48 {
        let bytes: Vec<u8> = (0..64).map(|_| (rng.next_u64() >> 56) as u8).collect();
        let Some(case) = offset_case(&bytes) else {
            continue;
        };
        let d = match &case.op {
            Op::Offset(spec) => spec.distance,
            Op::Shell(spec) => -spec.thickness,
        };
        let spec = OffsetSpec {
            distance: d,
            faces: Vec::new(),
        };
        let started = std::time::Instant::now();
        let got = within_deadline(|w| {
            offset_body_with(OpKey(0x14d0 + seed as u128), &case.body, &spec, w)
        });
        let took = started.elapsed();
        let _named = Seed(seed);
        println!(
            "seed {seed}: {} faces by {d:.4}: {:.2} s",
            case.body.counts().faces,
            took.as_secs_f64()
        );
        if took > DEADLINE + OVERRUN {
            say_now(format_args!("seed {seed} missed the cancel: {took:.1?}"));
            overran.push((seed, took));
        }
        if matches!(got, Err(Error::Cancelled)) {
            say_now(format_args!("seed {seed} past the deadline: {took:.1?}"));
            slow.push(seed);
            continue;
        }
        let o = match got {
            Ok((o, _)) => o,
            Err(e) => {
                println!("seed {seed}: refused {e:?}");
                refused += 1;
                continue;
            }
        };
        built += 1;
        assert_eq!(check(&o), [], "seed {seed}");
        assert_eq!(check_intersections(&o), [], "seed {seed}");
        for v in o.vertices() {
            let x = o.vertex(v).unwrap();
            let gap = (boundary_distance(&case.body, x.point) - d.abs()).abs();
            assert!(
                gap <= x.tolerance.get() + 1e-6,
                "seed {seed}: a vertex {gap} m off the distance"
            );
            let want = if d < 0.0 {
                Inclusion::Inside
            } else {
                Inclusion::Outside
            };
            assert_eq!(point_in_body(&case.body, x.point), Ok(want), "seed {seed}");
        }
    }
    println!("{built} built, {refused} refused, past the deadline {slow:?}");
    assert!(built >= 20, "{built} built");
    // Each past the deadline is a known slow local offset (its closing
    // edges traced on a spline's offset, seconds a projection), with its
    // issue; a new one fails.
    for s in &slow {
        assert!(KNOWN_SLOW.contains(s), "seed {s} past the deadline");
    }
    // Whatever it answered, and whether known slow or not.
    assert!(overran.is_empty(), "missed the cancel: {overran:?}");
}

/// #421 (plan 17.A): seeded rings whose rounded corners are revolutions
/// of splines, shrunk past their corners' radius. Each builds as its
/// analytic twin (tori for corners) does: four faces, checking clean,
/// enclosing the inset rectangle's ring (Pappus) within a mesh's error.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn spline_rings_shrunk_past_their_corners() {
    use ryukei::mesh::{MeshParams, tessellate};
    use ryukei_testkit::rings::{Ring, ring};
    let _shared = beside_the_untimed();
    let mut rng = Lcg::new(0x1a21);
    for seed in 0..12u64 {
        let r = Ring {
            inner: rng.next_f64(0.3, 2.0),
            width: rng.next_f64(0.3, 1.0),
            height: rng.next_f64(0.3, 1.0),
            radius: rng.next_f64(0.03, 0.07),
        };
        // Past the corners by at least a fifth of their radius, short of
        // half the rectangle by a tenth of it.
        let most = 0.4 * r.width.min(r.height);
        let d = rng.next_f64(1.2 * r.radius, most.max(1.3 * r.radius));
        let spec = OffsetSpec {
            distance: -d,
            faces: Vec::new(),
        };
        for spline in [false, true] {
            let key = OpKey(0x1a210 + u128::from(seed));
            let body = ring(key, &r, spline).unwrap();
            let started = Instant::now();
            let (o, _) = offset_body_with(OpKey(0x1a2f), &body, &spec, &Work::unlimited())
                .unwrap_or_else(|e| panic!("seed {seed} spline {spline}: {e:?}"));
            println!(
                "seed {seed} spline {spline}: {r:?} by {d:.4}: {:.2} s",
                started.elapsed().as_secs_f64()
            );
            assert_eq!(o.counts().faces, 4, "seed {seed} spline {spline}");
            assert_eq!(check(&o), [], "seed {seed}");
            assert_eq!(check_intersections(&o), [], "seed {seed}");
            let chord = 1e-4;
            let m = tessellate(&o, &MeshParams::new(chord, 0.1)).unwrap();
            assert_eq!(m.faults, [], "seed {seed}");
            let (v, area) = ryukei_testkit::mesh::volume_and_area(&m);
            let want = r.shrunk_volume(d);
            assert!(
                (v - want).abs() <= 2.0 * chord * area,
                "seed {seed} spline {spline}: {v} against {want}"
            );
        }
    }
}

/// Design 1448: seeded spline-circle cylinders and their analytic twins,
/// shrunk past their radius (nothing left) and grown past it (Steiner's
/// volume, banded fills).
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn spline_cylinders_past_their_radius() {
    use core::f64::consts::PI;
    use ryukei::geom::Rigid;
    use ryukei::mesh::{MeshParams, tessellate};
    use ryukei_testkit::prisms::{grown_volume, spline_cylinder};
    let _shared = beside_the_untimed();
    let mut rng = Lcg::new(0x29a1);
    for seed in 0..6u64 {
        let r = rng.next_f64(0.03, 0.3);
        let h = rng.next_f64(0.3, 1.0);
        let d = r * rng.next_f64(1.1, 1.6);
        let key = OpKey(0x29a10 + u128::from(seed));
        for spline in [false, true] {
            let body = if spline {
                spline_cylinder(key, r, h).unwrap()
            } else {
                ryukei::primitive::cylinder(key, r, h, &Rigid::IDENTITY)
                    .unwrap()
                    .0
            };
            let shrunk = |d: f64| OffsetSpec {
                distance: d,
                faces: Vec::new(),
            };
            let started = Instant::now();
            match offset_body_with(OpKey(0x29af), &body, &shrunk(-d), &Work::unlimited()) {
                Err(Error::InvalidOffset(ryukei::OffsetError::Empty)) => {}
                other => panic!("seed {seed} spline {spline}: shrunk by {d}: {other:?}"),
            }
            let (o, _) = offset_body_with(OpKey(0x29af), &body, &shrunk(d), &Work::unlimited())
                .unwrap_or_else(|e| panic!("seed {seed} spline {spline}: grown by {d}: {e:?}"));
            println!(
                "seed {seed} spline {spline}: r {r:.4} h {h:.4} by {d:.4}: {:.2} s",
                started.elapsed().as_secs_f64()
            );
            assert_eq!(check(&o), [], "seed {seed}");
            assert_eq!(check_intersections(&o), [], "seed {seed}");
            let chord = 1e-4;
            let m = tessellate(&o, &MeshParams::new(chord, 0.1)).unwrap();
            assert_eq!(m.faults, [], "seed {seed}");
            let (v, area) = ryukei_testkit::mesh::volume_and_area(&m);
            let want = grown_volume(PI * r * r, 2.0 * PI * r, h, d);
            assert!(
                (v - want).abs() <= 2.0 * chord * area,
                "seed {seed} spline {spline}: {v} against {want}"
            );
        }
    }
}

/// Design 1448: seeded spline domes shrunk (the cap) and grown
/// (Steiner), through their pole; the grown ones are checked, not
/// meshed, until #1717.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn spline_domes_through_their_pole() {
    use ryukei::mesh::{MeshParams, tessellate};
    use ryukei_testkit::domes::{dome, dome_grown, dome_shrunk};
    let _shared = beside_the_untimed();
    let mut rng = Lcg::new(0x29b1);
    for seed in 0..4u64 {
        let r = rng.next_f64(0.1, 0.5);
        let shrink = r * rng.next_f64(0.1, 0.4);
        let grow = r * rng.next_f64(0.05, 0.5);
        let body = dome(OpKey(0x29b10 + u128::from(seed)), r, true).unwrap();
        for (d, want) in [
            (-shrink, dome_shrunk(r, shrink)),
            (grow, dome_grown(r, grow)),
        ] {
            let started = Instant::now();
            let spec = OffsetSpec {
                distance: d,
                faces: Vec::new(),
            };
            let (o, _) = offset_body_with(OpKey(0x29bf), &body, &spec, &Work::unlimited())
                .unwrap_or_else(|e| panic!("seed {seed}: r {r} by {d}: {e:?}"));
            println!(
                "seed {seed}: r {r:.4} by {d:.4}: {:.2} s",
                started.elapsed().as_secs_f64()
            );
            assert_eq!(check(&o), [], "seed {seed}");
            assert_eq!(check_intersections(&o), [], "seed {seed}");
            // Grown, the rim's pipe fill meshes `BadDomain` (#1717).
            if d > 0.0 {
                let _ = want;
                continue;
            }
            let chord = 1e-4;
            let m = tessellate(&o, &MeshParams::new(chord, 0.1)).unwrap();
            assert_eq!(m.faults, [], "seed {seed}");
            let (v, area) = ryukei_testkit::mesh::volume_and_area(&m);
            assert!(
                (v - want).abs() <= 2.0 * chord * area,
                "seed {seed}: {v} against {want}"
            );
        }
    }
}

/// Design 1448: seeded cylinders with filleted rims, as splines, shrunk
/// past their fillets and grown (short of the fillets' spindle), against
/// their analytic twins.
#[test]
#[cfg_attr(debug_assertions, ignore = "minutes in a debug build")]
fn spline_rimmed_cylinders_against_their_twins() {
    use ryukei::mesh::{MeshParams, tessellate};
    use ryukei_testkit::domes::rimmed_cylinder;
    let _shared = beside_the_untimed();
    let mut rng = Lcg::new(0x29b2);
    for seed in 0..3u64 {
        let r = rng.next_f64(0.2, 0.5);
        let h = rng.next_f64(0.4, 1.0);
        let q = r * rng.next_f64(0.1, 0.25);
        let key = OpKey(0x29b20 + u128::from(seed));
        for d in [
            -q * rng.next_f64(1.2, 1.8),
            (r - q) * rng.next_f64(0.1, 0.5),
        ] {
            let spec = OffsetSpec {
                distance: d,
                faces: Vec::new(),
            };
            let vol = |spline: bool| {
                let b = rimmed_cylinder(key, r, h, q, spline).unwrap();
                let (o, _) = offset_body_with(OpKey(0x29bf), &b, &spec, &Work::unlimited())
                    .unwrap_or_else(|e| panic!("seed {seed} spline {spline}: by {d}: {e:?}"));
                assert_eq!(check(&o), [], "seed {seed}");
                assert_eq!(check_intersections(&o), [], "seed {seed}");
                let m = tessellate(&o, &MeshParams::new(1e-4, 0.1)).unwrap();
                assert_eq!(m.faults, [], "seed {seed}");
                ryukei_testkit::mesh::volume_and_area(&m)
            };
            let ((a, area), (b, _)) = (vol(false), vol(true));
            assert!((a - b).abs() <= 4e-4 * area, "seed {seed}: {a} against {b}");
        }
    }
}
