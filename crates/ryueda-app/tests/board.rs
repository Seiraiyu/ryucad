//! The Board tile against real daemons (design 1035): a board opened from
//! the navigator, a pick on it read by the agent, an agent's show of a
//! pad, a write redrawn since the scene's token, and a board finding's
//! Show, over the buck's four-layer board.

mod common;

use common::buck_board::BOARD;
use common::{agent, buck_board, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::ui::app::App;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

fn window(root: &Path) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

/// Steps frames until `done` holds, `secs` at most.
fn frames_within(h: &mut Harness<'static, App>, secs: u64, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !done(h.state()) {
        assert!(Instant::now() < end, "the window never got there");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn frames(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    frames_within(h, 60, done);
}

/// The board's scene, when the window holds one.
fn scene(a: &App) -> Option<&ryueda_app::core::board::Board> {
    a.opened()?.board.as_ref()?.scene.as_ref()
}

/// The board's tile, once drawn.
fn tile(h: &Harness<'static, App>) -> Option<egui::Rect> {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Board")
    })
    .next()
    .map(|n| n.rect())
}

/// The buck's board opened through the navigator and drawn, its camera
/// set.
fn opened(root: &Path) -> Harness<'static, App> {
    let mut h = window(root);
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.step();
    h.get_by_label("Board: buck").click();
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some() && b.camera.is_some())
    });
    for _ in 0..4 {
        h.step();
    }
    h
}

/// The screen point of a board owner's box's middle in the Board tile.
fn on_board(h: &Harness<'static, App>, reference: &str) -> egui::Pos2 {
    let rect = tile(h).expect("the Board tile");
    let b = h.state().opened().unwrap().board.as_ref().unwrap();
    let o = &b.scene.as_ref().unwrap().owners[reference];
    let cam = b.camera.unwrap();
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let mm = |nm: i64| nm as f64 / 1e6;
    let q = cam.to_screen(
        [
            mm(o.bbox[0] + o.bbox[2]) / 2.0,
            mm(o.bbox[1] + o.bbox[3]) / 2.0,
        ],
        px,
    );
    rect.left_top() + egui::vec2(q[0] as f32, q[1] as f32)
}

fn click_at(h: &mut Harness<'static, App>, at: egui::Pos2) {
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.step();
}

#[test]
fn a_board_opens_from_the_navigator() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("board-navigator");
    let mut h = opened(&root);
    assert_eq!(scene(h.state()).unwrap().copper.len(), 4);
    let rect = tile(&h).expect("the Board tab shows");
    let background = scene(h.state()).unwrap().background;
    let img = h.render().unwrap();
    let ppp = h.ctx.pixels_per_point();
    let inside = |x: u32, y: u32| rect.contains(egui::pos2(x as f32 / ppp, y as f32 / ppp));
    let drawn = img
        .enumerate_pixels()
        .filter(|(x, y, p)| inside(*x, *y) && p.0[..3] != background)
        .count();
    assert!(drawn > 20_000, "the tile drew {drawn} pixels of board");
}

#[test]
fn a_pick_on_the_board_is_read_by_the_agent() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("board-pick");
    let mut h = opened(&root);
    let pad = format!("{BOARD}:U1/1");
    let at = on_board(&h, &pad);
    click_at(&mut h, at);
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        h.step();
        let got = agent(&root, "selection.get", json!({}));
        if got["selection"] == json!([pad]) {
            break;
        }
        assert!(Instant::now() < end, "the agent never saw the pick: {got}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn an_agent_shows_the_person_a_pad() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("board-show");
    let mut h = window(&root);
    frames(&mut h, |a| a.opened().is_some_and(|w| w.idle()));
    let pad = format!("{BOARD}:C7/1");
    agent(&root, "view.show", json!({"ref": pad}));
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.selection == [pad.as_str()]
                && w.board
                    .as_ref()
                    .is_some_and(|b| b.id == BOARD && b.scene.is_some() && b.camera.is_some())
        })
    });
    for _ in 0..4 {
        h.step();
    }
    assert!(tile(&h).is_some(), "the Board tile opened");
    // Framed: the pad's middle is on the tile, and it fills more of it
    // than the whole board would.
    let rect = tile(&h).unwrap();
    let at = on_board(&h, &pad);
    assert!(rect.contains(at), "{at:?} off {rect:?}");
    let b = h.state().opened().unwrap().board.as_ref().unwrap();
    let whole = b.scene.as_ref().unwrap().bbox;
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let fit = ryu_app::canvas::Camera::fit(
        [
            (whole[2] - whole[0]) as f64 / 1e6,
            (whole[3] - whole[1]) as f64 / 1e6,
        ],
        px,
    );
    assert!(
        b.camera.unwrap().zoom > fit.zoom,
        "{} not closer than {}",
        b.camera.unwrap().zoom,
        fit.zoom
    );
}

