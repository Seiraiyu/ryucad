//! Selecting on the buck's board against real daemons (ryueda 19.C,
//! #1584): a box through the filter, Find's query selecting every via,
//! and Delete on them undone; the agent sees each selection.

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

/// The window, a frame every `dt` seconds.
fn window(root: &Path, dt: f32) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .with_step_dt(dt)
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

fn frames(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(h.state()) {
        if Instant::now() >= end {
            let a = h.state();
            let w = a.opened().unwrap();
            let toasts: Vec<String> = w
                .toasts
                .shown()
                .iter()
                .map(|t| format!("{} {:?}", t.text, t.detail))
                .collect();
            panic!(
                "the window never got {what}: toasts {toasts:?}, find {:?} {:?}, selection {}",
                w.find.text,
                w.find.summary(),
                w.selection.len()
            );
        }
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn opened(root: &Path) -> Harness<'static, App> {
    opened_at(root, 0.25)
}

fn opened_at(root: &Path, dt: f32) -> Harness<'static, App> {
    let mut h = window(root, dt);
    frames(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.step();
    h.get_by_label("Board: buck").click();
    frames(&mut h, "the board", |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some() && b.camera.is_some())
    });
    h.run_steps(4);
    h
}

/// The person's selection as the agent reads it.
fn agents_view(root: &Path) -> Vec<String> {
    agent(root, "selection.get", json!({}))["selection"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap().to_owned())
        .collect()
}

fn wait_agent(
    h: &mut Harness<'static, App>,
    root: &Path,
    done: impl Fn(&[String]) -> bool,
) -> Vec<String> {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        h.step();
        let s = agents_view(root);
        if done(&s) {
            return s;
        }
        assert!(Instant::now() < end, "the agent never saw it: {s:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_box_through_the_filter_selects_only_what_it_keeps() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("select-box");
    let mut h = opened(&root);
    // Only vias: the filter's menu, All off, then Vias.
    h.get_by_label("Select: all").click();
    h.run_steps(2);
    h.get_by_label("All off").click();
    h.run_steps(2);
    // A button closes its menu: open it again for the checkbox.
    if h.query_by_label("Vias").is_none() {
        h.get_by_label("Select: 0 of 9").click();
        h.run_steps(2);
    }
    h.get_by_label("Vias").click();
    h.run_steps(2);
    let f = h.state().opened().unwrap().filter.clone();
    assert!(f.board("via") && !f.board("pad"), "{f:?}");
    // Close the menu: a press outside an open menu closes it rather
    // than reaching the board.
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("All off").is_none(), "the menu closed");
    let rect = tile(&h).expect("the Board tile");
    // Right to left over the whole tile: everything it touches, vias only.
    drag(
        &mut h,
        // Right to left, away from the corners (the toasts' area is at
        // the bottom right).
        rect.center() + egui::vec2(rect.width() * 0.35, rect.height() * 0.3),
        rect.center() - egui::vec2(rect.width() * 0.35, rect.height() * 0.3),
    );
    h.run_steps(2);
    let sel = h.state().opened().unwrap().selection.clone();
    let toasts: Vec<String> = h
        .state()
        .opened()
        .unwrap()
        .toasts
        .shown()
        .iter()
        .map(|t| t.text.clone())
        .collect();
    assert!(
        !sel.is_empty(),
        "the box held vias: toasts {toasts:?}, filter {:?}",
        h.state().opened().unwrap().filter
    );
    assert!(sel.iter().all(|r| r.contains(":via/")), "{sel:?}");
    let seen = wait_agent(&mut h, &root, |s| !s.is_empty());
    assert_eq!(seen, sel);
    // The filter is the person's.
    assert_eq!(
        ryueda_app::core::prefs::get("ui.select_filter"),
        json!({"board": ["via"]})
    );
    // A click on a pad with pads filtered out picks nothing.
    let pad = format!("{BOARD}:U1/1");
    let at = on_board(&h, &pad);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    assert!(h.state().opened().unwrap().hover.as_deref() != Some(pad.as_str()));
}

