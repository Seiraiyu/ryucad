//! Phase timers for views (ryukei 31.E, #608): where a hidden-line view's
//! seconds go, by phase, summed over every thread. Only with the
//! `view-times` feature, which is never on in a release; without it
//! [`timed`] is its closure and nothing is read. No result depends on a
//! timer.
//!
//! Phases nest and are timed inclusively: `LiftBound` is inside `Lift`,
//! `Meet` inside `Events`.

/// A phase of a view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Tracing a silhouette (`sheet_trace::trace_contour`).
    Trace,
    /// Lifting a silhouette's span (`fit::fit_along_from`).
    Lift,
    /// The lift's bound against the surface (inside `Lift`).
    LiftBound,
    /// A fitted span's bound against `F = 0` (`contour::bounds`).
    FBound,
    /// Where image pieces meet (`project::events`).
    Events,
    /// One pair of image stretches met (inside `Events`).
    Meet,
    /// Rays towards the viewer counted (`project::rays`).
    Rays,
}

/// Every phase, in report order.
pub const PHASES: [Phase; 7] = [
    Phase::Trace,
    Phase::Lift,
    Phase::LiftBound,
    Phase::FBound,
    Phase::Events,
    Phase::Meet,
    Phase::Rays,
];

#[cfg(feature = "view-times")]
mod on {
    use std::sync::atomic::{AtomicU64, Ordering};

    pub(super) static NANOS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];
    pub(super) static CALLS: [AtomicU64; 7] = [const { AtomicU64::new(0) }; 7];

    pub(super) fn add(i: usize, nanos: u64) {
        NANOS[i].fetch_add(nanos, Ordering::Relaxed);
        CALLS[i].fetch_add(1, Ordering::Relaxed);
    }

    pub(super) fn take(i: usize) -> (u64, u64) {
        (
            NANOS[i].swap(0, Ordering::Relaxed),
            CALLS[i].swap(0, Ordering::Relaxed),
        )
    }
}

/// `f`, its time added to phase `p` under `view-times`.
#[inline(always)]
pub fn timed<T>(p: Phase, f: impl FnOnce() -> T) -> T {
    #[cfg(feature = "view-times")]
    {
        let start = std::time::Instant::now();
        let out = f();
        on::add(p as usize, start.elapsed().as_nanos() as u64);
        out
    }
    #[cfg(not(feature = "view-times"))]
    {
        let _ = p;
        f()
    }
}

/// Each phase's seconds and calls since the last `take`, which resets
/// them: zeros without `view-times`.
pub fn take() -> [(Phase, f64, u64); 7] {
    PHASES.map(|p| {
        #[cfg(feature = "view-times")]
        {
            let (nanos, calls) = on::take(p as usize);
            (p, nanos as f64 * 1e-9, calls)
        }
        #[cfg(not(feature = "view-times"))]
        {
            (p, 0.0, 0)
        }
    })
}

/// Point-in-face ray counts (ryukei 36.B, #2066): rays cast, pcurve
/// pieces looked at, pieces past the ray's box, and pieces whose roots
/// were isolated, summed over every thread since the last [`take_rays`].
/// Only with the `ray-counts` feature, never on in a release; without it
/// nothing is counted and [`take_rays`] gives zeros. No result depends on
/// a count.
#[cfg(feature = "ray-counts")]
static RAYS: [std::sync::atomic::AtomicU64; 4] =
    [const { std::sync::atomic::AtomicU64::new(0) }; 4];

/// Which count [`count_ray`] adds to.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ray {
    Cast = 0,
    Piece = 1,
    InBox = 2,
    Roots = 3,
}

#[inline]
pub(crate) fn count_ray(_r: Ray) {
    #[cfg(feature = "ray-counts")]
    RAYS[_r as usize].fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// The counts since the last call, `[cast, pieces, in box, roots]`, and
/// zeros them.
pub fn take_rays() -> [u64; 4] {
    #[cfg(feature = "ray-counts")]
    {
        RAYS.each_ref()
            .map(|a| a.swap(0, std::sync::atomic::Ordering::Relaxed))
    }
    #[cfg(not(feature = "ray-counts"))]
    {
        [0; 4]
    }
}

#[cfg(all(test, feature = "view-times"))]
mod tests {
    use super::*;
    use crate::geom::{Rigid, Vector3};
    use crate::name::OpKey;
    use crate::primitive;
    use crate::project::{Placed, View, ViewOptions, view};

    #[test]
    fn phases_add_up() {
        // A torus askew: its silhouette is traced and fitted.
        let t = Rigid::rotation(Vector3::new(1.0, 2.0, 0.5).normalize().unwrap(), 0.7);
        let body = primitive::torus(OpKey(1), 2.0, 0.5, &t).unwrap().0;
        let v = View::new(Vector3::new(1.0, -1.0, 1.0), Vector3::new(1.0, 1.0, 0.0)).unwrap();
        let _ = take();
        view(
            &[Placed {
                body: &body,
                place: Rigid::IDENTITY,
            }],
            &v,
            &ViewOptions::default(),
        )
        .unwrap();
        let got = take();
        for p in [Phase::Trace, Phase::Lift, Phase::FBound, Phase::Events] {
            let (_, s, n) = got.iter().find(|x| x.0 == p).copied().unwrap();
            assert!(s > 0.0 && n > 0, "{p:?}: {s} s, {n} calls");
        }
    }
}
