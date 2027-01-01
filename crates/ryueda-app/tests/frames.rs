//! Design 519's window bars, release only (ignored otherwise; strict with
//! RYUEDA_BARS=1, ten times looser without): a 500-part sheet at 60
//! frames a second on a hardware adapter, a pick seen by another window
//! and the agent within 200 ms, and the app's size and start. Design
//! 1035's board bars: the scale board panned at 60 frames a second, and an
//! agent's track drawn within 300 ms of its write. Design 1361's 3D bars
//! (ryueda 19.F): the scale board in 3D with its placeholders, and the
//! buck in 3D with its models meshed, each turned at 60 frames a second.

mod common;

#[path = "../../ryueda/tests/support/board_gen.rs"]
mod board_gen;

use board_gen::generated;

use common::{agent, daemon, gpu};
use eframe::egui;
use eframe::egui_wgpu::{RenderState, ScreenDescriptor};
use egui_kittest::kittest::Queryable;
use egui_kittest::wgpu::WgpuTestRenderer;
use egui_kittest::{Harness, TestRenderer};
use ryueda_app::core::merge::{Batch, rows};
use ryueda_app::ui::app::App;
use serde_json::json;
use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

fn strict() -> bool {
    std::env::var_os("RYUEDA_BARS").is_some()
}

fn bar(d: Duration) -> Duration {
    if strict() { d } else { d * 10 }
}

/// One channel of 500 resistors, laid out: block `ch`, in a folder of the
/// caller's own (#1097: the two bars ran in parallel on one).
fn five_hundred(name: &str) -> PathBuf {
    let root = common::shared().join(name);
    let _ = std::fs::remove_dir_all(&root);
    generated::write(&root, 1, 500);
    let root = std::fs::canonicalize(root).unwrap();
    agent(&root, "layout", json!({"block": "ch"}));
    root
}

/// egui_kittest's own setup (`.wgpu()`) prefers a CPU adapter: on a
/// machine with both, the window drew on lavapipe while the bars named
/// the hardware adapter `ui::smoke::headless` found. This one prefers
/// hardware (discrete first), as the app does.
fn hardware_first() -> eframe::egui_wgpu::WgpuSetup {
    use eframe::wgpu::DeviceType;
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup
        .instance_descriptor
        .backends
        .remove(eframe::wgpu::Backends::BROWSER_WEBGPU);
    setup.native_adapter_selector = Some(std::sync::Arc::new(|adapters, _| {
        adapters
            .iter()
            .min_by_key(|a| match a.get_info().device_type {
                DeviceType::DiscreteGpu => 0,
                DeviceType::IntegratedGpu | DeviceType::Other | DeviceType::VirtualGpu => 1,
                DeviceType::Cpu => 2,
            })
            .cloned()
            .ok_or_else(|| "no adapter".to_owned())
    }));
    eframe::egui_wgpu::WgpuSetup::CreateNew(setup)
}

/// A window on `root`, drawn on the adapter [`hardware_first`] picks, and
/// that adapter.
fn window_on(root: &Path, size: egui::Vec2) -> (Harness<'static, App>, eframe::wgpu::AdapterInfo) {
    window_drawn(root, size, WgpuTestRenderer::from_render_state)
}

/// [`window_on`], drawn by the renderer `by` makes.
fn window_drawn<R: TestRenderer + 'static>(
    root: &Path,
    size: egui::Vec2,
    by: impl FnOnce(RenderState) -> R,
) -> (Harness<'static, App>, eframe::wgpu::AdapterInfo) {
    let root = root.to_owned();
    let rs = egui_kittest::wgpu::create_render_state(
        hardware_first(),
        eframe::egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let info = rs.adapter.get_info();
    let h = Harness::builder()
        .with_size(size)
        .renderer(by(rs))
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
    (h, info)
}

fn window(root: &Path, size: egui::Vec2) -> Harness<'static, App> {
    window_on(root, size).0
}

/// Refuses, when the bar is strict, a window drawn on a software adapter.
fn on_hardware(info: &eframe::wgpu::AdapterInfo) {
    if strict() {
        assert_ne!(
            info.device_type,
            eframe::wgpu::DeviceType::Cpu,
            "the bar is for hardware: {} is software",
            info.name
        );
    }
}

fn loaded(h: &mut Harness<'static, App>, block: &str, within: Duration) -> Duration {
    let start = Instant::now();
    while !h
        .state()
        .opened()
        .and_then(|w| w.scene.as_ref())
        .is_some_and(|s| s.block == block)
    {
        assert!(start.elapsed() < within, "no sheet after {within:?}");
        h.step();
    }
    start.elapsed()
}

#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_five_hundred_part_sheet_pans_at_60_frames_a_second() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let root = five_hundred("five-hundred-plain");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    h.state_mut()
        .opened_mut()
        .unwrap()
        .show(Some("ch".into()), None, None);
    loaded(&mut h, "ch", Duration::from_secs(120));
    let rect = h.get_by_label("Schematic sheet").rect();
    let mut times = Vec::new();
    for f in 0..240 {
        let t = f as f32 / 240.0;
        let at = rect.center() + egui::vec2((t * 6.0).sin() * 200.0, (t * 4.0).cos() * 120.0);
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, if f % 60 < 30 { 20.0 } else { -20.0 }),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        let begin = Instant::now();
        h.step();
        let _ = h.render();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    let mut steady = times[10..].to_vec();
    steady.sort_by(f64::total_cmp);
    let median = steady[steady.len() / 2];
    let worst = steady[steady.len() - 1];
    println!(
        "{} ({:?}): 500 parts, median {median:.1} ms ({:.0} fps), worst {worst:.1} ms",
        info.name,
        info.backend,
        1000.0 / median
    );
    if strict() {
        assert!(
            1000.0 / median >= 60.0,
            "{:.0} frames a second",
            1000.0 / median
        );
    }
}

