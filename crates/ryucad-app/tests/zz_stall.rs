//! Scratch (#2824): loads the kept 100,000-body project and says what the
//! window waits for whenever nothing has come for ten seconds.
mod common;
use common::ryucad;
use eframe::egui;
use egui_kittest::Harness;
use ryucad_app::ui::app::App;
use std::time::{Duration, Instant};

#[test]
fn stall() {
    assert!(common::gpu().is_some());
    let k = std::path::PathBuf::from(std::env::var_os("RYUCAD_SCALE_KEEP").unwrap());
    // First: it points the cache at an emptied folder of its own.
    let exe = ryucad();
    if std::env::var_os("ZZ_COLD").is_none() {
        // SAFETY: before this test starts a daemon; it runs alone.
        unsafe { std::env::set_var("RYUCAD_CACHE_DIR", k.join("cache")) };
    }
    let root = k.join("p");
    let mut h: Harness<'static, App> = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), exe));
    let t = Instant::now();
    let (mut last, mut at, mut said) = (String::new(), Instant::now(), 0u64);
    let mut first = None;
    let mut full = None;
    loop {
        assert!(t.elapsed() < Duration::from_secs(900), "not loaded");
        h.step();
        let ws = &h.state().opened().ws;
        let m = &ws.model;
        let bodies = m.meshes.len();
        if bodies > 0 && first.is_none() {
            first = Some(t.elapsed());
        }
        let all = m.parts.get("root").is_some_and(|r| {
            !r.solids.is_empty()
                && (r.solids.iter())
                    .all(|s| m.meshes.contains_key(&("root".to_owned(), s.id.clone())))
        });
        if all && full.is_none() {
            full = Some(t.elapsed());
        }
        if all && ws.idle() {
            break;
        }
        let now = ws.waiting_on();
        let now = now.split("; doctor due").next().unwrap().to_owned();
        if now != last {
            if said > 0 {
                println!(
                    "CAME after {:.1} s at {:.1} s",
                    at.elapsed().as_secs_f64(),
                    t.elapsed().as_secs_f64()
                );
            }
            (last, at, said) = (now, Instant::now(), 0);
        } else if at.elapsed().as_secs() >= 10 * (said + 1) {
            said += 1;
            let short: String = last.chars().take(300).collect();
            println!(
                "LATE {} s at {:.1} s, {bodies} bodies, {} first, {} finer asked: {} waiting: {short}",
                10 * said,
                t.elapsed().as_secs_f64(),
                m.mesh_requests,
                m.level_requests,
                last.matches("Model(").count(),
            );
            // What the watcher looks at the daemon on.
            if said == 1 || said == 3 {
                std::fs::write(std::env::var_os("ZZ_MARK").unwrap(), bodies.to_string()).unwrap();
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    println!(
        "DONE first {:.1} s, all in place {:.1} s, idle {:.1} s",
        first.unwrap().as_secs_f64(),
        full.unwrap().as_secs_f64(),
        t.elapsed().as_secs_f64()
    );
}
