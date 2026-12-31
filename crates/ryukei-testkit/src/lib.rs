//! Test-only helpers for ryukei. Never a dependency of the kernel itself.
//!
//! - [`exact`]: exact rational reference results for the robust predicates.
//! - [`Lcg`]: a seeded, platform-independent input generator.
//! - [`Golden`]: bit-exact output hashing checked against committed hashes.
//! - [`euler_script`]: Euler operator sequences played from bytes.
//! - [`nurbs`]: seeded random NURBS curves and surfaces.
//! - [`mesh`]: a NURBS-topped block, and measures of meshes.
//! - [`sweep_bytes`]: sweeps from bytes, for fuzzing and its regressions.
//! - [`along_bytes`]: sweeps along paths and lofts from bytes, likewise.
//! - [`boolean_bytes`]: booleans from bytes, for fuzzing and its
//!   regressions.
//! - [`blend_bytes`]: blends from bytes, for fuzzing and its regressions.
//! - [`heal_bytes`]: shapes with a file's faults from bytes, for fuzzing
//!   healing and its regressions.
//! - [`offset_bytes`]: offsets and shells from bytes, for fuzzing and its
//!   regressions.
//! - [`sheet_bytes`]: sheets from bytes, for fuzzing and its regressions.
//! - [`crossing`]: shapes whose faces cross or overlap (design 299), for
//!   the self-union tests and fuzzing.
//! - [`tolerant_bytes`]: tolerant twins of bodies and booleans from bytes
//!   (design 299), for the tolerant tests and fuzzing.
//! - [`right`]: whether a boolean's result is the right shape, by volume
//!   and by points (#2546).
//! - [`race`]: the bodies of the large-assembly STEP race.
//! - [`nurbs_race`]: the bodies of the NURBS race (design 94, plan 8.F).
//! - [`projection`]: hidden lines judged against a mesh (design 326), for
//!   the projection tests, fuzzing and the OCCT comparison.
//! - [`thin_walls`]: a plate whose curved walls are about as tall as a
//!   mesh's chord (#1843).
//! - [`sheet_metal`]: sheet-metal parts extruded from bent strips.

/// The work budget the blend, sweep and offset fuzz targets give each
/// case, shared by every call it makes (the operation, its
/// self-intersection check and its mesh): 8 times the most any case of
/// theirs was measured to spend, rounded up to a power of two (plan 15.A's
/// rule). Plan 15.C weighted enclosure charges by their sheet's cost
/// (#353) and measured again on cox-worker-4 (AMD Opteron 6380, 8 threads,
/// shared at a load of 6 to 15, 2026-11-04), with the budget and the
/// deadline lifted: sweep's 717 seeds at most 13,808,926 units, and 900 s
/// from empty corpora blend's 1,984,559 and offset's 2,848,083. Plan
/// 15.A's were 6,228,952 (davids-m4), 213,336 and 3,925,012, under
/// `1 << 26`. [`FUZZ_DEADLINE`] bounds a case in seconds.
pub const FUZZ_BUDGET: u64 = 1 << 27;

/// How long a fuzz case may run before it is cancelled: inside the
/// targets' timeouts (600 s for feature, sweep, offset, tweak, edit,
/// projection, self_union and tolerant, which `fuzz.yml` passes; 1,200 s
/// for blend), with room for what follows the cancel.
pub const FUZZ_DEADLINE: std::time::Duration = std::time::Duration::from_secs(450);

/// One fuzz case's work: the calls it runs share one [`FUZZ_BUDGET`], and
/// a watchdog cancels them at [`FUZZ_DEADLINE`]. A cancel isn't
/// deterministic, but a fuzz case needn't be: a runaway ends as a typed
/// refusal (`Cancelled` or `BudgetExceeded`), never the target's timeout.
pub struct FuzzCase {
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
    spent: std::sync::atomic::AtomicU64,
}

impl FuzzCase {
    /// Runs one call under what is left of the case's budget, and counts
    /// what it spent against the case.
    pub fn run<T>(&self, call: impl FnOnce(&ryukei::work::Work) -> T) -> T {
        use std::sync::atomic::Ordering;
        let left = FUZZ_BUDGET.saturating_sub(self.spent.load(Ordering::Relaxed));
        let work = ryukei::work::Work::unlimited()
            .with_cancel(&self.cancel)
            .with_budget(left);
        let out = call(&work);
        self.spent.fetch_add(work.spent(), Ordering::Relaxed);
        out
    }

    /// The units the case's calls have spent so far.
    pub fn spent(&self) -> u64 {
        self.spent.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The flag the case's watchdog sets at its deadline, for callers
    /// whose cancels take an `Arc` (ryucad's `Job`): a cancel stops their
    /// kernel calls as it stops this case's own.
    pub fn cancel_flag(&self) -> std::sync::Arc<std::sync::atomic::AtomicBool> {
        self.cancel.clone()
    }
}

/// Runs one fuzz case with its watchdog; prints the units it spent when
/// `RYUKEI_FUZZ_UNITS` is set, for calibrating [`FUZZ_BUDGET`]. The
/// deadline is [`FUZZ_DEADLINE`], or `RYUKEI_FUZZ_DEADLINE_S` seconds when
/// that is set: for measuring how soon a cancel stops a case (plan 30.D),
/// which it then prints. Only this test crate reads it; never the kernel.
pub fn fuzz_case<R>(case: impl FnOnce(&FuzzCase) -> R) -> R {
    let deadline = std::env::var("RYUKEI_FUZZ_DEADLINE_S")
        .ok()
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|s| s.is_finite() && *s >= 0.0)
        .map_or(FUZZ_DEADLINE, std::time::Duration::from_secs_f64);
    fuzz_case_within(deadline, case)
}