/// ryueda 25.D: a part dragged about the 500-part sheet, its preview and
/// snap on, at design 519's 60 frames a second at the median.
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_drag_on_a_five_hundred_part_sheet_is_60_frames_a_second() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let root = five_hundred("five-hundred-dragged");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    h.state_mut()
        .opened_mut()
        .unwrap()
        .show(Some("ch".into()), None, None);
    loaded(&mut h, "ch", Duration::from_secs(120));
    let end = Instant::now() + Duration::from_secs(60);
    while !h.state().opened().is_some_and(|w| w.idle()) {
        assert!(Instant::now() < end, "never idle");
        h.step();
    }
    let rect = h.get_by_label("Schematic sheet").rect();
    let from = {
        let w = h.state().opened().unwrap();
        let sc = w.scene.as_ref().unwrap();
        let b = sc
            .owners
            .iter()
            .find(|o| o.kind == "component")
            .and_then(|o| o.boxed)
            .unwrap();
        let px = [f64::from(rect.width()), f64::from(rect.height())];
        let q = w
            .camera
            .unwrap()
            .to_screen([(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0], px);
        rect.left_top() + egui::vec2(q[0] as f32, q[1] as f32)
    };
    h.event(egui::Event::PointerMoved(from));
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    let mut times = Vec::new();
    for f in 0..240 {
        let t = f as f32 / 240.0;
        let at = rect.center() + egui::vec2((t * 6.0).sin() * 200.0, (t * 4.0).cos() * 120.0);
        h.event(egui::Event::PointerMoved(at));
        let begin = Instant::now();
        h.step();
        let _ = h.render();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    assert!(h.state().opened().unwrap().dragging(), "still dragging");
    let mut steady = times[10..].to_vec();
    steady.sort_by(f64::total_cmp);
    let median = steady[steady.len() / 2];
    let worst = steady[steady.len() - 1];
    println!(
        "{} ({:?}): a drag on 500 parts, median {median:.1} ms ({:.0} fps), worst {worst:.1} ms",
        info.name,
        info.backend,
        1000.0 / median
    );
    if strict() {
        assert!(
            1000.0 / median >= 60.0,
            "{:.0} frames a second",
            1000.0 / median
        );
    }
}

#[test]
#[ignore = "release: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_pick_is_seen_by_another_window_and_the_agent_within_200_ms() {
    let _one = common::one_at_a_time();
    if !gpu() {
        return;
    }
    let root = common::breakout("round-trip");
    let mut a = window(&root, egui::vec2(1200.0, 800.0));
    let mut b = window(&root, egui::vec2(1200.0, 800.0));
    loaded(&mut a, "breakout", Duration::from_secs(30));
    loaded(&mut b, "breakout", Duration::from_secs(30));
    let me = a.state().opened().unwrap().me().to_owned();
    let start = Instant::now();
    a.state_mut()
        .opened_mut()
        .unwrap()
        .pick(Some("breakout/r1".into()), false);
    let (mut seen_b, mut seen_agent) = (None, None);
    while seen_b.is_none() || seen_agent.is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "never seen");
        a.step();
        b.step();
        if seen_b.is_none()
            && b.state()
                .opened()
                .unwrap()
                .people
                .get(&me)
                .is_some_and(|p| p.selection == ["breakout/r1"])
        {
            seen_b = Some(start.elapsed());
        }
        if seen_agent.is_none()
            && agent(&root, "selection.get", json!({"participant": me}))["selection"]
                == json!(["breakout/r1"])
        {
            seen_agent = Some(start.elapsed());
        }
    }
    let (sb, sa) = (seen_b.unwrap(), seen_agent.unwrap());
    println!("a pick seen by another window in {sb:?}, by the agent in {sa:?}");
    assert!(sb <= bar(Duration::from_millis(200)) && sa <= bar(Duration::from_millis(200)));
}

#[test]
#[ignore = "release: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn the_app_is_no_larger_than_ryucad_s_and_draws_within_two_seconds() {
    let _one = common::one_at_a_time();
    if !gpu() {
        return;
    }
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_ryueda-app"));
    let mine = exe.metadata().unwrap().len();
    let theirs = exe.with_file_name(format!("ryucad-app{}", std::env::consts::EXE_SUFFIX));
    match theirs.metadata() {
        Ok(m) => {
            println!("ryueda-app {mine} bytes, ryucad-app {} bytes", m.len());
            assert!(mine <= m.len(), "ryueda-app is larger than ryucad-app");
        }
        Err(_) => println!("ryueda-app {mine} bytes (build ryucad-app in this profile to compare)"),
    }
    let root = common::breakout("start");
    let start = Instant::now();
    let mut h = window(&root, egui::vec2(1200.0, 800.0));
    loaded(&mut h, "breakout", Duration::from_secs(30));
    let took = start.elapsed();
    println!("a drawn sheet {took:?} after start");
    assert!(took <= bar(Duration::from_secs(2)), "{took:?}");
}

