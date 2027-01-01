//! Scratch: the window over the kept 100,000-body project on a real card,
//! offscreen: its load (#2474, #2824), hovering (#2537) and an agent's
//! writes beside it (#2612). Nothing here ships.
mod common;
use common::ryucad;
use eframe::egui;
use egui_kittest::Harness;
use ryucad::proto::Request;
use ryucad::view::{self, StandardView};
use ryucad_app::core::{clock, pick};
use ryucad_app::ui::app::App;
use serde_json::json;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1e3
}
fn say(what: &str, mut v: Vec<f64>) {
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
    println!(
        "{what}: n {} median {:.2} p95 {:.2} p99 {:.2} worst {:.2} ms",
        v.len(),
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0)
    );
}

#[test]
#[ignore = "scratch"]
fn card() {
    println!("ADAPTER {:?}", common::gpu().unwrap().0.get_info());
    let k = std::path::PathBuf::from(std::env::var_os("ZZ_DIR").unwrap());
    // First: it points the cache at an emptied folder of its own.
    let exe = ryucad();
    // SAFETY: before this test starts a daemon; it runs alone.
    unsafe { std::env::set_var("RYUCAD_CACHE_DIR", k.join("cache")) };
    let root = k.join("p");
    let (r2, t) = (root.clone(), Instant::now());
    let mut h: Harness<'static, App> = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&r2), exe));
    // The load.
    let (mut last, mut at, mut late) = (String::new(), Instant::now(), 0);
    let (mut first, mut full) = (None, None);
    let (mut frames, mut picker, mut tree) = (Vec::new(), Vec::new(), Vec::new());
    loop {
        assert!(t.elapsed() < Duration::from_secs(900), "not loaded");
        let f = Instant::now();
        h.step();
        let f = ms(f.elapsed());
        let ws = &h.state().opened().ws;
        let m = &ws.model;
        if !m.meshes.is_empty() {
            first.get_or_insert(t.elapsed());
            frames.push(f);
            picker.push(ms(clock::last().own("picker")));
            tree.push(ms(clock::last().own("tree")));
            if f > 100.0 {
                let mut p: Vec<(&str, f64)> = (clock::PHASES.iter())
                    .map(|(n, _)| (*n, ms(clock::last().own(n))))
                    .filter(|p| p.1 > 5.0)
                    .collect();
                p.sort_by(|a, b| b.1.total_cmp(&a.1));
                println!("FRAME {f:.0} ms at {} bodies: {p:.0?}", m.meshes.len());
            }
        }
        let all = m.parts.get("root").is_some_and(|r| {
            !r.solids.is_empty()
                && (r.solids.iter())
                    .all(|s| m.meshes.contains_key(&("root".to_owned(), s.id.clone())))
        });
        if all {
            full.get_or_insert(t.elapsed());
            if ws.idle() {
                break;
            }
        }
        let now = ws.waiting_on();
        let now = now.split("; doctor due").next().unwrap().to_owned();
        if now != last {
            (last, at, late) = (now, Instant::now(), 0);
        } else if at.elapsed().as_secs() >= 10 * (late + 1) {
            late += 1;
            let short: String = last.chars().take(300).collect();
            let n = m.meshes.len();
            println!("LATE {} s, {n} bodies, waiting: {short}", 10 * late);
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    println!(
        "LOAD first {:.1} s, all {:.1} s, idle {:.1} s",
        first.unwrap().as_secs_f64(),
        full.unwrap().as_secs_f64(),
        t.elapsed().as_secs_f64()
    );
    println!(
        "LOAD picker {:.0} ms, tree {:.0} ms",
        picker.iter().sum::<f64>(),
        tree.iter().sum::<f64>()
    );
    say("LOAD frame", frames);
    say("LOAD picker step", picker);
    say("LOAD tree step", tree);
    // Hovering: the whole, and a sub-assembly, framed as zz_pick frames them.
    let o = h.state_mut().opened_mut();
    let p = pick::Picker::of(&o.ws.model, false);
    let all: Vec<_> = (p.seen(|_, _| ryucad_app::core::nav::Sight::Partly).iter())
        .map(|b| (b.key.1.clone(), b.lo, b.hi))
        .collect();
    let of = |s: &str| s.split('/').take(2).collect::<Vec<_>>().join("/");
    let sub = of(&all[all.len() / 2].0);
    for (name, v, one) in [
        ("whole Iso", StandardView::Iso, false),
        ("whole Front", StandardView::Front, false),
        ("sub Iso", StandardView::Iso, true),
        ("sub Front", StandardView::Front, true),
        ("sub Right", StandardView::Right, true),
    ] {
        let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
        for (_, l, u) in all.iter().filter(|b| !one || of(&b.0) == sub) {
            for k in 0..3 {
                lo[k] = lo[k].min(l[k]);
                hi[k] = hi[k].max(u[k]);
            }
        }
        h.state_mut().opened_mut().view.nav.camera =
            view::frame(lo, hi, v, view::DEFAULT_PROJECTION);
        // Until what it asks for has come.
        let (mut quiet, s) = (0, Instant::now());
        while quiet < 30 && s.elapsed() < Duration::from_secs(120) {
            h.step();
            quiet = if h.state().opened().ws.idle() {
                quiet + 1
            } else {
                0
            };
            std::thread::sleep(Duration::from_millis(3));
        }
        let mut still = Vec::new();
        for _ in 0..60 {
            let f = Instant::now();
            h.step();
            still.push(ms(f.elapsed()));
        }
        let (mut moving, mut hits, picks) = (Vec::new(), 0, pick::picks());
        for i in 0..200 {
            // Over the middle of the window, in steps of a hand's move.
            let a = i as f32 * 0.37;
            let r = 20.0 + i as f32 * 1.2;
            h.hover_at(egui::pos2(900.0 + r * a.cos(), 540.0 + r * a.sin()));
            let f = Instant::now();
            h.step();
            moving.push(ms(f.elapsed()));
            hits += usize::from(h.state().opened().view.hover.is_some());
        }
        println!(
            "HOVER {name}: {} picks, {hits} on something",
            pick::picks() - picks
        );
        say(&format!("HOVER {name} still"), still);
        say(&format!("HOVER {name} moving"), moving);
    }
    // An agent's reads and writes beside the window.
    let done = Arc::new(AtomicBool::new(false));
    let agent = {
        let done = done.clone();
        std::thread::spawn(move || {
            let call = |m: &str, p| {
                let mut c = exe.connect(&root).unwrap();
                c.hello(Some("zz")).unwrap().unwrap();
                c.call(&Request::from_rpc(m, Some(p)).unwrap()).unwrap()
            };
            // There already on a later round.
            let _ = call("part.create", json!({"part": "zz-agent"}));
            let _ = call(
                "feature.add",
                json!({"part": "zz-agent", "type": "box", "id": "b",
                    "params": {"x": 10, "y": 10, "z": 10}}),
            );
            let (mut read, mut wrote, mut seed) = (Vec::new(), Vec::new(), 0x2612u64);
            for n in 0..100 {
                for write in [false, true] {
                    let t = Instant::now();
                    if write {
                        let p = json!({"part": "zz-agent", "id": "b", "params": {"x": 11 + n % 7}});
                        call("feature.edit", p).unwrap();
                        wrote.push(ms(t.elapsed()));
                    } else {
                        call("feature.list", json!({"part": "zz-agent"})).unwrap();
                        read.push(ms(t.elapsed()));
                    }
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    std::thread::sleep(Duration::from_millis(seed % 301));
                }
            }
            say("AGENT read", read);
            say("AGENT write", wrote);
            done.store(true, Ordering::SeqCst);
        })
    };
    let mut frames = Vec::new();
    while !agent.is_finished() {
        let f = Instant::now();
        h.step();
        frames.push(ms(f.elapsed()));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(done.load(Ordering::SeqCst), "the agent failed");
    agent.join().unwrap();
    say("AGENT window frame", frames);
    println!(
        "ERRORS {:?}",
        h.state()
            .opened()
            .ws
            .errors
            .iter()
            .take(3)
            .collect::<Vec<_>>()
    );
    println!("DONE");
}