/// [`fuzz_case`] with another deadline.
pub fn fuzz_case_within<R>(deadline: std::time::Duration, case: impl FnOnce(&FuzzCase) -> R) -> R {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::mpsc::{RecvTimeoutError, channel};
    let c = FuzzCase {
        cancel: std::sync::Arc::new(AtomicBool::new(false)),
        spent: AtomicU64::new(0),
    };
    let (done, wait) = channel::<()>();
    let fired = std::sync::Mutex::new(None::<std::time::Instant>);
    let out = std::thread::scope(|s| {
        let cancel = &c.cancel;
        let fired = &fired;
        s.spawn(move || {
            if wait.recv_timeout(deadline) == Err(RecvTimeoutError::Timeout) {
                cancel.store(true, Ordering::Relaxed);
                *fired.lock().expect("unpoisoned") = Some(std::time::Instant::now());
                if std::env::var_os("RYUKEI_FUZZ_DEADLINE_S").is_some() {
                    eprintln!("cancelled at the deadline");
                }
            }
        });
        let out = case(&c);
        if std::env::var_os("RYUKEI_FUZZ_DEADLINE_S").is_some()
            && let Some(at) = *fired.lock().expect("unpoisoned")
        {
            eprintln!("cancel latency {:.3} s", at.elapsed().as_secs_f64());
        }
        drop(done);
        out
    });
    if std::env::var_os("RYUKEI_FUZZ_UNITS").is_some() {
        eprintln!("units {}", c.spent());
    }
    out
}

#[cfg(test)]
mod fuzz_case_tests {
    use super::*;
    use ryukei::geom::Rigid;
    use ryukei::mesh::{BodyMesh, MeshParams, tessellate_with};
    use ryukei::name::OpKey;
    use ryukei::primitive::cylinder;

    fn spend(w: &ryukei::work::Work) -> Result<BodyMesh, ryukei::Error> {
        let (b, _) = cylinder(OpKey(1), 0.01, 0.02, &Rigid::IDENTITY).expect("a rod");
        tessellate_with(&b, &MeshParams::new(1e-5, 0.2), w)
    }

    #[test]
    fn a_case_shares_one_budget_between_its_calls() {
        let one = fuzz_case(|c| {
            c.run(spend).expect("meshes");
            c.spent()
        });
        assert!(one > 0);
        let both = fuzz_case(|c| {
            c.run(spend).expect("meshes");
            c.run(spend).expect("meshes");
            c.spent()
        });
        assert_eq!(both, 2 * one);
        // The second call gets only what the first left.
        fuzz_case(|c| {
            c.spent
                .store(FUZZ_BUDGET - one + 1, std::sync::atomic::Ordering::Relaxed);
            assert!(matches!(
                c.run(spend),
                Err(ryukei::Error::BudgetExceeded { .. })
            ));
        });
    }

    #[test]
    fn the_shared_flag_is_the_watchdogs() {
        use std::sync::atomic::Ordering;
        let flag = fuzz_case_within(std::time::Duration::from_millis(10), |c| {
            let f = c.cancel_flag();
            let start = std::time::Instant::now();
            while !f.load(Ordering::Relaxed) {
                assert!(start.elapsed().as_secs() < 10, "never cancelled");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            f
        });
        assert!(flag.load(Ordering::Relaxed));
    }

    #[test]
    fn a_case_past_its_deadline_is_cancelled() {
        let r = fuzz_case_within(std::time::Duration::ZERO, |c| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            c.run(spend)
        });
        assert!(matches!(r, Err(ryukei::Error::Cancelled)), "{r:?}");
    }
}

pub mod along_bytes;
pub mod blend_bytes;
pub mod boolean_bytes;
pub mod crossing;
pub mod domes;
pub mod edit_bytes;
pub mod euler_script;
pub mod exact;
pub mod folds;
mod golden;
pub mod heal_bytes;
pub mod held_seams;
mod lcg;
pub mod mesh;
pub mod near_boxes;
pub mod near_room;
pub mod nurbs;
pub mod nurbs_bytes;
pub mod nurbs_race;
pub mod offset_bytes;
pub mod partial_deletes;
pub mod pinned_faces;
pub mod prisms;
pub mod projection;
pub mod race;
pub mod rekeyed;
pub mod released_pin;
pub mod right;
pub mod rings;
pub mod ruled_pin;
pub mod sheet_bytes;
pub mod sheet_metal;
pub mod sheet_metal_bytes;
pub mod slit_seeds;
pub mod sweep_bytes;
pub mod thin_walls;
pub mod tolerant_bytes;
pub mod tweak_bytes;

pub use golden::{Golden, Section, unversioned};
pub use lcg::Lcg;