/// Design 688's bar: the 500-part sheet with every owner marked and 100
/// ghosts at 60 frames a second, on a hardware adapter. The marks are put
/// on the scene the window holds: the bar is the window's drawing, not
/// the daemon's compare (its own bar is in ryueda's `bar.rs`).
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_marked_five_hundred_part_sheet_pans_at_60_frames_a_second() {
    use ryueda_app::core::scene::{Diff, DiffColours, Ghost, Item};
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let root = five_hundred("five-hundred-marked");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    h.state_mut()
        .opened_mut()
        .unwrap()
        .show(Some("ch".into()), None, None);
    loaded(&mut h, "ch", Duration::from_secs(120));
    {
        let sc = h.state_mut().opened_mut().unwrap().scene.as_mut().unwrap();
        sc.paper.diff = Some(DiffColours {
            added: egui::Color32::from_rgb(0x1a, 0x7f, 0x37),
            changed: egui::Color32::from_rgb(0x9a, 0x67, 0x00),
            removed: egui::Color32::from_rgb(0xcf, 0x22, 0x2e),
        });
        for o in &mut sc.owners {
            o.mark = Some(Diff::Changed);
        }
        let parts: Vec<Item> = sc
            .items
            .iter()
            .filter(|it| it.owner.is_some_and(|o| sc.owners[o].kind == "component"))
            .take(100)
            .cloned()
            .collect();
        for (i, mut it) in parts.into_iter().enumerate() {
            it.owner = None;
            it.ghost = Some(i);
            sc.ghosts.push(Ghost {
                reference: format!("ch/ghost{i}"),
                kind: "component".into(),
                boxed: None,
            });
            sc.items.insert(i, it);
        }
    }
    let rect = h.get_by_label("Schematic sheet").rect();
    let mut times = Vec::new();
    for f in 0..240 {
        let t = f as f32 / 240.0;
        let at = rect.center() + egui::vec2((t * 6.0).sin() * 200.0, (t * 4.0).cos() * 120.0);
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, if f % 60 < 30 { 20.0 } else { -20.0 }),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        let begin = Instant::now();
        h.step();
        let _ = h.render();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    let mut steady = times[10..].to_vec();
    steady.sort_by(f64::total_cmp);
    let median = steady[steady.len() / 2];
    println!(
        "{} ({:?}): 500 parts marked, 100 ghosts, median {median:.1} ms ({:.0} fps), worst {:.1} ms",
        info.name,
        info.backend,
        1000.0 / median,
        steady[steady.len() - 1]
    );
    if strict() {
        assert!(
            1000.0 / median >= 60.0,
            "{:.0} frames a second",
            1000.0 / median
        );
    }
}

/// What the machine is doing, for the bars' lines.
fn load() -> String {
    std::fs::read_to_string("/proc/loadavg").unwrap_or_else(|_| "unknown".into())
}

#[test]
#[ignore = "release: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn the_conflict_panel_draws_within_2_s_and_a_resolve_within_1_s() {
    let _one = common::one_at_a_time();
    if !gpu() {
        return;
    }
    let (_top, board) = common::merging("bar-conflicts", common::OURS, common::THEIRS);
    // Warm: the daemon has worked the merge out once; the bar is the window's.
    agent(&board, "merge.status", json!({}));
    let clash = |a: &App| {
        a.opened().and_then(|w| w.merge.as_ref()).is_some_and(|m| {
            !m.resolving && m.conflicts().iter().any(|c| c["kind"] == "refdes_clash")
        })
    };
    let start = Instant::now();
    let mut h = window(&board, egui::vec2(1400.0, 900.0));
    while !clash(h.state()) {
        assert!(
            start.elapsed() < bar(Duration::from_secs(2)) * 5,
            "no status"
        );
        h.step();
    }
    h.step();
    let drawn = start.elapsed();
    assert!(h.query_by_label("Conflicts").is_some());
    let row = {
        let m = h.state().opened().unwrap().merge.as_ref().unwrap();
        rows(&m.status)
            .into_iter()
            .find(|r| r.kind == "refdes_clash")
            .unwrap()
    };
    let t = Instant::now();
    h.state_mut()
        .opened_mut()
        .unwrap()
        .resolve(Batch::one(&row, &row.actions[0]));
    let busy = |a: &App| {
        a.opened()
            .and_then(|w| w.merge.as_ref())
            .is_some_and(|m| m.resolving || m.conflict(&row.id).is_some())
    };
    while busy(h.state()) {
        assert!(
            t.elapsed() < bar(Duration::from_secs(1)) * 5,
            "no new status"
        );
        h.step();
    }
    let resolved = t.elapsed();
    eprintln!(
        "the breakout's merge: the panel drawn {drawn:?} after the window opened, a resolve's status in {resolved:?} (load {})",
        load().trim()
    );
    assert!(drawn <= bar(Duration::from_secs(2)), "{drawn:?}");
    assert!(resolved <= bar(Duration::from_secs(1)), "{resolved:?}");
}

/// `board_gen`'s `Spec::scale()` board (5,000 parts, 4 layers, planes),
/// in a folder of the caller's own: the design `d` and its board `main`.
fn scale_board(name: &str) -> PathBuf {
    let root = common::shared().join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    board_gen::write(&root, &board_gen::Spec::scale());
    board_gen::age(&root);
    std::fs::canonicalize(root).unwrap()
}

/// The board the window holds, when it holds one.
fn board_of<'a>(h: &'a Harness<'static, App>) -> Option<&'a ryueda_app::core::board::Board> {
    h.state().opened()?.board.as_ref()?.scene.as_ref()
}

/// The scale board opened in the Board tile (side top, preset All) and
/// drawn: the tile's rect.
fn scale_opened(h: &mut Harness<'static, App>) -> egui::Rect {
    let start = Instant::now();
    while !h.state().opened().is_some_and(|w| w.idle()) {
        assert!(start.elapsed() < Duration::from_secs(300), "never idle");
        h.step();
    }
    h.state_mut().opened_mut().unwrap().show_board("main");
    while !h
        .state()
        .opened()
        .and_then(|w| w.board.as_ref())
        .is_some_and(|b| b.scene.is_some() && b.cut.is_some() && b.camera.is_some())
    {
        assert!(start.elapsed() < Duration::from_secs(300), "no board");
        h.step();
    }
    for _ in 0..4 {
        h.step();
    }
    {
        let b = h.state().opened().unwrap().board.as_ref().unwrap();
        assert_eq!(b.side, ryueda_app::core::board::Side::Top);
        assert_eq!(b.layers.preset, ryueda_app::core::board::Preset::All);
    }
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Board")
    })
    .next()
    .expect("the Board tile")
    .rect()
}