#[test]
fn find_selects_every_match_and_delete_is_undone() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("select-find");
    let mut h = opened(&root);
    let vias = agent(
        &root,
        "query",
        json!({"query": "kind=via", "board": "buck"}),
    );
    let n = vias["count"].as_u64().unwrap() as usize;
    assert!(n > 0);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run_steps(2);
    h.get_by_label("Find").type_text("kind=via");
    frames(&mut h, "Find's count", |a| {
        a.opened()
            .unwrap()
            .find
            .shown()
            .is_some_and(|x| x.count == n)
    });
    h.key_press(egui::Key::Enter);
    frames(&mut h, "the selection", |a| {
        a.opened().unwrap().selection.len() == n
    });
    assert_eq!(wait_agent(&mut h, &root, |s| s.len() == n).len(), n);
    // Escape closes the box, typed in, and keeps the selection (#2205).
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.run_steps(2);
    h.get_by_label("Find").type_text(" net=rail:gnd");
    h.run_steps(2);
    assert!(h.state().opened().unwrap().find.is_open());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!h.state().opened().unwrap().find.is_open());
    assert_eq!(h.state().opened().unwrap().selection.len(), n);
    // Delete: one write (all vias of one board), undone by the agent.
    h.key_press(egui::Key::Delete);
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        h.step();
        let left = agent(
            &root,
            "query",
            json!({"query": "kind=via", "board": "buck"}),
        );
        if left["count"] == 0 {
            break;
        }
        assert!(Instant::now() < end, "the vias stayed: {left}");
        std::thread::sleep(Duration::from_millis(50));
    }
    // The person's write is the person's to undo: Mod+Z in the window.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        h.step();
        let back = agent(
            &root,
            "query",
            json!({"query": "kind=via", "board": "buck"}),
        );
        if back["count"].as_u64() == Some(n as u64) {
            break;
        }
        assert!(Instant::now() < end, "undo didn't bring them back: {back}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Escape closes the palette and Compare with, typed in as they open, and
/// keeps the selection; with no box open it clears it (#2205).
#[test]
fn escape_closes_the_box_in_front_then_clears_the_selection() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("select-escape");
    let mut h = opened(&root);
    let vias = agent(
        &root,
        "query",
        json!({"query": "kind=via", "board": "buck"}),
    );
    let via = vias["refs"][0].as_str().unwrap().to_owned();
    h.state_mut().opened_mut().unwrap().pick(Some(via), false);
    let selected = |h: &Harness<'static, App>| h.state().opened().unwrap().selection.len();
    assert_eq!(selected(&h), 1);
    // A window's title is two nodes: the window's and its label's.
    let shown =
        |h: &Harness<'static, App>, title: &'static str| h.query_all_by_label(title).count();
    type Open = fn(&mut Harness<'static, App>);
    let open: [(&'static str, Open); 2] = [
        ("Command palette", |h| {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
        }),
        ("Compare with", |h| {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
            h.run_steps(3);
            h.event(egui::Event::Text("compare with".into()));
            h.run_steps(3);
            h.get_by_label("Compare with…").click();
        }),
    ];
    for (title, open) in open {
        assert!(shown(&h, title) == 0, "{title}");
        open(&mut h);
        h.run_steps(4);
        assert!(shown(&h, title) > 0, "{title} opens");
        h.key_press(egui::Key::Escape);
        h.run_steps(4);
        assert!(shown(&h, title) == 0, "{title} stays");
        assert_eq!(selected(&h), 1, "{title}");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert_eq!(selected(&h), 0);
}

/// The Board tile, once drawn.
fn tile(h: &Harness<'static, App>) -> Option<egui::Rect> {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Board")
    })
    .next()
    .map(|n| n.rect())
}

/// A left-button drag from `a` to `b`, a frame a step.
fn drag(h: &mut Harness<'static, App>, a: egui::Pos2, b: egui::Pos2) {
    h.event(egui::Event::PointerMoved(a));
    h.step();
    h.event(egui::Event::PointerButton {
        pos: a,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    for k in 1..=5 {
        let t = k as f32 / 5.0;
        h.event(egui::Event::PointerMoved(a + (b - a) * t));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: b,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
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

/// #2016: clicks on one spot of the board step through what is there; a
/// fast double click fits the board and a fast triple does no more, both
/// leaving the first click's selection.
#[test]
fn clicks_on_one_spot_step_through_what_is_there() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("select-steps");
    // The person's filter, which another test here narrows to vias.
    ryueda_app::core::prefs::set("ui.select_filter", json!(null)).unwrap();
    // Each event is a frame of its own: at 50 ms, a press and a release
    // are a click fast enough for a double one.
    let mut h = opened_at(&root, 0.05);
    let rect = tile(&h).expect("the Board tile");
    // A pad's middle with the pad, its part and a pour there.
    let find = |h: &Harness<'static, App>, away: Option<egui::Pos2>| {
        let b = h.state().opened().unwrap().board.as_ref().unwrap();
        let (scene, cam) = (b.scene.as_ref().unwrap(), b.camera.unwrap());
        let visible: Vec<String> = b
            .layers
            .visible(scene, b.side)
            .iter()
            .map(|l| l.name.clone())
            .collect();
        let current = b.layers.current(scene, b.side);
        let reach = (ryueda_app::ui::canvas::REACH / cam.zoom * 1e6).round() as i64;
        let px = [f64::from(rect.width()), f64::from(rect.height())];
        scene
            .owners
            .values()
            .filter(|o| o.kind == "pad")
            .find_map(|o| {
                let at = [(o.bbox[0] + o.bbox[2]) / 2, (o.bbox[1] + o.bbox[3]) / 2];
                let s =
                    ryueda_app::core::board::stack_at(scene, &visible, current, at, reach, &|_| {
                        true
                    });
                let kinds: Vec<&str> = s.iter().map(|r| scene.owners[r].kind.as_str()).collect();
                let q = cam.to_screen([at[0] as f64 / 1e6, at[1] as f64 / 1e6], px);
                let q = rect.min + egui::vec2(q[0] as f32, q[1] as f32);
                (kinds == ["pad", "part", "pour"]
                    && rect.shrink(20.0).contains(q)
                    && away.is_none_or(|a| a.distance(q) > 20.0))
                .then_some((q, s))
            })
            .expect("a pad on a part on a pour")
    };
    let (at, there) = find(&h, None);
    // `n` clicks at once, as fast as clicks come, then a pause.
    let click = |h: &mut Harness<'static, App>, at: egui::Pos2, n: usize| -> Vec<String> {
        h.event(egui::Event::PointerMoved(at));
        h.step();
        for _ in 0..n {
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
        h.run_steps(12);
        h.state().opened().unwrap().selection.clone()
    };
    for want in there.iter().chain(&there[..1]) {
        assert_eq!(click(&mut h, at, 1), std::slice::from_ref(want));
    }
    // Further than a few points, and back: from the first again.
    click(&mut h, at, 1);
    let (other, others) = find(&h, Some(at));
    assert_eq!(click(&mut h, other, 1), [others[0].clone()]);
    assert_eq!(click(&mut h, at, 1), [there[0].clone()]);
    // A nudge within them steps on.
    assert_eq!(
        click(&mut h, at + egui::vec2(0.5, 0.5), 1),
        [there[1].clone()]
    );
    // Fast ones, the camera first moved off the fit.
    for n in [2, 3] {
        let fitted = {
            let b = h.state_mut().opened_mut().unwrap().board.as_mut().unwrap();
            let was = b.camera.unwrap();
            let mut c = was;
            c.zoom *= 1.25;
            b.camera = Some(c);
            was
        };
        h.run_steps(8);
        let (at, there) = find(&h, None);
        assert_eq!(click(&mut h, at, n), [there[0].clone()], "{n} at once");
        let now = h.state().opened().unwrap().board.as_ref().unwrap().camera;
        assert_eq!(now, Some(fitted), "{n} at once fit the board");
        // The next click starts again from the first thing under it.
        let (at, there) = find(&h, None);
        assert_eq!(click(&mut h, at, 1), [there[0].clone()], "after {n}");
    }
}
