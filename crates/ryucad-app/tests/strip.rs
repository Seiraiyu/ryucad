//! The strip over the model (#2403) in the window, driven as a person
//! would, against a real daemon: what is open, the way to it, Back, and
//! who else opened it. Its words alone are `opening.rs`'s. It needs a
//! graphics adapter (software ones count): see `common::gpu`.

mod common;

use common::{Project, ryucad};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryucad::view::Camera;
use ryucad_app::core::command;
use ryucad_app::ui::app::{App, Screen};
use std::time::{Duration, Instant};

/// Held by each test for its whole run: lavapipe crashes when several
/// windows draw at once.
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

#[track_caller]
fn frames(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let t = Instant::now();
    loop {
        h.step();
        if done(h.state()) {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(60), "never: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn window(p: &Project) -> Harness<'static, App> {
    let root = p.root.clone();
    let mut h: Harness<'static, App> = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    frames(&mut h, "loaded", |a| match &a.screen {
        Screen::Opened(o) => o.ws.idle() && o.ws.model.parts.len() == 5,
        _ => false,
    });
    is_open(&mut h, "lamp");
    h
}

/// Waits until `name` is open and framed.
#[track_caller]
fn is_open(h: &mut Harness<'static, App>, name: &str) {
    frames(h, name, |a| {
        a.opened().ws.idle() && a.opened().ws.model.open_name() == Some(name)
    });
    h.run_steps(4);
}

fn camera(h: &Harness<'static, App>) -> Camera {
    h.state().opened().view.nav.camera.clone()
}

fn alt_left(h: &mut Harness<'static, App>) {
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::ArrowLeft);
    h.run_steps(3);
}

/// Turns the view, as the person's own camera move.
fn turn(h: &mut Harness<'static, App>) -> Camera {
    let ctx = h.ctx.clone();
    let was = camera(h);
    for _ in 0..3 {
        ryucad_app::ui::commands::run(h.state_mut().opened_mut(), &ctx, "view.orbit_left", None);
        h.run_steps(2);
    }
    // At rest, and told to the session.
    frames(h, "the camera shared", |a| !a.opened().ws.camera_due());
    h.run_steps(10);
    let now = camera(h);
    assert_ne!(now, was);
    now
}

#[test]
fn issue_2403_the_window_says_the_agent_opened_a_sub_assembly() {
    let _one = one_at_a_time();
    if common::gpu().is_none() {
        return;
    }
    let p = common::lamp(0);
    let mut h = window(&p);
    h.get_by_label("lamp, top assembly");
    let had = turn(&mut h);
    p.ok(&["--as", "scout", "focus", "head"]);
    is_open(&mut h, "head");
    // The title, the tab and the strip all name it, and who did it.
    assert!(
        h.state().title().starts_with("head, in "),
        "{}",
        h.state().title()
    );
    h.get_by_label("Open lamp");
    h.get_by(|n| {
        n.role() == egui::accesskit::Role::Heading && n.label().as_deref() == Some("head")
    });
    h.get_by_label("scout opened this");
    assert_ne!(camera(&h), had, "framed as it came");
    // The strip's Back, at the left; the notice's does the same.
    h.get_all_by_label("Back to lamp").next().unwrap().click();
    is_open(&mut h, "lamp");
    assert_eq!(camera(&h), had);
    assert!(h.query_by_label("scout opened this").is_none());
    // Closed by hand, what they opened stays.
    p.ok(&["--as", "scout", "focus", "head"]);
    is_open(&mut h, "head");
    h.get_by_label("Close the notice").click();
    h.run_steps(3);
    assert!(h.query_by_label("scout opened this").is_none());
    is_open(&mut h, "head");
}

#[test]
fn a_step_opens_its_assembly() {
    let _one = one_at_a_time();
    if common::gpu().is_none() {
        return;
    }
    let p = common::lamp(0);
    let mut h = window(&p);
    h.state_mut()
        .opened_mut()
        .ws
        .open_part(Some("bulb".into()), None);
    is_open(&mut h, "bulb");
    h.get_by_label("used in 2 places").click();
    h.run_steps(3);
    let arm = h
        .get_all_by_label("arm")
        .last()
        .expect("in the list")
        .rect();
    assert!(arm.top() > h.get_by_label("used in 2 places").rect().top());
    h.get_all_by_label("arm").last().unwrap().click();
    is_open(&mut h, "arm");
    h.get_by_label("Open lamp").click();
    is_open(&mut h, "lamp");
}

#[test]
fn back_lands_on_the_view_you_left() {
    let _one = one_at_a_time();
    if common::gpu().is_none() {
        return;
    }
    let p = common::lamp(0);
    let mut h = window(&p);
    let had = turn(&mut h);
    h.state_mut()
        .opened_mut()
        .ws
        .open_part(Some("head".into()), None);
    is_open(&mut h, "head");
    assert_ne!(camera(&h), had);
    alt_left(&mut h);
    is_open(&mut h, "lamp");
    assert_eq!(camera(&h), had);
    // Nothing before it: the shortcut does nothing.
    alt_left(&mut h);
    is_open(&mut h, "lamp");
}

#[test]
fn alt_left_in_a_field_moves_the_caret() {
    let _one = one_at_a_time();
    if common::gpu().is_none() {
        return;
    }
    let p = common::lamp(0);
    let mut h = window(&p);
    h.state_mut()
        .opened_mut()
        .ws
        .open_part(Some("head".into()), None);
    is_open(&mut h, "head");
    // The tree's search box.
    let ctx = h.ctx.clone();
    ryucad_app::ui::commands::run(h.state_mut().opened_mut(), &ctx, "tree.find", None);
    h.run_steps(3);
    assert!(h.ctx.text_edit_focused());
    alt_left(&mut h);
    h.run_steps(5);
    is_open(&mut h, "head");
}

#[test]
fn the_strip_waits_while_marking_up() {
    let _one = one_at_a_time();
    if common::gpu().is_none() {
        return;
    }
    let p = common::lamp(0);
    let mut h = window(&p);
    let ctx = h.ctx.clone();
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::Annotate);
    h.state_mut()
        .opened_mut()
        .ws
        .open_part(Some("head".into()), None);
    is_open(&mut h, "head");
    ryucad_app::ui::commands::run(h.state_mut().opened_mut(), &ctx, "annotation.markup", None);
    frames(&mut h, "the bar", |a| {
        a.opened().ws.annotations.markup.is_some()
    });
    h.run_steps(3);
    for id in ["view.show", "view.go_back", "view.whole_project"] {
        let s = &h.state().opened().view.commands.state;
        assert!(command::mode_allows(id, s).is_err(), "{id}");
    }
    h.get_by_label("Open lamp").click();
    h.run_steps(3);
    alt_left(&mut h);
    is_open(&mut h, "head");
}