/// Design 1035's bar: the scale board (5,000 parts, 20,000 track
/// segments, 4 layers and their planes) in the Board tile, side top,
/// preset All, panned and zoomed at 60 frames a second on a hardware
/// adapter.
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn the_scale_board_pans_at_sixty_frames() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let root = scale_board("scale-board-pan");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    let rect = scale_opened(&mut h);
    let (owners, vertices) = {
        let b = h.state().opened().unwrap().board.as_ref().unwrap();
        let cut = b.cut.as_ref().unwrap();
        (
            b.scene.as_ref().unwrap().owners.len(),
            cut.layers.values().map(|f| f.len()).sum::<usize>(),
        )
    };
    let mut times = Vec::new();
    for f in 0..240 {
        let t = f as f32 / 240.0;
        let at = rect.center() + egui::vec2((t * 6.0).sin() * 200.0, (t * 4.0).cos() * 120.0);
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, if f % 60 < 30 { 20.0 } else { -20.0 }),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        let begin = Instant::now();
        h.step();
        let _ = h.render();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    let mut steady = times[10..].to_vec();
    steady.sort_by(f64::total_cmp);
    let median = steady[steady.len() / 2];
    let worst = steady[steady.len() - 1];
    println!(
        "{} ({:?}): the scale board, {owners} owners, {vertices} fan vertices, median {median:.1} ms ({:.0} fps), worst {worst:.1} ms (load {})",
        info.name,
        info.backend,
        1000.0 / median,
        load().trim()
    );
    if strict() {
        assert!(
            1000.0 / median >= 60.0,
            "{:.0} frames a second",
            1000.0 / median
        );
    }
}

/// Design 1035's bar: on the scale board in the Board tile, an agent's
/// top track drawn within 300 ms of its write's answer: the frame whose
/// board revision is the write's.
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn an_agents_board_track_write_is_drawn_within_300ms() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let spec = board_gen::Spec::scale();
    let root = scale_board("scale-board-write");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    scale_opened(&mut h);
    let start = Instant::now();
    while !(h.state().opened().is_some_and(|w| w.idle())
        && board_of(&h).is_some_and(|b| b.token.is_some()))
    {
        assert!(start.elapsed() < Duration::from_secs(60), "no token");
        h.step();
    }
    let before = board_of(&h).unwrap().revision.clone();
    let pads = agent(&root, "board.show", json!({"board": "main", "pads": true}))["pads"].clone();
    let p1 = pads
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["occurrence"] == spec.occurrence(1).as_str() && x["number"] == "2")
        .cloned()
        .unwrap();
    let net = p1["net"].as_str().unwrap().to_owned();
    let (x, y) = (p1["at"][0].as_i64().unwrap(), p1["at"][1].as_i64().unwrap());
    let mm = |v: i64| format!("{}mm", v as f64 / 1e6);
    agent(
        &root,
        "board.track.add",
        json!({
            "board": "main",
            "net": net,
            "layer": "top",
            "width": "0.25mm",
            "path": [[mm(x), mm(y + 100_000)], [mm(x + 300_000), mm(y + 100_000)]],
        }),
    );
    let t = Instant::now();
    let mut frames = 0;
    while board_of(&h).is_none_or(|b| b.revision == before) {
        assert!(
            t.elapsed() < bar(Duration::from_millis(300)) * 10,
            "never redrawn"
        );
        h.step();
        let _ = h.render();
        frames += 1;
    }
    let drawn = t.elapsed();
    let asked = h
        .state()
        .opened()
        .unwrap()
        .board
        .as_ref()
        .unwrap()
        .asked
        .clone()
        .unwrap();
    println!(
        "{} ({:?}): the scale board, an agent's track drawn {drawn:?} after its write's answer, {frames} frames, asked since: {} (load {})",
        info.name,
        info.backend,
        asked["since"].is_string(),
        load().trim()
    );
    assert!(drawn <= bar(Duration::from_millis(300)), "{drawn:?}");
}

