//! The race's hidden-line views profiled by phase (ryukei 31.E, #608):
//! the race bodies of `projection.rs`' race, ryukei only, on one thread,
//! each phase's seconds and calls (`ryukei::timing`, inclusive: `Lift`
//! holds `LiftBound`, `Events` holds `Meet`) and the slowest bodies.
//! Each drawn body's image lengths (visible, hidden, uncertain) are summed
//! and, with `RACE_PROFILE_OUT=<file>`, written one line a body, so two
//! commits' views can be compared (31.E's goldens rule: bits may move,
//! kinds and certificates not).
//! A measuring tool: it asserts nothing. Run with
//! `cargo test -p ryukei-bench --features view-times --release --test
//! race_profile -- --ignored --nocapture`.

use ryukei::geom::{Rigid, Vector3};
use ryukei::project::{Placed, ViewOptions, view};
use ryukei::timing;
use ryukei_testkit::projection::{lengths, look};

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
    let (mut visible, mut hidden, mut uncertain) = (0.0, 0.0, 0.0);
    let mut lines = String::new();
    for (i, body) in bodies.iter().enumerate() {
        let placed = [Placed {
            body,
            place: Rigid::IDENTITY,
        }];
        eprintln!("BODY {i}");
        let t = std::time::Instant::now();
        let got = pool.install(|| view(&placed, &v, &ViewOptions::default()));
        let s = t.elapsed().as_secs_f64();
        let phases = timing::take();
        for (k, (_, ps, n)) in phases.iter().enumerate() {
            total[k] += ps;
            calls[k] += n;
        }
        match got {
            Ok(p) => {
                drawn += 1;
                all += s;
                let l = lengths(&p);
                let (vi, hi) = (l.visible.iter().sum::<f64>(), l.hidden.iter().sum::<f64>());
                visible += vi;
                hidden += hi;
                uncertain += l.uncertain;
                lines.push_str(&format!(
                    "{i} {} {vi:.9e} {hi:.9e} {:.9e}\n",
                    p.pieces.len(),
                    l.uncertain
                ));
            }
            Err(e) => refused.push((i, format!("{e:?}"), s)),
        }
        rows.push((s, i, phases));
    }
    println!("race profile: {drawn} drawn in {all:.3} s, refused {refused:?}");
    println!("lengths: visible {visible:.6}, hidden {hidden:.6}, uncertain {uncertain:.6e}");
    if let Ok(path) = std::env::var("RACE_PROFILE_OUT") {
        std::fs::write(path, lines).unwrap();
    }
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