#[test]
fn a_write_redraws_with_since() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("board-write");
    let mut h = opened(&root);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.idle()) && scene(a).is_some_and(|s| s.token.is_some())
    });
    let before = scene(h.state()).unwrap().revision.clone();
    agent(
        &root,
        "board.track.add",
        json!({
            "board": "buck",
            "net": "buck_en",
            "layer": "bottom",
            "width": "0.25mm",
            "path": [["3.2mm", "7.25mm"], ["3.2mm", "5mm"]],
        }),
    );
    frames_within(&mut h, 2, |a| {
        scene(a).is_some_and(|s| s.revision != before)
    });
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
    assert!(asked["since"].is_string(), "{asked}");
    assert_eq!(asked["planes"], "binary", "{asked}");
    assert!(asked.get("have").is_none(), "{asked}");
}

#[test]
fn a_finding_s_show_frames_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("board-finding");
    let mut h = opened(&root);
    frames(&mut h, |a| a.opened().is_some_and(|w| w.idle()));
    // C7 onto R8: their courtyards overlap.
    agent(
        &root,
        "board.place",
        json!({"board": "buck", "ref": "C7", "at": ["19.4mm", "4.8mm"], "unconstrain": true}),
    );
    let both = |refs: &[String]| {
        refs.iter().any(|r| r.ends_with(":C7")) && refs.iter().any(|r| r.ends_with(":R8"))
    };
    frames(&mut h, |a| {
        scene(a).is_some_and(|s| s.findings.iter().any(|f| both(&f.refs)))
    });
    for _ in 0..4 {
        h.step();
    }
    assert!(
        h.query_by_label("Board buck").is_some(),
        "no Board buck group"
    );
    // The finding's row. A `board.checked` delta appends its findings and
    // the next scene lists them in the daemon's order (#2090), and a step
    // may draw the buttons before it takes an answer, so a row read once
    // can name another finding's Show. Wait until the row holds for 25
    // frames, then click; should the selection still come out another
    // finding's (a late answer), read the row again and click again.
    let row = |h: &Harness<'static, App>| {
        scene(h.state())
            .unwrap()
            .findings
            .iter()
            .position(|f| both(&f.refs))
            .unwrap()
    };
    let steady = |h: &mut Harness<'static, App>| {
        let end = Instant::now() + Duration::from_secs(60);
        let (mut last, mut held) = (row(h), 0);
        while held < 25 {
            assert!(Instant::now() < end, "the findings never held one order");
            h.step();
            std::thread::sleep(Duration::from_millis(20));
            let now = row(h);
            held = if now == last { held + 1 } else { 0 };
            last = now;
        }
        last
    };
    let mut selected = false;
    for _ in 0..3 {
        let i = steady(&mut h);
        // The board's group comes first; the tile scrolls.
        h.get_all_by_label("Show").nth(i).unwrap().scroll_to_me();
        for _ in 0..4 {
            h.step();
        }
        let i = steady(&mut h);
        h.get_all_by_label("Show").nth(i).unwrap().click();
        for _ in 0..10 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        if h.state().opened().is_some_and(|w| both(&w.selection)) {
            selected = true;
            break;
        }
    }
    assert!(selected, "Show never selected C7 and R8");
    frames(&mut h, |a| a.opened().is_some_and(|w| both(&w.selection)));
}