/// Design 1361's comment bar (ryueda 19.A): a person's comment posted in
/// one window is listed by the agent and drawn in another window within
/// 200 ms, and an agent's reply reaches the first window within 200 ms,
/// over the buck's board.
#[test]
#[ignore = "release: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_comment_reaches_the_agent_and_another_window_within_200_ms() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let root = common::buck_board("comment-round-trip");
    let (mut a, info) = window_on(&root, egui::vec2(1200.0, 800.0));
    on_hardware(&info);
    let mut b = window(&root, egui::vec2(1200.0, 800.0));
    loaded(&mut a, "buck", Duration::from_secs(60));
    loaded(&mut b, "buck", Duration::from_secs(60));
    let c7 = format!("{}:C7", common::buck_board::BOARD);
    {
        let w = a.state_mut().opened_mut().unwrap();
        w.selection = vec![c7];
        w.comment_on_selection(ryueda_app::core::comments::Type::Request);
        w.comments.draft.as_mut().unwrap().text = "move C7 nearer U1".into();
    }
    let start = Instant::now();
    a.state_mut().opened_mut().unwrap().post_comment();
    let (mut seen_b, mut seen_agent) = (None, None);
    while seen_b.is_none() || seen_agent.is_none() {
        assert!(start.elapsed() < Duration::from_secs(5), "never seen");
        a.step();
        b.step();
        if seen_b.is_none() && !b.state().opened().unwrap().comments.list.is_empty() {
            seen_b = Some(start.elapsed());
        }
        if seen_agent.is_none() && agent(&root, "comment.list", json!({}))["open"] == 1 {
            seen_agent = Some(start.elapsed());
        }
    }
    let id = b.state().opened().unwrap().comments.list[0].id.clone();
    let start = Instant::now();
    agent(
        &root,
        "comment.reply",
        json!({"comment": id, "text": "moving it"}),
    );
    let answered = start.elapsed();
    let mut seen_a = None;
    while seen_a.is_none() {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the reply never came"
        );
        a.step();
        if a.state()
            .opened()
            .unwrap()
            .comments
            .get(&id)
            .is_some_and(|c| !c.replies.is_empty())
        {
            seen_a = Some(start.elapsed());
        }
    }
    let (sb, sa, sr) = (seen_b.unwrap(), seen_agent.unwrap(), seen_a.unwrap());
    println!(
        "{} ({:?}): a comment seen by another window in {sb:?}, by the agent in {sa:?}; the agent's reply in the first window {sr:?} ({answered:?} of it the reply's answer) (load {})",
        info.name,
        info.backend,
        load().trim()
    );
    let within = bar(Duration::from_millis(200));
    assert!(sb <= within && sa <= within && sr <= within);
}

/// Design 1361's bar (ryueda 19.B, #1582): on the scale board, a layer
/// stepped (`+`, `-`) or single-layer mode toggled (Shift+S) redraws in
/// one frame (16.7 ms, the median; ten times looser without
/// RYUEDA_BARS) from the held cut, asking the daemon for no scene. The
/// worst frame, a layer's edges first cut, is reported.
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_layer_step_on_the_scale_board_is_one_frame() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let root = scale_board("scale-board-layers");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    scale_opened(&mut h);
    let asked = |h: &Harness<'static, App>| {
        h.state()
            .opened()
            .unwrap()
            .board
            .as_ref()
            .unwrap()
            .asked
            .clone()
    };
    let before = asked(&h);
    let owners = board_of(&h).unwrap().owners.len();
    let mut times = Vec::new();
    for f in 0..48 {
        match f % 6 {
            0 => h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::S),
            1 | 2 => h.key_press(egui::Key::Plus),
            _ => h.key_press(egui::Key::Minus),
        }
        let begin = Instant::now();
        h.step();
        let _ = h.render();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    assert_eq!(asked(&h), before, "a scene was asked");
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    let worst = sorted[sorted.len() - 1];
    println!(
        "{} ({:?}): the scale board's layers stepped, {owners} owners, median {median:.1} ms, worst {worst:.1} ms (load {})",
        info.name,
        info.backend,
        load().trim()
    );
    assert!(
        median <= bar(Duration::from_micros(16_700)).as_secs_f64() * 1e3,
        "median {median:.1} ms"
    );
}

/// The 3D tile opened on the board the Board tile holds, its model built
/// and, when `meshed`, every model's mesh held: the 3D view's rect.
fn opened_3d(h: &mut Harness<'static, App>, meshed: bool) -> egui::Rect {
    let start = Instant::now();
    h.state_mut().opened_mut().unwrap().open_3d();
    while !h.state().opened().is_some_and(|w| {
        let v = &w.view3d;
        v.model.as_ref().is_some_and(|m| {
            !meshed
                || m.parts.iter().filter(|p| !p.models.is_empty()).all(|p| {
                    p.placeholder.is_none()
                        && p.models.iter().all(|i| v.meshes.contains_key(&i.key))
                })
        })
    }) {
        assert!(start.elapsed() < Duration::from_secs(300), "no 3D board");
        h.step();
    }
    for _ in 0..4 {
        h.step();
        let _ = h.render();
    }
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Board in 3D")
    })
    .next()
    .expect("the 3D tile")
    .rect()
}

