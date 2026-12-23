//! The race's hidden-line views profiled by phase (ryukei 31.E, #608):
//! the race bodies of `projection.rs`' race, ryukei only, on one thread,
//! each phase's seconds and calls (`ryukei::timing`, inclusive: `Lift`
//! holds `LiftBound`, `Events` holds `Meet`) and the slowest bodies.
//! A measuring tool: it asserts nothing. Run with
//! `cargo test -p ryukei-bench --features view-times --release --test
//! race_profile -- --ignored --nocapture`.

use ryukei::geom::{Rigid, Vector3};
use ryukei::project::{Placed, ViewOptions, view};
use ryukei::timing;
use ryukei_testkit::projection::look;

#[test]
#[ignore = "minutes: a measuring tool"]
fn the_race_profiled() {
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap();
    let v = look(Vector3::new(1.0, -1.0, 1.0));
    let bodies = ryukei_testkit::race::bodies(200);
    let _ = timing::take();
    let mut total = [0.0f64; 7];
    let mut calls = [0u64; 7];
    let mut rows = Vec::new();
    let (mut drawn, mut refused, mut all) = (0, Vec::new(), 0.0);
    for (i, body) in bodies.iter().enumerate() {
        let placed = [Placed {
            body,
            place: Rigid::IDENTITY,
        }];
        let t = std::time::Instant::now();
        let got = pool.install(|| view(&placed, &v, &ViewOptions::default()));
        let s = t.elapsed().as_secs_f64();
        let phases = timing::take();
        for (k, (_, ps, n)) in phases.iter().enumerate() {
            total[k] += ps;
            calls[k] += n;
        }
        match got {
            Ok(_) => {
                drawn += 1;
                all += s;
            }
            Err(e) => refused.push((i, format!("{e:?}"), s)),
        }
        rows.push((s, i, phases));
    }
    println!("race profile: {drawn} drawn in {all:.3} s, refused {refused:?}");
    for (k, p) in timing::PHASES.iter().enumerate() {
        println!(
            "  {:<10} {:>10.3} s {:>10} calls",
            format!("{p:?}"),
            total[k],
            calls[k]
        );
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    println!("slowest bodies:");
    for (s, i, phases) in rows.iter().take(12) {
        let split: Vec<String> = phases
            .iter()
            .filter(|x| x.1 > 0.0)
            .map(|(p, ps, _)| format!("{p:?} {ps:.2}"))
            .collect();
        println!("  body {i:>3}: {s:>8.3} s  {}", split.join(", "));
    }
}
