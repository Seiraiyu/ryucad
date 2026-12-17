//! Design 1144's bar, release only: a 1,000-element RC ladder's
//! transient (500 resistors and 500 capacitors driven by a step), read,
//! flattened and run from text. With `RYUSPICE_BARS=1` the bar is
//! asserted as it is, else ten times looser (a shared CI runner is no
//! measuring instrument). Run with `--nocapture` to see the time.

use ryu_spice::core::Work;
use ryu_spice::sim::run_netlist;
use std::time::{Duration, Instant};

/// The bar, in milliseconds: set from a first measurement on a quiet
/// machine (`RYUSPICE_BARS=1 cargo test -p ryu-spice --release --test
/// bar -- --nocapture` prints the time), with headroom, and recorded
/// with the machine it was measured on.
///
/// Measured 2026-12-10 on cox-worker-5 (Intel Core Ultra 7 265KF, 8 CPUs
/// in the container, 32 GB; load 0.30), release, unpinned, at 9d98ee014:
/// 11.92, 12.04 and 11.90 ms (124 points, v(n500) ending at 0.5246 V).
/// Twice the slowest, rounded up to the next 10 ms.
const BAR_MS: Option<u64> = Some(30);

/// Whether this machine is set aside for measuring (`RYUSPICE_BARS=1`).
fn strict() -> bool {
    std::env::var("RYUSPICE_BARS").is_ok_and(|v| v == "1")
}

/// An RC ladder of `stages` resistors and as many capacitors, driven by
/// a step, run for 100 µs (the ladder's Elmore delay is 125 µs).
fn ladder(stages: usize) -> String {
    let mut t = String::from("ladder\nV1 n0 0 PULSE(0 1 0 1n 1n 1 2)\n");
    for k in 1..=stages {
        t.push_str(&format!("R{k} n{} n{k} 1k\nC{k} n{k} 0 1p\n", k - 1));
    }
    t.push_str(".tran 1u 100u\n");
    t
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryu-spice --release --test bar"
)]
fn a_1000_element_rc_ladders_transient_meets_its_bar() {
    let text = ladder(500);
    let start = Instant::now();
    let w = run_netlist(text.as_bytes(), &|_, _| None, &Work::default()).unwrap();
    let took = start.elapsed();
    let far = w[0].real("v(n500)").unwrap();
    println!(
        "1,000-element RC ladder's transient: {took:?}, {} points, v(n500) ends at {:.4} V",
        w[0].x.len(),
        far.last().unwrap()
    );
    let bar = BAR_MS.expect(
        "BAR_MS is unset: measure it on a quiet machine with RYUSPICE_BARS=1 cargo test \
         -p ryu-spice --release --test bar -- --nocapture, and set it with headroom",
    );
    let want = Duration::from_millis(if strict() { bar } else { 10 * bar });
    assert!(took < want, "{took:?} against {want:?}");
}