/// 240 frames of the 3D view turned by a left drag round its middle:
/// each frame's step and render, in milliseconds.
fn turned(h: &mut Harness<'static, App>, rect: egui::Rect) -> Vec<f64> {
    let mid = rect.center();
    h.event(egui::Event::PointerMoved(mid));
    h.event(egui::Event::PointerButton {
        pos: mid,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    let mut times = Vec::new();
    for f in 0..240 {
        let t = f as f32 / 240.0;
        let at = mid + egui::vec2((t * 6.0).sin() * 200.0, (t * 4.0).cos() * 80.0);
        h.event(egui::Event::PointerMoved(at));
        let begin = Instant::now();
        h.step();
        let _ = h.render();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    h.event(egui::Event::PointerButton {
        pos: mid,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    times
}

/// The median and worst of `times` after the first ten frames.
fn steady(times: &[f64]) -> (f64, f64) {
    let mut s = times[10..].to_vec();
    s.sort_by(f64::total_cmp);
    (s[s.len() / 2], s[s.len() - 1])
}

/// Design 1361's bar (ryueda 19.F): the scale board in the 3D tile, every
/// part without a model a placeholder, turned at 60 frames a second on
/// a hardware adapter.
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn the_scale_board_turns_in_3d_at_sixty_frames() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    // SAFETY: under `one_at_a_time`, before the window's daemon starts.
    unsafe { std::env::set_var("RYUCAD_EXE", "/no/such/ryucad") };
    let root = scale_board("scale-board-3d");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    scale_opened(&mut h);
    let rect = opened_3d(&mut h, false);
    let (owners, placeholders) = {
        let w = h.state().opened().unwrap();
        let m = w.view3d.model.as_ref().unwrap();
        (
            w.board
                .as_ref()
                .unwrap()
                .scene
                .as_ref()
                .unwrap()
                .owners
                .len(),
            m.parts.iter().filter(|p| p.placeholder.is_some()).count(),
        )
    };
    let (median, worst) = steady(&turned(&mut h, rect));
    println!(
        "{} ({:?}): the scale board in 3D, {owners} owners, {placeholders} placeholders, median {median:.1} ms ({:.0} fps), worst {worst:.1} ms (load {})",
        info.name,
        info.backend,
        1000.0 / median,
        load().trim()
    );
    if strict() {
        assert!(
            1000.0 / median >= 60.0,
            "{:.0} frames a second",
            1000.0 / median
        );
    }
}

/// Design 1361's bar (ryueda 19.F): the buck in the 3D tile with its
/// models meshed by the built ryucad, turned at 60 frames a second on a
/// hardware adapter.
#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn the_buck_turns_in_3d_with_its_models_at_sixty_frames() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let ryucad = common::ryucad_exe();
    // SAFETY: under `one_at_a_time`, before the window's daemon starts.
    unsafe {
        std::env::set_var("RYUCAD_EXE", &ryucad);
        std::env::set_var("RYUEDA_CACHE_DIR", common::shared().join("cache-buck-3d"));
    }
    let root = common::buck_modelled("buck-3d-frames");
    let (mut h, info) = window_on(&root, egui::vec2(1280.0, 800.0));
    on_hardware(&info);
    let start = Instant::now();
    while !h
        .state()
        .opened()
        .is_some_and(|w| w.idle() && w.nav.boards_of("supply").next().is_some())
    {
        assert!(start.elapsed() < Duration::from_secs(300), "never idle");
        h.step();
    }
    h.state_mut().opened_mut().unwrap().show_board("buck");
    while !h
        .state()
        .opened()
        .and_then(|w| w.board.as_ref())
        .is_some_and(|b| b.scene.is_some())
    {
        assert!(start.elapsed() < Duration::from_secs(300), "no board");
        h.step();
    }
    let rect = opened_3d(&mut h, true);
    let (meshes, triangles) = {
        let v = &h.state().opened().unwrap().view3d;
        (
            v.meshes.len(),
            v.meshes
                .values()
                .map(|m| m.vertices.len() / 3)
                .sum::<usize>(),
        )
    };
    let (median, worst) = steady(&turned(&mut h, rect));
    println!(
        "{} ({:?}): the buck in 3D, {meshes} meshes ({triangles} triangles, by {}), median {median:.1} ms ({:.0} fps), worst {worst:.1} ms (load {})",
        info.name,
        info.backend,
        ryucad.display(),
        1000.0 / median,
        load().trim()
    );
    if strict() {
        assert!(
            1000.0 / median >= 60.0,
            "{:.0} frames a second",
            1000.0 / median
        );
    }
}

/// Draws as egui_kittest's renderer does and waits for the card to finish,
/// but copies the picture back only while `read` is set: a person's window
/// never reads its frames back, and the copy of a 1600 × 1000 picture was
/// much of what the lists' bars timed. Without it, `Harness::render`
/// answers a picture of one pixel.
struct Drawn {
    state: RenderState,
    whole: WgpuTestRenderer,
    read: Rc<Cell<bool>>,
}

impl TestRenderer for Drawn {
    fn setup_eframe(&self, cc: &mut eframe::CreationContext<'_>, frame: &mut eframe::Frame) {
        self.whole.setup_eframe(cc, frame);
    }

    fn handle_delta(&mut self, delta: &mut egui::TexturesDelta) {
        self.whole.handle_delta(delta);
    }

    fn render(
        &mut self,
        ctx: &egui::Context,
        output: &egui::FullOutput,
    ) -> Result<image::RgbaImage, String> {
        use eframe::wgpu;
        if self.read.get() {
            return self.whole.render(ctx, output);
        }
        let (device, queue) = (&self.state.device, &self.state.queue);
        let mut renderer = self.state.renderer.write();
        let size = ctx.content_rect().size() * ctx.pixels_per_point();
        let screen = ScreenDescriptor {
            pixels_per_point: ctx.pixels_per_point(),
            size_in_pixels: [size.x.round() as u32, size.y.round() as u32],
        };
        let shapes = ctx.tessellate(output.shapes.clone(), ctx.pixels_per_point());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let first = renderer.update_buffers(device, queue, &mut encoder, &shapes, &screen);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: screen.size_in_pixels[0],
                height: screen.size_in_pixels[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.state.target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            })
            .forget_lifetime();
        renderer.render(&mut pass, &shapes, &screen);
        // Scratch: a frame slowed on purpose, by the card or the processor.
        let slow = |what: &str| {
            std::env::var(what)
                .ok()
                .and_then(|n| n.parse::<u32>().ok())
                .unwrap_or(0)
        };
        let turns = slow("SLOW_CARD_TURNS");
        if turns > 0 {
            thread_local!(static P: std::cell::OnceCell<wgpu::RenderPipeline> = const { std::cell::OnceCell::new() });
            P.with(|p| {
                pass.set_pipeline(
                    p.get_or_init(|| slow_pipeline(device, self.state.target_format, turns)),
                );
            });
            pass.draw(0..3, 0..1);
        }
        std::thread::sleep(Duration::from_millis(slow("SLOW_CPU_MS").into()));
        drop(pass);
        queue.submit(first.into_iter().chain([encoder.finish()]));
        // The card's own work is the frame's too: wait until it is done.
        let wait = wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(10)),
        };
        device.poll(wait).map_err(|e| e.to_string())?;
        Ok(image::RgbaImage::new(1, 1))
    }
}

/// Scratch: every pixel worked on for `turns` turns.
fn slow_pipeline(
    device: &eframe::wgpu::Device,
    format: eframe::wgpu::TextureFormat,
    turns: u32,
) -> eframe::wgpu::RenderPipeline {
    use eframe::wgpu;
    // Faint leaves the picture as it was; else every pixel shows its sum.
    let faint = std::env::var_os("SLOW_CARD_SHOWN").is_none();
    let shown = if faint {
        "vec4<f32>(x * 0.001, 0.0, 0.0, 0.001)"
    } else {
        "vec4<f32>(fract(x), fract(x * 7.0), 0.5, 1.0)"
    };
    let code = format!(
        "@vertex fn v(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {{
            let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
            return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
        }}
        @fragment fn f(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {{
            var x = p.x;
            for (var i = 0u; i < {turns}u; i = i + 1u) {{ x = sin(x + p.y) * 1.5; }}
            return {shown};
        }}"
    );
    let m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(code.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: None,
        layout: None,
        vertex: wgpu::VertexState {
            module: &m,
            entry_point: Some("v"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        fragment: Some(wgpu::FragmentState {
            module: &m,
            entry_point: Some("f"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// The window's next frame, its picture read back.
fn picture(h: &mut Harness<'static, App>, read: &Cell<bool>) -> image::RgbaImage {
    // A frame already drawn isn't drawn again.
    h.step();
    read.set(true);
    let drawn = h.render().unwrap();
    read.set(false);
    assert!(drawn.width() > 1, "the picture wasn't read back");
    drawn
}

/// `tile` scrolled down and back up with the pointer on it, 240 frames of
/// the whole window: a median of 6 ms and none over 16 (ryucad 59.F, as
/// ryucad's lists are held to). A frame is timed until the card has drawn
/// it, its picture not copied back ([`Drawn`]). What a frame has beside
/// the list is the breakout's sheet, still.
fn list_scrolls((h, info, read): &mut AtRest, what: &str) {
    // The same window, nothing moving: what a frame costs without the
    // scroll, timed the same way.
    let mut at_rest: Vec<f64> = (0..60)
        .map(|_| {
            let begin = Instant::now();
            h.step();
            h.render().unwrap();
            begin.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    at_rest.sort_by(f64::total_cmp);
    let at_rest = at_rest[at_rest.len() / 2];
    let (mut times, mut laid) = (Vec::new(), Vec::new());
    let still = picture(h, read);
    for f in 0..240 {
        if f == 120 {
            let moved = picture(h, read);
            assert!(moved.as_raw() != still.as_raw(), "{what}: nothing moved");
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, if f < 120 { -90.0 } else { 90.0 }),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        let begin = Instant::now();
        h.step();
        laid.push(begin.elapsed().as_secs_f64() * 1e3);
        h.render().unwrap();
        times.push(begin.elapsed().as_secs_f64() * 1e3);
    }
    let mut steady = times[10..].to_vec();
    steady.sort_by(f64::total_cmp);
    laid.sort_by(f64::total_cmp);
    let (median, worst) = (steady[steady.len() / 2], steady[steady.len() - 1]);
    println!(
        "{} ({:?}): {what}, median {median:.2} ms, worst {worst:.2} ms ({:.2} ms before drawing); at rest {at_rest:.2} ms; {}",
        info.name,
        info.backend,
        laid[laid.len() / 2],
        load()
    );
    let times = if strict() { 1.0 } else { 10.0 };
    assert!(
        median <= 6.0 * times && worst <= 16.0 * times,
        "{what}: median {median:.2} ms, worst {worst:.2} ms"
    );
}

/// A window, the adapter it is drawn on, and whether its pictures are
/// read back.
type AtRest = (
    Harness<'static, App>,
    eframe::wgpu::AdapterInfo,
    Rc<Cell<bool>>,
);

/// The breakout's window with nothing waited for, drawn by [`Drawn`].
fn at_rest(name: &str) -> AtRest {
    let root = common::breakout(name);
    let read = Rc::new(Cell::new(false));
    let reads = read.clone();
    let (mut h, info) = window_drawn(&root, egui::vec2(1600.0, 1000.0), |state| Drawn {
        whole: WgpuTestRenderer::from_render_state(state.clone()),
        state,
        read: reads,
    });
    on_hardware(&info);
    loaded(&mut h, "breakout", Duration::from_secs(30));
    let end = Instant::now() + Duration::from_secs(60);
    while !h.state().opened().is_some_and(|w| w.idle()) {
        assert!(Instant::now() < end, "never idle");
        h.step();
    }
    (h, info, read)
}

#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_thousand_findings_scroll_within_6_ms() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let mut window = at_rest("frames-findings");
    let h = &mut window.0;
    let all: Vec<_> = (0..1_000)
        .map(|k| {
            json!({"code": "format_too_new", "severity": "error",
                   "message": format!("file {k} was written by a newer ryueda")})
        })
        .collect();
    let w = h.state_mut().opened_mut().unwrap();
    w.findings.check(&json!({"files": all}));
    h.get_all_by_label("Findings").next().unwrap().click();
    h.run_steps(5);
    let at = h.get_by_label("Run check").rect().center() + egui::vec2(0.0, 80.0);
    h.hover_at(at);
    list_scrolls(&mut window, "1,000 findings scrolled");
    let w = window.0.state().opened().unwrap();
    assert!(w.findings.len() >= 1_000, "the findings were read again");
}

#[test]
#[ignore = "release, hardware adapters: cargo test -p ryueda-app --release --test frames -- --ignored --nocapture"]
fn a_thousand_comments_scroll_within_6_ms() {
    let _one = common::one_at_a_time();
    if !gpu() {
        assert!(!strict(), "no adapter");
        return;
    }
    let mut window = at_rest("frames-comments");
    let h = &mut window.0;
    let all: Vec<_> = (0..1_000)
        .map(|k| {
            json!({"comment": format!("c{k}"), "number": k + 1, "type": "comment",
                   "by": {"participant": "dana", "kind": "person"},
                   "text": format!("words {k}, long enough to take a second line in a tile"),
                   "state": {"status": "open"},
                   "replies": {"r": {"by": {"participant": "agent"}, "at": 1, "text": "seen"}},
                   "at_now": [{"ref": "breakout/r1", "block": "breakout", "stands": true}]})
        })
        .collect();
    h.state_mut().opened_mut().unwrap().open_comments();
    h.run_steps(5);
    let end = Instant::now() + Duration::from_secs(60);
    while !h.state().opened().is_some_and(|w| w.idle()) {
        assert!(Instant::now() < end, "never idle");
        h.step();
    }
    let w = h.state_mut().opened_mut().unwrap();
    w.comments.read(&json!({"comments": all, "open": 1_000}));
    h.run_steps(5);
    let at = h.get_by_label("Reply to #1").rect().center();
    h.hover_at(at);
    list_scrolls(&mut window, "1,000 comments scrolled");
}

/// Scratch: what of a slow draw each way of timing it sees.
#[test]
#[ignore = "scratch"]
fn card_seen() {
    use eframe::wgpu;
    let rs = egui_kittest::wgpu::create_render_state(
        hardware_first(),
        eframe::egui_wgpu::RendererOptions::PREDICTABLE,
    );
    let info = rs.adapter.get_info();
    let stamps = wgpu::Features::TIMESTAMP_QUERY;
    println!(
        "{} ({:?}) driver {} {}; timestamps {}",
        info.name,
        info.backend,
        info.driver,
        info.driver_info,
        rs.adapter.features().contains(stamps)
    );
    let (device, queue) = pollster::block_on(rs.adapter.request_device(&wgpu::DeviceDescriptor {
        required_features: rs.adapter.features() & stamps,
        ..Default::default()
    }))
    .unwrap();
    let wait = || {
        device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(60)),
        })
    };
    let format = rs.target_format;
    let buffer = |size, usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let bytes = |b: &wgpu::Buffer| {
        b.slice(..).map_async(wgpu::MapMode::Read, |r| r.unwrap());
        wait().unwrap();
        let v = b.slice(..).get_mapped_range().unwrap().to_vec();
        b.unmap();
        v
    };
    let most: u32 = std::env::var("MOST_TURNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(40_000);
    for turns in [0, most / 20, most / 4, most] {
        let pipe = slow_pipeline(&device, format, turns);
        let (mut waited, mut stamped, mut status) = (Vec::new(), Vec::new(), String::new());
        let mut read = Vec::new();
        let mut pixel = Vec::new();
        for k in 0..10 {
            let size = wgpu::Extent3d {
                width: 1600,
                height: 1000,
                depth_or_array_layers: 1,
            };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let set = device.features().contains(stamps).then(|| {
                device.create_query_set(&wgpu::QuerySetDescriptor {
                    label: None,
                    ty: wgpu::QueryType::Timestamp,
                    count: 2,
                })
            });
            let mut e = device.create_command_encoder(&Default::default());
            let mut pass = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: set.as_ref().map(|q| wgpu::RenderPassTimestampWrites {
                    query_set: q,
                    beginning_of_pass_write_index: Some(0),
                    end_of_pass_write_index: Some(1),
                }),
                ..Default::default()
            });
            pass.set_pipeline(&pipe);
            pass.draw(0..3, 0..1);
            drop(pass);
            // Half the turns are copied back in the same submission.
            let back = (k >= 5).then(|| {
                buffer(
                    6400 * 1000,
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                )
            });
            if let Some(b) = &back {
                e.copy_texture_to_buffer(
                    texture.as_image_copy(),
                    wgpu::TexelCopyBufferInfo {
                        buffer: b,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(6400),
                            rows_per_image: None,
                        },
                    },
                    size,
                );
            }
            let begin = Instant::now();
            queue.submit([e.finish()]);
            status = format!("{:?}", wait());
            let t = begin.elapsed().as_secs_f64() * 1e3;
            match &back {
                None => waited.push(t),
                Some(b) => {
                    let all = bytes(b);
                    read.push(begin.elapsed().as_secs_f64() * 1e3);
                    pixel = all[6400 * 500 + 3200..][..4].to_vec();
                }
            }
            if let Some(q) = &set {
                let a = buffer(
                    16,
                    wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                );
                let b = buffer(
                    16,
                    wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                );
                let mut e = device.create_command_encoder(&Default::default());
                e.resolve_query_set(q, 0..2, &a, 0);
                e.copy_buffer_to_buffer(&a, 0, &b, 0, 16);
                queue.submit([e.finish()]);
                let v = bytes(&b);
                let at = |k: usize| u64::from_le_bytes(v[k..k + 8].try_into().unwrap());
                stamped.push(
                    at(8).saturating_sub(at(0)) as f64 * f64::from(queue.get_timestamp_period())
                        / 1e6,
                );
            }
        }
        let mid = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(f64::NAN)
        };
        println!(
            "{turns:>6} turns: waited {:.3} ms, with copy back {:.3} ms, the card's stamps {:.3} ms; {status}; pixel {pixel:?}",
            mid(waited),
            mid(read),
            mid(stamped)
        );
    }
}
