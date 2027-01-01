//! The main window, driven like a person would, against a real daemon.
//! It needs a graphics adapter (software ones count): see `common::gpu`.

mod common;

use common::{Project, ryucad, two_bolts, two_bolts_as};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryucad_app::ui::app::App;
use ryucad_app::ui::style::Look;
use std::time::{Duration, Instant};

fn gpu() -> bool {
    common::gpu().is_some()
}

/// Held by each test for its whole run: lavapipe crashes (SIGSEGV) when
/// several windows draw at once (in the devcontainer, and on the CI
/// runners from 2026-10-22).
fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A user preference set for one test and put back when it ends, even
/// when it fails: window tests share one config folder.
struct Pref<'a> {
    p: &'a Project,
    key: &'static str,
    back: &'static str,
}

impl<'a> Pref<'a> {
    fn set(p: &'a Project, key: &'static str, value: &str, back: &'static str) -> Pref<'a> {
        p.ok(&["config", "set", key, value]);
        Pref { p, key, back }
    }
}

impl Drop for Pref<'_> {
    fn drop(&mut self) {
        self.p.cli(&["config", "set", self.key, self.back]);
    }
}

/// A window the mockups' size: 1600×1000, where the default tiles give
/// the tree, the right tabs and the bottom tabs room.
fn window(p: &Project) -> Harness<'static, App> {
    sized(p, 1000.0)
}

/// A window `height` tall: the right tabs' lower sections need room.
fn sized(p: &Project, height: f32) -> Harness<'static, App> {
    let mut h = viewing_sized(p, height);
    // Window tests that write ask for Direct edit, as every window was
    // before ryucad 19.B; View and Annotate have tests of their own.
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.ws.set_mode(ryucad_app::core::modes::Mode::Edit);
    }
    h
}

/// A window as it opens, in View.
fn viewing_sized(p: &Project, height: f32) -> Harness<'static, App> {
    viewing_at(p, egui::vec2(1600.0, height), 1.0)
}

/// A window `size` big at `ppp` pixels a point (2 is a Retina display, #1370).
fn viewing_at(p: &Project, size: egui::Vec2, ppp: f32) -> Harness<'static, App> {
    viewing_from(p, size, ppp, |_| {})
}

/// [`viewing_at`], with `start` run on the app before its first frame. The
/// harness draws frames as it is built, and a small model can be loaded and
/// framed by the time it returns (#2634).
fn viewing_from(
    p: &Project,
    size: egui::Vec2,
    ppp: f32,
    start: impl FnOnce(&mut App) + 'static,
) -> Harness<'static, App> {
    // Every window test shares the preferences: each window starts from
    // the default tiles, whatever the last one left. Set from a project
    // of its own: `p` may be damaged on purpose, and refuse the CLI.
    static PREFS: std::sync::OnceLock<Project> = std::sync::OnceLock::new();
    PREFS.get_or_init(|| Project::named("prefs")).ok(&[
        "--no-daemon",
        "config",
        "set",
        "ui.layout",
        "{}",
    ]);
    let root = p.root.clone();
    Harness::builder()
        .with_size(size)
        .with_pixels_per_point(ppp)
        .wgpu()
        .build_eframe(move |cc| {
            let mut app = App::open(&cc.egui_ctx, Some(&root), ryucad());
            start(&mut app);
            app
        })
}

/// [`viewing_sized`] at the usual height.
fn viewing(p: &Project) -> Harness<'static, App> {
    viewing_sized(p, 1000.0)
}

/// Opens the menu `menu` and clicks `item` in it (named after its text,
/// and its shortcuts if it has any, each one word: `Show` isn't `Show all`).
/// Only the open menu is searched: the toolbar has buttons named as some
/// of its items.
fn menu(h: &mut Harness<'static, App>, menu: &str, item: &str) {
    h.get_by_label(menu).click();
    let spaced = format!("{item} ");
    let named = |n: &egui_kittest::kittest::AccessKitNode<'_>| {
        n.label().is_some_and(|l| {
            l == item
                || l.strip_prefix(&spaced)
                    .is_some_and(|keys| keys.split(", ").all(|k| !k.contains(' ')))
        })
    };
    let open = |h: &Harness<'static, App>| {
        h.query_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .and_then(|m| m.query_by(named).map(|_| ()))
            .is_some()
    };
    // A menu opens over a frame or two.
    for _ in 0..10 {
        h.step();
        if open(h) {
            break;
        }
    }
    // A menu taller than the window flows into columns from its second
    // frame (#728): every item is then inside the window, clicked once it
    // is at rest. (The menu's own node has no rect to judge by.)
    let screen = h.ctx.content_rect();
    let rect = |h: &Harness<'static, App>| {
        h.get_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .unwrap()
            .get_by(named)
            .rect()
    };
    for _ in 0..10 {
        if screen.contains_rect(rect(h)) {
            break;
        }
        h.step();
    }
    // A menu that changed size settles over a frame: click it at rest.
    let mut row = rect(h);
    for _ in 0..10 {
        h.step();
        let now = rect(h);
        if now == row {
            break;
        }
        row = now;
    }
    assert!(
        screen.contains_rect(row),
        "{item} is outside the window: {row:?}"
    );
    h.get_all_by_role(egui::accesskit::Role::Menu)
        .last()
        .unwrap()
        .get_by(named)
        .click();
}

/// Shows tile `id` (`parameters`, `part`) as View > Panels does: the
/// tiles show one tab of a group at a time, and a tab draws (and asks for
/// what it shows) only while it is the one showing. Not by a click: the
/// right tabs are narrower than their titles, and the last is clipped.
fn show_tab(h: &mut Harness<'static, App>, id: &str) {
    ryucad_app::ui::shell::open(&mut h.state_mut().opened_mut().tiles, id);
    h.run_steps(2);
}

/// Runs frames until `done` holds. A timeout names the line that waited.
#[track_caller]
fn frames(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    let t = Instant::now();
    loop {
        h.step();
        if done(h.state()) {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs frames until something labelled `label` shows: a dialog takes a
/// frame or two to appear.
fn shown(h: &mut Harness<'static, App>, label: &str) {
    for _ in 0..20 {
        h.step();
        if h.query_by_label(label).is_some() {
            return;
        }
    }
    panic!("{label} never showed");
}

/// [`shown`], for what the daemon has to answer first.
#[track_caller]
fn shown_soon(h: &mut Harness<'static, App>, label: &str) {
    let t = Instant::now();
    while h.query_by_label(label).is_none() {
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "{label} never showed"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn click(h: &Harness<'static, App>, pos: egui::Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
}

fn loaded(app: &App) -> bool {
    match &app.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.meshes.len() == 2,
        ryucad_app::ui::app::Screen::Start(s) => {
            assert!(s.error.is_none(), "{:?}", s.error);
            false
        }
        _ => false,
    }
}

/// The tree's rows and shown rows and the activity feed, as built so
/// far.
fn tile_builds(h: &Harness<'static, App>) -> (u64, u64, u64) {
    let o = h.state().opened();
    (
        o.ws.tree_builds(),
        o.view.tree_shown.builds,
        o.ws.activity.feed_builds,
    )
}

#[test]
fn an_idle_repaint_builds_no_tile_again() {
    // #1503, #1504: a repaint with nothing changed builds neither the
    // tree's rows, nor what it shows, nor the activity feed; a change
    // builds each again.
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // The doctor's report comes 2 s after the project goes quiet, and
    // builds the tree again.
    let quiet = |a: &App| a.opened().ws.idle() && !a.opened().ws.doctor_pending();
    show_tab(&mut h, "activity");
    frames(&mut h, quiet);
    h.run_steps(3);
    let idle = tile_builds(&h);
    h.run_steps(30);
    assert_eq!(tile_builds(&h), idle, "an idle repaint built a tile");
    let entries = h.state().opened().ws.activity.entries.len();
    p.ok(&[
        "feature", "add", "p", "box", "--id", "lid", "--param", "x=1", "--param", "y=1", "--param",
        "z=1",
    ]);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.activity.entries.len() > entries
            && ryucad_app::ui::tiles::tree::rows(ws)
                .0
                .iter()
                .any(|r| r.text.starts_with("lid"))
    });
    frames(&mut h, quiet);
    h.run_steps(3);
    let changed = tile_builds(&h);
    assert!(
        changed.0 > idle.0 && changed.1 > idle.1 && changed.2 > idle.2,
        "a change built {changed:?}, from {idle:?}"
    );
    h.run_steps(30);
    assert_eq!(tile_builds(&h), changed, "an idle repaint built a tile");
}

#[test]
fn every_tree_row_is_twenty_points_high() {
    // #1503: the tree draws only the rows in view, each at its place, so
    // every row is exactly `ROW` high, an instance's with its Show box
    // too (that box once made its row 23 points).
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    common::expand_all(&mut h);
    let o = h.state().opened();
    let rows = ryucad_app::ui::tiles::tree::rows(&o.ws).0;
    let shown = o.view.tree.shown(&rows, &|_, _| false);
    assert!(shown.iter().any(|s| rows[s.index].hideable));
    let tops: Vec<f32> = shown
        .iter()
        .map(|s| h.get_by_label(&rows[s.index].text).rect().top())
        .collect();
    for (k, w) in tops.windows(2).enumerate() {
        assert_eq!(
            w[1] - w[0],
            ryucad_app::ui::tiles::tree::ROW,
            "{} to {}",
            rows[shown[k].index].text,
            rows[shown[k + 1].index].text
        );
    }
}

#[test]
fn an_activity_entry_shows_eight_chips_and_the_rest_on_asking() {
    // #1504: an entry draws at most eight chips; `+ N more` lists every
    // one, each shown by a click as before.
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    show_tab(&mut h, "activity");
    let files: Vec<serde_json::Value> = (0..12)
        .map(|i| serde_json::json!({"path": format!("parts/p/features/f{i}.json")}))
        .collect();
    h.state_mut()
        .opened_mut()
        .ws
        .activity
        .appended(&serde_json::json!({
        "seq": 9999, "time_ms": 0, "kind": "change", "method": "feature.edit",
        "undone_by": null, "files": files,
        "participant": {"id": "p-x", "kind": "agent", "name": "bot"}}));
    h.run_steps(2);
    h.get_by_label("p/f7");
    assert!(h.query_by_label("p/f8").is_none());
    h.get_by_label("+ 4 more").click();
    h.run_steps(2);
    h.get_by_label("p/f11");
}

#[test]
fn the_tree_lists_features_and_frames_a_chosen_one() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("base (box)");
    let before = h.state().opened().view.nav.camera.clone();
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    assert_eq!(
        h.state().opened().view.chosen,
        Some(("p".to_owned(), "boss".to_owned()))
    );
    assert_ne!(h.state().opened().view.nav.camera, before);
    // Clicking it again keeps it, and its form (#771); Ctrl/Cmd+click
    // lets it go.
    h.get_by_label("boss (cylinder)").click();
    h.run_steps(3);
    assert!(h.state().opened().view.chosen.is_some());
    h.get_by_label("boss (cylinder)")
        .click_modifiers(egui::Modifiers::COMMAND);
    frames(&mut h, |a| a.opened().view.chosen.is_none());
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    // A failed feature is marked.
    p.ok(&[
        "feature",
        "add",
        "p",
        "torus",
        "--id",
        "ring",
        "--param",
        "major_radius=1",
        "--param",
        "minor_radius=1",
    ]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .part("p")
            .is_some_and(|p| p.feature("ring").is_some())
    });
    h.step();
    common::expand_all(&mut h);
    h.get_by_label("ring (torus): failed (rebuild_failed)");
}

#[test]
fn the_trees_choice_follows_what_is_picked_and_cleared() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    let choose = |h: &mut Harness<'static, App>| {
        h.get_by_label("boss (cylinder)").click();
        frames(h, |a| a.opened().view.chosen.is_some());
    };
    let chosen = |h: &Harness<'static, App>| h.state().opened().view.chosen.clone();
    // Esc clears it, even with nothing selected.
    choose(&mut h);
    h.key_press(egui::Key::Escape);
    h.step();
    assert_eq!(chosen(&h), None);
    // So does a click on the background.
    choose(&mut h);
    h.step();
    let rect = h.state().opened().view.rect;
    let corner = rect.min + egui::vec2(5.0, 5.0);
    h.event(egui::Event::PointerMoved(corner));
    h.step();
    assert!(h.state().opened().view.hover.is_none());
    click(&h, corner);
    h.step();
    assert_eq!(chosen(&h), None);
    // And a click on another feature's solid; one on its own keeps it.
    choose(&mut h);
    h.step();
    let rect = h.state().opened().view.rect;
    let mut found = std::collections::BTreeMap::new();
    for i in 1..20 {
        for j in 1..20 {
            let at = rect.min
                + egui::vec2(
                    rect.width() * i as f32 / 20.0,
                    rect.height() * j as f32 / 20.0,
                );
            h.event(egui::Event::PointerMoved(at));
            h.step();
            if let Some(hit) = &h.state().opened().view.hover {
                let solid = hit.entity.split('/').nth(1).unwrap().to_owned();
                found.entry(solid).or_insert(at);
            }
        }
    }
    let (Some(&base), Some(&boss)) = (found.get("base"), found.get("boss")) else {
        panic!("found only {found:?}");
    };
    click(&h, boss);
    h.step();
    assert_eq!(chosen(&h), Some(("p".to_owned(), "boss".to_owned())));
    click(&h, base);
    h.step();
    assert_eq!(chosen(&h), None);
}

/// #2419: a solid drawn without faces that wouldn't mesh says how many,
/// in its row and in the status line, until a whole mesh of it comes.
#[test]
fn faces_that_would_not_mesh_are_said_beside_the_solid_and_in_the_status_line() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    let (key, whole) = {
        let m = &h.state().opened().ws.model;
        let (k, b) = m.meshes.iter().next().expect("a mesh");
        (k.clone(), (**b).clone())
    };
    let row = format!("{} (solid)", key.1);
    let status = format!("{}/{}: 2 faces missing", key.0, key.1);
    h.get_by_label(&row);
    assert!(h.query_by_label(&status).is_none());
    let mut holed = whole.clone();
    holed.mesh.as_mut().unwrap().faults = vec![([0; 16], "BadDomain".into()); 2];
    let model = &mut h.state_mut().opened_mut().ws.model;
    assert!(model.take_mesh(&key.0, holed));
    h.run_steps(3);
    h.get_by_label(&format!("{row}: 2 faces missing"));
    h.get_by_label(&status);
    let model = &mut h.state_mut().opened_mut().ws.model;
    assert!(model.take_mesh(&key.0, whole));
    h.run_steps(3);
    h.get_by_label(&row);
    assert!(h.query_by_label(&status).is_none());
}

#[test]
fn the_window_keeps_its_size() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // Once it has held still, the size goes to `app.window`, from which
    // the next window opens.
    let saved = |p: &Project| p.ok(&["config", "get", "app.window"])["value"].clone();
    let t = Instant::now();
    while saved(&p)["size"] != serde_json::json!([1600.0, 1000.0]) {
        assert!(t.elapsed() < Duration::from_secs(30), "{}", saved(&p));
        h.step();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(saved(&p)["maximized"], false);
    let g = ryucad_app::ui::app::saved_geometry().unwrap();
    assert_eq!(g.size, [1600.0, 1000.0]);
}

#[test]
fn the_tree_groups_features_by_solid() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "slot",
        "--operation",
        "cut",
        "--target",
        "base",
        "--param",
        "x=4",
        "--param",
        "y=20",
        "--param",
        "z=2",
        "--origin",
        "8,-5,4",
    ]);
    p.ok(&[
        "feature", "add", "p", "boolean", "--id", "whole", "--op", "unite", "--target", "base",
        "--tool", "boss",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.meshes.len() == 1,
        _ => false,
    });
    h.step();
    // The base's solid, its chain, and the boss it consumed under the
    // boolean.
    h.get_by_label("base (solid)");
    common::expand_all(&mut h);
    h.get_by_label("base (box)");
    h.get_by_label("whole (boolean, unite)");
    h.get_by_label("boss (tool, consumed)");
    h.get_by_label("slot (box, cut)").click();
    frames(&mut h, |a| {
        a.opened().ws.model.made.is_some() && a.opened().ws.forms.form.is_some()
    });
    assert_eq!(
        h.state().opened().view.chosen,
        Some(("p".to_owned(), "slot".to_owned()))
    );
    // Its form says what it does to which solids.
    h.step();
    h.get_by(|n| {
        n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some("operation")
    });
    h.get_by_label("Targets, 1 of 2");
    h.get_by_label("base");
}

#[test]
fn a_click_selects_and_agents_see_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    click(&h, h.state().opened().view.rect.center());
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.len() == 1)
            && a.opened().ws.idle()
    });
    let mine = h.state().opened().ws.myself().unwrap().selection.clone();
    assert_eq!(p.ok(&["selection"])["selection"], serde_json::json!(mine));
    // Escape that closes a menu leaves it (#769)...
    h.get_by_label("File").click();
    h.run_steps(2);
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert!(!egui::Popup::is_any_open(&h.ctx));
    assert_eq!(h.state().opened().ws.myself().unwrap().selection, mine);
    // ...and the next Escape clears it.
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.is_empty())
    });
    click(&h, h.state().opened().view.rect.center());
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.len() == 1)
    });
    // Clicking the background clears it.
    click(
        &h,
        h.state().opened().view.rect.left_top() + egui::vec2(5.0, 5.0),
    );
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.is_empty())
    });
}

#[test]
fn orbiting_from_the_background_keeps_the_model_in_view() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    // The point under the press (the middle of the view from the
    // background): `ui.orbit_pivot`'s `cursor`, no longer the default.
    let _pivot = Pref::set(&p, "ui.orbit_pivot", "cursor", "centre");
    let mut h = window(&p);
    frames(&mut h, loaded);
    frames(&mut h, |a| {
        a.opened().view.nav.pivot == ryucad_app::core::nav::Pivot::Cursor
    });
    h.step();
    let rect = h.state().opened().view.rect;
    // Zoom in towards a corner of the model, well off the middle.
    let corner = rect.center() + egui::vec2(rect.width() * 0.18, rect.height() * 0.12);
    h.event(egui::Event::PointerMoved(corner));
    for _ in 0..12 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.step();
    }
    // The model fills the middle of the view.
    let under_middle = |h: &Harness<'static, App>| {
        let o = h.state().opened();
        let (lo, hi) = ryucad_app::core::pick::Picker::new(&o.ws.model)
            .bounds()
            .unwrap();
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let aspect = f64::from(rect.width() / rect.height());
        let pr = ryucad_app::core::nav::Projector::new(&o.view.nav.camera, aspect, centre, 0.05);
        let size = [f64::from(rect.width()), f64::from(rect.height())];
        ryucad_app::core::pick::Picker::new(&o.ws.model)
            .pick(&pr, size, [size[0] / 2.0, size[1] / 2.0])
            .is_some()
    };
    assert!(under_middle(&h), "zoomed in on the model");
    // Orbit from the background, a quarter turn or so.
    let start = rect.left_top() + egui::vec2(8.0, 8.0);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    for i in 1..10 {
        h.event(egui::Event::PointerMoved(
            start + egui::vec2(25.0 * i as f32, 0.0),
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: start + egui::vec2(225.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    // Turned about what was in the middle, the model is still there.
    assert!(
        under_middle(&h),
        "the orbit swung the model out of the middle"
    );
}

#[test]
fn rotation_is_free_about_the_middle_of_the_model_by_default() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    let o = h.state().opened();
    assert_eq!(o.view.nav.orbit, ryucad_app::core::nav::Orbit::Free);
    assert_eq!(o.view.nav.pivot, ryucad_app::core::nav::Pivot::Centre);
    let (lo, hi) = ryucad_app::core::pick::Picker::new(&o.ws.model)
        .bounds()
        .unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let (at, up) = (on_screen(&h, centre), o.view.nav.camera.basis().1);
    // A sideways drag from the background turns about the screen's up
    // through the model's middle: the middle stays put, up is kept.
    let rect = o.view.rect;
    let start = rect.left_top() + egui::vec2(8.0, 8.0);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    for i in 1..8 {
        h.event(egui::Event::PointerMoved(
            start + egui::vec2(20.0 * i as f32, 0.0),
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: start + egui::vec2(140.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(30);
    let o = h.state().opened();
    assert!(!o.view.nav.moving());
    assert_ne!(o.view.nav.camera.basis().2, [0.0; 3]);
    let moved = on_screen(&h, centre);
    assert!((moved - at).length() < 0.5, "{at:?} → {moved:?}");
    let now = o.view.nav.camera.basis().1;
    assert!(
        (0..3).all(|k| (now[k] - up[k]).abs() < 1e-9),
        "{up:?} → {now:?}"
    );
}

#[test]
fn rotate_about_a_cylinder_turns_about_its_axis_until_esc() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // with_part's boss: radius 3 mm, 8 mm tall, its axis Z through (0, 0, 5 mm).
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [-0.01, -0.01, 0.0],
            [0.02, 0.01, 0.015],
            ryucad::view::StandardView::Front,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    // The front of the boss, right-clicked: Rotate about.
    let at = on_screen(&h, [0.0, -0.003, 0.009]);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    let hover = h.state().opened().view.hover.clone().unwrap();
    assert!(hover.entity.starts_with("p/boss/"), "{}", hover.entity);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    context_item(&mut h, "Rotate about");
    frames(&mut h, |a| {
        a.opened().view.nav.about.is_some_and(|b| b.axis.is_some())
    });
    h.run_steps(2);
    h.get_by_label_contains("Rotating about p/boss/");
    let axis = [[0.0, 0.0, 0.005], [0.0, 0.0, 0.013]];
    let before = axis.map(|q| on_screen(&h, q));
    let drag = |h: &mut Harness<'static, App>, d: egui::Vec2| {
        let rect = h.state().opened().view.rect;
        let start = rect.left_top() + egui::vec2(8.0, 8.0);
        h.event(egui::Event::PointerMoved(start));
        h.event(egui::Event::PointerButton {
            pos: start,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        for i in 1..8 {
            h.event(egui::Event::PointerMoved(start + d * (i as f32 / 7.0)));
            h.step();
        }
        h.event(egui::Event::PointerButton {
            pos: start + d,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        });
        h.run_steps(30);
    };
    // Up and down does nothing about an axis.
    let camera = h.state().opened().view.nav.camera.clone();
    drag(&mut h, egui::vec2(0.0, 120.0));
    assert_eq!(h.state().opened().view.nav.camera, camera);
    // Sideways turns about it: the axis's points stay put on screen.
    drag(&mut h, egui::vec2(140.0, 0.0));
    assert_ne!(h.state().opened().view.nav.camera, camera);
    for (q, b) in axis.iter().zip(before) {
        let a = on_screen(&h, *q);
        assert!((a - b).length() < 0.5, "{q:?}: {b:?} → {a:?}");
    }
    // Esc clears it before anything else.
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| a.opened().view.nav.about.is_none());
}

#[test]
fn a_spacemouse_turns_the_view_and_its_buttons_run_commands() {
    use ryucad_app::core::spacemouse::{Event, Motion};
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let (devices, tx) = ryucad_app::ui::spacemouse::Devices::fake();
    h.state_mut().use_devices(devices);
    h.run_steps(2);
    let o = h.state().opened();
    assert_eq!(o.device.status, "Test SpaceMouse (fake)");
    let (lo, hi) = ryucad_app::core::pick::Picker::new(&o.ws.model)
        .bounds()
        .unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let (at, camera) = (on_screen(&h, centre), o.view.nav.camera.clone());
    // Twisted halfway for a few frames: the view turns about the model's
    // middle, which keeps its place on screen.
    tx.send(Event::Motion(Motion {
        t: [0.0; 3],
        r: [0.0, 175.0, 0.0],
    }))
    .unwrap();
    h.run_steps(10);
    tx.send(Event::Motion(Motion::default())).unwrap();
    h.run_steps(3);
    assert_ne!(h.state().opened().view.nav.camera, camera);
    let moved = on_screen(&h, centre);
    assert!((moved - at).length() < 0.5, "{at:?} → {moved:?}");
    // Let go, it stops.
    let still = h.state().opened().view.nav.camera.clone();
    h.run_steps(3);
    assert_eq!(h.state().opened().view.nav.camera, still);
    // Its Top button (2, by default) turns to the top view.
    tx.send(Event::Button {
        n: 2,
        pressed: true,
    })
    .unwrap();
    tx.send(Event::Button {
        n: 2,
        pressed: false,
    })
    .unwrap();
    frames(&mut h, |a| {
        let n = &a.opened().view.nav;
        !n.moving() && (n.camera.basis().2[2] + 1.0).abs() < 1e-9
    });
    // Turned off mid-deflection, the view stops where it is.
    tx.send(Event::Motion(Motion {
        t: [0.0; 3],
        r: [0.0, 175.0, 0.0],
    }))
    .unwrap();
    h.run_steps(3);
    let _off = Pref::set(&p, "input.spacemouse", "off", "auto");
    frames(&mut h, |a| {
        a.opened().ws.session.settings.text("input.spacemouse", "") == "off"
    });
    h.run_steps(2);
    let stopped = h.state().opened().view.nav.camera.clone();
    h.run_steps(5);
    assert_eq!(h.state().opened().view.nav.camera, stopped);
    assert_eq!(h.state().opened().device.status, "off (input.spacemouse)");
}

#[test]
fn the_hover_goes_when_the_pointer_leaves_the_view() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    let rect = h.state().opened().view.rect;
    let over = |h: &mut Harness<'static, App>, e: egui::Event| {
        h.event(e);
        h.step();
        h.step();
        h.state().opened().view.hover.is_some()
    };
    assert!(over(&mut h, egui::Event::PointerMoved(rect.center())));
    // Out of the window, and over a panel beside the view.
    assert!(!over(&mut h, egui::Event::PointerGone));
    assert!(over(&mut h, egui::Event::PointerMoved(rect.center())));
    let beside = egui::pos2(rect.min.x - 20.0, rect.center().y);
    assert!(!over(&mut h, egui::Event::PointerMoved(beside)));
    // Nor is its description left drawn.
    assert!(
        h.query_by(|n| n.label().is_some_and(|l| l.contains("face of")))
            .is_none()
    );
}

#[test]
fn a_trackpad_pans_orbits_and_pinches() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    let rect = h.state().opened().view.rect;
    h.event(egui::Event::PointerMoved(rect.center()));
    h.step();
    let camera = |h: &Harness<'static, App>| h.state().opened().view.nav.camera.clone();
    let fingers = |h: &Harness<'static, App>, modifiers: egui::Modifiers| {
        for _ in 0..5 {
            h.event(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(12.0, 6.0),
                modifiers,
                phase: egui::TouchPhase::Move,
                source: egui::MouseWheelSource::Trackpad,
            });
        }
    };
    let dist = |a: [f64; 3], b: [f64; 3]| {
        (0..3)
            .map(|k| (a[k] - b[k]) * (a[k] - b[k]))
            .sum::<f64>()
            .sqrt()
    };
    let unit = |c: &ryucad::view::Camera| {
        let d = dist(c.target, c.eye);
        [0, 1, 2].map(|k| (c.target[k] - c.eye[k]) / d)
    };
    // Two fingers pan: same distance and direction, moved.
    let before = camera(&h);
    fingers(&h, egui::Modifiers::NONE);
    h.step();
    let after = camera(&h);
    assert!(dist(after.target, before.target) > 1e-6, "panned");
    assert!((after.distance() - before.distance()).abs() < 1e-9);
    assert!(dist(unit(&after), unit(&before)) < 1e-9);
    // With Shift they orbit: the direction turns.
    let before = after;
    fingers(&h, egui::Modifiers::SHIFT);
    h.step();
    let after = camera(&h);
    assert!(dist(unit(&after), unit(&before)) > 1e-3, "orbited");
    // A pinch zooms in.
    let before = after;
    h.event(egui::Event::Zoom(1.5));
    h.step();
    assert!(
        camera(&h).distance() < before.distance() * 0.9,
        "pinched in"
    );
}

/// A part of 41 bodies, a small one first and the rest well away from it.
fn spread() -> Project {
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "sphere",
        "--id",
        "a",
        "--param",
        "radius=0.5",
    ]);
    for i in 0..40 {
        let (id, origin) = (format!("b{i}"), format!("{},0,0", 100 + 10 * i));
        p.ok(&[
            "feature", "add", "p", "box", "--id", &id, "--param", "x=10", "--param", "y=10",
            "--param", "z=10", "--origin", &origin,
        ]);
    }
    p
}

/// `p`'s window with all its meshes in, framing them again from a camera
/// elsewhere, a body a frame, and part of the way there.
fn mid_landing(p: &Project) -> Harness<'static, App> {
    let mut h = window(p);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.model.meshes.len() == 41 && !o.view.landing()
    });
    // Past the last mesh's frame, and the camera's last share.
    frames(&mut h, |a| !a.opened().ws.camera_due());
    let o = h.state_mut().opened_mut();
    o.view.landing_work = 1;
    o.view.nav.camera = ryucad::view::pan(&o.view.nav.camera, 3.0, 1.0);
    o.ws.view.refocused = true;
    for _ in 0..5 {
        h.step();
    }
    assert!(h.state().opened().view.landing(), "framed too soon");
    h
}

/// The camera that frames every point of the model from `c`'s side.
fn whole_fit(h: &Harness<'static, App>, c: &ryucad::view::Camera) -> ryucad::view::Camera {
    let o = h.state().opened();
    let points = ryucad_app::core::pick::Picker::new(&o.ws.model).points(None);
    let aspect = f64::from(o.view.rect.width() / o.view.rect.height());
    ryucad::view::refit_points(c, &points, aspect)
}

fn same_camera(a: &ryucad::view::Camera, b: &ryucad::view::Camera) -> bool {
    let near = |x: [f64; 3], y: [f64; 3]| (0..3).all(|k| (x[k] - y[k]).abs() < 1e-9);
    near(a.eye, b.eye) && near(a.target, b.target) && a.projection == b.projection
}

/// #2465: a model framed over many frames ends at the view one fit gives,
/// in one move, and the session hears only of that view.
#[test]
fn a_first_framing_over_many_frames_moves_once_and_is_shared_once_whole() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = spread();
    let mut h = mid_landing(&p);
    let heard = || p.ok(&["camera"])["camera"].clone();
    let before = heard();
    let camera = |h: &Harness<'static, App>| h.state().opened().view.nav.camera.clone();
    let (mut at, mut moves, mut steps) = (camera(&h), 0, 0);
    while h.state().opened().view.landing() {
        h.step();
        let now = camera(&h);
        if now != at {
            (at, moves) = (now, moves + 1);
        }
        steps += 1;
        if steps == 10 {
            assert!(h.state().opened().view.landing());
            assert_eq!(heard(), before, "a camera part of the way was shared");
        }
        assert!(steps < 200, "it never ended");
    }
    assert!(steps > 10, "{steps} frames");
    assert_eq!(moves, 1, "it moved part of the way");
    let c = h.state().opened().view.nav.camera.clone();
    assert!(same_camera(&c, &whole_fit(&h, &c)), "{c:?}");
    let t = Instant::now();
    loop {
        h.step();
        let now = heard();
        if now != before {
            let now: ryucad::view::Camera = serde_json::from_value(now).unwrap();
            assert!(same_camera(&now, &c), "{now:?} {c:?}");
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "never shared");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// #2465: the outermost body hidden or deleted part of the way through a
/// first framing, another moved past it or back, or the model then seen
/// from another side in a parallel projection: it ends at the view of what
/// is there, bodies looked at and left out before included.
#[test]
fn a_first_framing_begins_again_when_the_outermost_body_goes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = spread();
    let edit = |id, to| ["feature", "edit", "p", id, "--origin", to];
    for (how, args) in [
        ("hidden", &["hide", "p/b39"][..]),
        // One left out before, now the outermost, and then back inside.
        ("moved out", &edit("b20", "900,300,0")[..]),
        ("moved in", &edit("b20", "300,0,0")[..]),
        ("from another side", &edit("b38", "480,-200,50")[..]),
        ("deleted", &["feature", "delete", "p", "b38"][..]),
    ] {
        let mut h = mid_landing(&p);
        // Into the second pass, past what the first settled.
        for _ in 0..45 {
            h.step();
        }
        assert!(h.state().opened().view.landing(), "{how}: framed too soon");
        if how == "from another side" {
            let o = h.state_mut().opened_mut();
            let flat = ryucad::view::Projection::Orthographic { height: 1.0 };
            let side = ryucad::view::StandardView::Top;
            o.view.nav.camera = ryucad::view::frame([0.0; 3], [0.1; 3], side, flat);
        }
        let before = h.state().opened().ws.model.generation;
        p.ok(args);
        frames(&mut h, |a| {
            let o = a.opened();
            o.ws.model.generation != before && o.ws.idle() && !o.view.landing()
        });
        let c = h.state().opened().view.nav.camera.clone();
        assert!(same_camera(&c, &whole_fit(&h, &c)), "{how}: {c:?}");
    }
}

/// #2465: a load of 1,000 bodies whose framing never keeps up with what
/// arrives ends, however it went, at the view of every point of them all.
#[test]
fn a_load_ends_at_the_view_of_everything_however_it_arrives() {
    use ryucad::bench::scale::{Spec, write};
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::named("framed-load");
    let spec = Spec {
        races: false,
        ..Spec::parts(100)
    };
    let stage = tempfile::tempdir().unwrap();
    write(stage.path(), &spec, &[]);
    common::copy_project(stage.path(), &p.root);
    for work in [20, 16_384] {
        // In View throughout: Direct edit's bar would make the view shorter,
        // and a load already framed by then isn't framed again (#2634).
        let mut h = viewing_from(&p, egui::vec2(1600.0, 1000.0), 1.0, move |a| {
            a.opened_mut().view.landing_work = work;
        });
        let t = Instant::now();
        loop {
            h.step();
            let o = h.state().opened();
            let root = o.ws.part("root").map_or(0, |r| r.solids.len());
            if root >= 1000 && o.ws.model.meshes.len() >= root && o.ws.idle() && !o.view.landing() {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(120), "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
        let c = h.state().opened().view.nav.camera.clone();
        assert!(same_camera(&c, &whole_fit(&h, &c)), "{work} a frame: {c:?}");
    }
}

/// #2496: a camera someone else set part of the way there (one followed,
/// and let go) is where the framing begins again.
#[test]
fn a_first_framing_goes_on_from_a_camera_let_go() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = spread();
    let mut h = mid_landing(&p);
    let nav = &mut h.state_mut().opened_mut().view.nav;
    let let_go = ryucad::view::orbit(&nav.camera, nav.camera.target, 0.7, 0.3);
    nav.camera = let_go.clone();
    let want = whole_fit(&h, &let_go);
    frames(&mut h, |a| !a.opened().view.landing());
    let c = h.state().opened().view.nav.camera.clone();
    assert!(same_camera(&c, &want), "{c:?} {want:?}");
}

/// #2465: a hand on the camera ends the first framing, and what keeps or
/// turns the camera takes the whole framing, not part of it.
#[test]
fn a_first_framing_gives_way_to_a_hand_and_is_whole_for_what_keeps_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = spread();
    let mut h = mid_landing(&p);
    let start = h.state().opened().view.rect.center();
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(start));
    h.event(button(start, true));
    for i in 1..6 {
        h.event(egui::Event::PointerMoved(
            start + egui::vec2(25.0 * i as f32, 0.0),
        ));
        h.step();
    }
    assert!(!h.state().opened().view.landing(), "still framing");
    let d = h.state().opened().view.nav.camera.distance();
    // Held still, then let go: nothing else moves it.
    let held = h.state().opened().view.nav.camera.clone();
    for _ in 0..5 {
        h.step();
        assert!(same_camera(&h.state().opened().view.nav.camera, &held));
    }
    h.event(button(start + egui::vec2(125.0, 0.0), false));
    for _ in 0..10 {
        h.step();
    }
    let after = h.state().opened().view.nav.camera.distance();
    assert!((after - d).abs() < 1e-9 * d, "{after} was {d}");
    drop(h);

    // The Markup bar, opened part of the way there.
    let mut h = mid_landing(&p);
    let ctx = h.ctx.clone();
    ryucad_app::ui::commands::run(h.state_mut().opened_mut(), &ctx, "annotation.markup", None);
    let m = h.state().opened().ws.annotations.markup.as_ref();
    let kept = m.expect("the bar is open").camera.clone();
    assert!(same_camera(&kept, &whole_fit(&h, &kept)), "{kept:?}");
}

#[test]
fn the_first_view_frames_the_whole_model() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // A tiny first body, then many well away from it: their meshes arrive
    // over many frames.
    let p = spread();
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.meshes.len() == 41,
        _ => false,
    });
    for _ in 0..3 {
        h.step();
    }
    let o = h.state().opened();
    let (lo, hi) = ryucad_app::core::pick::Picker::new(&o.ws.model)
        .bounds()
        .unwrap();
    let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
    let aspect = f64::from(o.view.rect.width() / o.view.rect.height());
    let pr = ryucad_app::core::nav::Projector::new(&o.view.nav.camera, aspect, centre, 0.2);
    for corner in 0..8 {
        let c = [0, 1, 2].map(|k| if corner >> k & 1 == 1 { hi[k] } else { lo[k] });
        let n = pr.ndc(c).unwrap();
        assert!(
            n[0].abs() <= 1.0 && n[1].abs() <= 1.0,
            "{c:?} is out of view at {n:?}"
        );
    }
}

#[test]
fn an_agents_highlight_shows_its_label() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let faces = p.ok(&["inspect", "p", "boss"])["bodies"][0]["faces"].clone();
    let top = format!("p/boss/{}", faces[0]["name"].as_str().unwrap());
    p.ok(&["highlight", &top, "--label", "check this"]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .people
            .all
            .values()
            .any(|p| !p.highlights.is_empty())
    });
    h.step();
    // Its chip names who made it and why.
    h.get_by_label("agent · check this");
    // Cleared, it goes.
    p.ok(&["highlight", "--clear"]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .people
            .all
            .values()
            .all(|p| p.highlights.is_empty())
    });
    h.step();
    assert!(h.query_by_label("agent · check this").is_none());
}

#[test]
fn a_highlight_label_stays_inside_the_view() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::app::Screen;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let faces = p.ok(&["inspect", "p", "boss"])["bodies"][0]["faces"].clone();
    let top = format!("p/boss/{}", faces[0]["name"].as_str().unwrap());
    let text = "a long label that would run past the edge of the view";
    p.ok(&["highlight", &top, "--label", text]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .people
            .all
            .values()
            .any(|p| !p.highlights.is_empty())
    });
    h.step();
    // Its chip names who made it, and cuts the label short (hover has it
    // whole).
    let chip: String = format!("agent · {text}").chars().take(39).collect();
    let chip = format!("{chip}…");
    h.get_by_label(&chip);
    // Panned in steps, the model goes to the right edge and past it; the
    // label is shown only while it fits, or kept inside.
    let mut shown = 0;
    for _ in 0..40 {
        if let Screen::Opened(o) = &mut h.state_mut().screen {
            o.view.nav.camera = ryucad::view::pan(&o.view.nav.camera, -0.03, 0.0);
        }
        h.run_steps(2);
        let view = h.state().opened().view.rect;
        if let Some(label) = h.query_by_label(&chip) {
            shown += 1;
            assert!(
                view.contains_rect(label.rect()),
                "{:?} outside {view:?}",
                label.rect()
            );
        }
    }
    assert!(shown > 0);
}

#[test]
fn the_history_tab_keeps_the_view_its_size() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.run_steps(2);
    let before = h.state().opened().view.rect;
    // Whatever the history holds (here, the commits of the checkout the
    // tests run in, if any), the view stays as it was.
    h.get_by_label("History").click();
    frames(&mut h, |a| a.opened().ws.activity.history.is_some());
    h.run_steps(2);
    assert_eq!(h.state().opened().view.rect, before);
}

#[test]
fn the_window_follows_an_agent_until_the_human_navigates() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["status", "drilling the boss"]);
    p.ok(&["camera", "--view", "front"]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .people
            .all
            .values()
            .any(|p| p.camera.is_some() && p.name == "agent")
    });
    h.step();
    // The People strip and the activity feed both show the status.
    assert!(h.get_all_by_label("drilling the boss").next().is_some());
    h.get_by_label("Follow").click();
    frames(&mut h, |a| a.opened().ws.session.following.is_some());
    h.step();
    let agent = h.state().opened().ws.followed_camera().unwrap().clone();
    assert_eq!(h.state().opened().view.nav.camera, agent);
    // The window shares the camera it shows: the agent's.
    let followed = h.state().opened().ws.session.following.clone().unwrap();
    let t = Instant::now();
    while p.ok(&["camera"])["camera"] != p.ok(&["camera", "--of", &followed])["camera"] {
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the window's camera isn't shared"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(50));
    }
    // A drag in the viewport takes the camera back.
    let c = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(c));
    h.event(egui::Event::PointerButton {
        pos: c,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    for i in 1..6 {
        h.event(egui::Event::PointerMoved(
            c + egui::vec2(10.0 * i as f32, 0.0),
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: c + egui::vec2(50.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert_eq!(h.state().opened().ws.session.following, None);
    assert_ne!(h.state().opened().view.nav.camera, agent);
}

/// #1027: showing another part leaves the Properties tile empty, not on
/// the chosen feature of the part no longer shown; showing it again puts
/// the feature back.
#[test]
fn the_property_panel_follows_the_shown_part() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["part", "create", "q"]);
    p.ok(&[
        "feature", "add", "q", "box", "--id", "b", "--param", "x=5", "--param", "y=5", "--param",
        "z=5",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        matches!(a.screen, ryucad_app::ui::app::Screen::Opened(_))
            && a.opened().ws.idle()
            && a.opened().ws.model.parts.len() == 2
    });
    p.ok(&["focus", "p"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("p")
    });
    h.run_steps(2);
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.run_steps(2);
    h.get_by_label("Cylinder boss, p");
    p.ok(&["focus", "q"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("q")
    });
    h.run_steps(2);
    assert!(h.query_by_label("Cylinder boss, p").is_none());
    h.get_by_label("Choose a feature in the tree to see and edit it");
    p.ok(&["focus", "p"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("p")
    });
    h.run_steps(2);
    h.get_by_label("Cylinder boss, p");
}

#[test]
fn the_window_follows_agents_work_and_an_agent_s_ask() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.run_steps(2);
    // Off to start with, whatever an earlier test of this binary left in
    // the preferences it shares (its default is `config.rs`' test).
    p.ok(&["config", "set", "view.follow_work", "false"]);
    frames(&mut h, |a| {
        a.opened().ws.session.settings.get("view.follow_work") == Some(&serde_json::json!(false))
    });
    assert!(!h.state().opened().ws.follows_work());
    menu(&mut h, "View", "Follow agents' work");
    frames(&mut h, |a| a.opened().ws.follows_work());
    // The agent builds far from the view: the view takes it in.
    p.ok(&[
        "feature", "add", "p", "box", "--id", "far", "--param", "x=5", "--param", "y=5", "--param",
        "z=5", "--origin", "400,0,0",
    ]);
    frames(&mut h, |a| {
        let o = a.opened();
        let r = o.view.rect;
        let aspect = f64::from(r.width().max(1.0) / r.height().max(1.0));
        ryucad_app::core::pick::Picker::new(&o.ws.model)
            .bounds()
            .is_some_and(|(lo, hi)| {
                hi[0] >= 0.4
                    && !o.view.nav.moving()
                    && ryucad_app::core::work::in_view(&o.view.nav.camera, aspect, lo, hi, 1.0)
            })
    });
    // The strip shows the same state, and turns it off.
    h.get_by_label("Follow work").click();
    frames(&mut h, |a| !a.opened().ws.follows_work());
    // An agent asks the window to follow it.
    p.ok(&["camera", "--view", "front"]);
    p.ok(&["follow"]);
    frames(&mut h, |a| a.opened().ws.session.following.is_some());
    h.step();
    // A drag in the viewport takes the camera back, and says so.
    let c = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(c));
    h.event(egui::Event::PointerButton {
        pos: c,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    for i in 1..6 {
        h.event(egui::Event::PointerMoved(
            c + egui::vec2(10.0 * i as f32, 0.0),
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: c + egui::vec2(50.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert_eq!(h.state().opened().ws.session.following, None);
    assert!(
        h.state()
            .opened()
            .ws
            .toasts
            .shown()
            .iter()
            .any(|t| t.text == "Following agent: your move stopped it")
    );
    // The session hears it ended.
    let me = h.state().opened().ws.me().to_owned();
    let t = Instant::now();
    loop {
        let list = p.ok(&["participants"]);
        let mine = list["participants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["id"] == me.as_str())
            .unwrap()["following"]
            .clone();
        if mine.is_null() {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "the session still follows"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_parameter_is_edited_in_the_property_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    // The radius field holds the value as written; a person types over it.
    let field = h.get_all_by_value("3 mm").next().unwrap();
    field.set_text_value_accesskit("4.5 mm");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "boss"]);
    assert_eq!(shown["params"]["radius"]["value"], "4.5 mm");
}

#[test]
fn a_fillets_radius_is_edited_in_the_property_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    // The base's vertical edge at x = 20, y = 10 mm.
    let body = p.ok(&["inspect", "p", "base"])["bodies"][0].clone();
    let corner = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let dir = &e["curve"]["dir"];
            let o = &e["curve"]["origin"];
            e["curve"]["type"] == "line"
                && dir[2].as_f64().unwrap().abs() == 1.0
                && (o[0].as_f64().unwrap() - 0.02).abs() < 1e-12
                && (o[1].as_f64().unwrap() - 0.01).abs() < 1e-12
        })
        .map(|e| format!("p/base/{}", e["name"].as_str().unwrap()))
        .unwrap();
    p.ok(&[
        "feature", "add", "p", "fillet", "--id", "round", "--radius", "1", "--edge", &corner,
    ]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("round (fillet)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    // Its edge and propagation are shown; its radius is typed over.
    h.get_by_label(&format!("edge {}", &corner[corner.len() - 8..]));
    h.get_by_label("propagate along tangent chains");
    let field = h.get_all_by_value("1 mm").next().unwrap();
    field.set_text_value_accesskit("1.5 mm");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "round"]);
    assert_eq!(shown["groups"][0]["radius"]["value"], "1.5 mm");
}

#[test]
fn a_patterns_count_is_edited_in_the_property_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[{"op": "add", "type": "point", "at": [14, 3]},
                  {"op": "add", "type": "fix", "a": "p1"}]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--target",
        "base",
        "--diameter",
        "1",
        "--depth",
        "2",
    ]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "pattern",
        "--id",
        "row",
        "--seed",
        "h",
        "--direction",
        "y",
        "--spacing",
        "2",
        "--count",
        "3",
    ]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("row (pattern, cut)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    // Its seed and reversal are shown; its count is typed over.
    h.get_by_label("h");
    h.get_by_label("against the direction");
    let field = h.get_all_by_value("3").next().unwrap();
    field.set_text_value_accesskit("4");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "row"]);
    assert_eq!(shown["count"]["value"], "4");
}

#[test]
fn the_activity_tab_undoes_and_ctrl_z_does_too() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=5"]);
    // The edit's own entry: the part's making may be listed before it
    // comes (#2573).
    frames(&mut h, |a| {
        a.opened()
            .ws
            .activity
            .entries
            .iter()
            .any(|e| e["method"] == "feature.edit")
    });
    h.step();
    // It names what it changed, as a chip (the part's making has one too).
    assert!(h.get_all_by_label("p/boss").count() >= 2);
    // The agent's toast has an Undo of its own: out of the way.
    h.state_mut().opened_mut().ws.toasts = Default::default();
    h.step();
    // Its row's arrow undoes it.
    h.get_by_label("Undo: edited p/boss").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .activity
            .entries
            .iter()
            .any(|e| e["kind"] == "undo")
    });
    let radius =
        |p: &Project| p.ok(&["feature", "show", "p", "boss"])["params"]["radius"]["value"].clone();
    assert_eq!(radius(&p), "3 mm");
    // That undo was the window's own: Shift+Ctrl+Z redoes it.
    h.key_press_modifiers(
        egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
        egui::Key::Z,
    );
    frames(&mut h, |a| {
        a.opened()
            .ws
            .activity
            .entries
            .iter()
            .any(|e| e["kind"] == "redo")
    });
    assert_eq!(radius(&p), "5 mm");
    // Ctrl+Y redoes too, as Windows has it.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    frames(&mut h, |a| {
        a.opened().ws.idle()
            && a.opened()
                .ws
                .activity
                .entries
                .iter()
                .filter(|e| e["kind"] == "undo")
                .count()
                == 2
    });
    assert_eq!(radius(&p), "3 mm");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Y);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .activity
            .entries
            .iter()
            .filter(|e| e["kind"] == "redo")
            .count()
            == 2
    });
    assert_eq!(radius(&p), "5 mm");
}

#[test]
fn preferences_change_the_window_whoever_sets_them() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Edit", "Preferences…");
    frames(&mut h, |a| {
        a.opened().dialogs.preferences && !a.opened().ws.session.settings.all.is_empty()
    });
    h.step();
    // It says what the disk cache holds, and clears it: the button is
    // enabled only once the cache says it is (a click before that is
    // lost, #971).
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .cache
            .as_ref()
            .is_some_and(|c| c["enabled"] == true)
    });
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Clear cache")
        .click();
    // Cleared: the clear's answer says what it removed, but the dialog
    // reads the cache again every two seconds and a read queued behind the
    // clear replaces that answer at once, so its entries at 0 count too
    // (#971: the wait timed out for good, 120 s or 30).
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .cache
            .as_ref()
            .is_some_and(|c| c["removed"].is_object() || c["entries"] == 0)
    });
    assert_eq!(p.ok(&["cache", "stats"])["entries"], 0);
    let edges = h.state().opened().view.edges;
    h.get_by_role_and_label(egui::accesskit::Role::CheckBox, "Draw edges")
        .click();
    frames(&mut h, |a| a.opened().view.edges != edges);
    assert_eq!(p.ok(&["config", "get", "display.edges"])["value"], !edges);
    // An agent picks the dark theme; the window follows.
    p.ok(&["config", "set", "ui.theme", "dark"]);
    frames(&mut h, |a| {
        a.opened().ws.session.settings.text("ui.theme", "") == "dark"
    });
    h.step();
    assert_eq!(
        h.ctx.options(|o| o.theme_preference),
        egui::ThemePreference::Dark
    );
    // And a style: the window takes its colours, the viewport too.
    p.ok(&["config", "set", "ui.style", "graphite"]);
    frames(&mut h, |a| a.opened().view.look == Look::Graphite);
    assert_eq!(
        h.ctx.style_of(egui::Theme::Dark).visuals.panel_fill,
        Look::Graphite.style(true).visuals.panel_fill
    );
    // The shared cache: a server, and a token kept apart from the
    // preferences.
    // A server that refuses at once: no name to look up, no network (#971).
    let url = "http://127.0.0.1:1";
    type_into(&mut h, "Shared cache server", url);
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().ws.session.settings.text("cache.remote", "") == url
    });
    assert_eq!(p.ok(&["config", "get", "cache.remote"])["value"], url);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .cache
            .as_ref()
            .is_some_and(|c| c["remote"]["url"] == url)
    });
    type_into(&mut h, "Token", "ryc_window");
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Save token")
        .click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .cache_token
            .as_ref()
            .is_some_and(|t| t["token"] == "file")
    });
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Forget token")
        .click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .cache_token
            .as_ref()
            .is_some_and(|t| t["token"].is_null())
    });
    p.ok(&["config", "set", "ui.style", "drafting"]);
    p.ok(&["config", "set", "ui.theme", "system"]);
    p.ok(&["config", "set", "display.edges", "true"]);
    p.ok(&["config", "set", "cache.remote", "\"\""]);
}

#[test]
fn a_damaged_project_is_repaired_then_opened() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["daemon", "stop"]);
    std::fs::remove_file(p.root.join("ryucad.json")).unwrap();
    let mut h = window(&p);
    let damaged = |a: &App| match &a.screen {
        ryucad_app::ui::app::Screen::Damaged(d) => d.0.report.is_some(),
        _ => false,
    };
    frames(&mut h, damaged);
    h.step();
    h.get_by_label("missing_manifest");
    // It says what a repair changes, and promises no undo it can't give
    // (the project has no daemon, so no activity, until it opens).
    h.get_by_label(
        "Nothing is changed until you choose a repair, and a repair changes only the files in its planned changes. Git has the files as they were committed.",
    );
    h.get_by_label("Repair").click();
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Damaged(d) => d.0.openable() && !d.0.busy(),
        _ => false,
    });
    h.step();
    // It says so.
    h.get_by_label("This project is repaired and ready to open");
    assert!(h.query_by_label("This project needs repair").is_none());
    // What a repair would change is said only while one is left to make.
    let left = match &h.state().screen {
        ryucad_app::ui::app::Screen::Damaged(d) => d.0.report.as_ref().unwrap()["issues"]
            .as_array()
            .is_some_and(|i| !i.is_empty()),
        _ => unreachable!(),
    };
    assert_eq!(
        h.query_by_label(
            "Nothing is changed until you choose a repair, and a repair changes only the files in its planned changes. Git has the files as they were committed.",
        )
        .is_some(),
        left
    );
    h.get_by_label("Open project").click();
    frames(&mut h, |a| {
        matches!(a.screen, ryucad_app::ui::app::Screen::Opened(_)) && loaded(a)
    });
}

#[test]
fn the_start_window_reopens_recent_projects_and_creates_new_ones() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::core::thumbs;
    use ryucad_app::ui::app::Screen;
    let p = Project::named("bracket").with_part();
    let thumbnail = thumbs::path_in(&thumbs::folder().unwrap(), &p.root);
    let _ = std::fs::remove_file(&thumbnail);
    // Opening a project records it as recent.
    let mut h = window(&p);
    frames(&mut h, |a| loaded(a) && a.opened().ws.idle());
    // Other tests open projects too, so it is somewhere in the list.
    let recent = |p: &Project| p.ok(&["config", "get", "app.recent_projects"])["value"].clone();
    frames(&mut h, |_| {
        recent(&p)
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(p.root))
    });
    // Its first full rebuild in: the window asks its daemon for the
    // thumbnail, a render 256 by 192.
    frames(&mut h, |_| thumbnail.is_file());
    // File > Close goes back to the start window, which lists it with its
    // thumbnail, made again as the window closed.
    menu(&mut h, "File", "Close");
    frames(&mut h, |a| match &a.screen {
        Screen::Start(s) => s.recent.contains(&p.root),
        _ => false,
    });
    h.step();
    match &h.state().screen {
        Screen::Start(s) => {
            let t = s.thumbnails[&p.root].as_ref().expect("a thumbnail");
            assert_eq!(t.size, thumbs::SIZE);
            let age = std::time::SystemTime::now()
                .duration_since(t.written)
                .unwrap();
            assert!(age < Duration::from_secs(60), "{age:?}");
        }
        _ => unreachable!(),
    }
    // Other tests' projects are recent too: scroll to this one first.
    // Its card is a button by its name (the agent card says it too).
    let card = |h: &Harness<'static, App>| {
        h.get_by_role_and_label(egui::accesskit::Role::Button, "bracket")
            .rect()
    };
    h.get_by_role_and_label(egui::accesskit::Role::Button, "bracket")
        .scroll_to_me();
    // Scrolling is animated: click once it has stopped, or the click
    // lands on a neighbour (another test's project, maybe deleted).
    let mut at = card(&h);
    loop {
        h.step();
        let now = card(&h);
        if now == at {
            break;
        }
        at = now;
    }
    h.get_by_role_and_label(egui::accesskit::Role::Button, "bracket")
        .click();
    frames(&mut h, loaded);
    // A folder that isn't a project is offered as a new one.
    let empty = p.root.parent().unwrap().join("empty");
    std::fs::create_dir(&empty).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&empty), ryucad()));
    frames(
        &mut h,
        |a| matches!(&a.screen, Screen::Start(s) if s.not_a_project.is_some()),
    );
    h.step();
    h.get_by_label("Create a project here").click();
    frames(&mut h, |a| {
        matches!(a.screen, Screen::Opened(_)) && a.opened().ws.idle()
    });
    assert!(p.root.parent().unwrap().join("empty/ryucad.json").is_file());
}

#[test]
fn new_project_and_open_sample_from_the_start_window() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::app::Screen;
    use ryucad_app::ui::start::Pick;
    let p = Project::named("start");
    let base = p.root.parent().unwrap().join("from-start");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(|cc| App::open(&cc.egui_ctx, None, ryucad()));
    // The OS's dialog is the test's: each choice gives the next folder.
    let chosen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<std::path::PathBuf>::new()));
    let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Pick>::new()));
    let (c, a) = (chosen.clone(), asked.clone());
    h.state_mut().choose_folder = Some(Box::new(move |why| {
        a.lock().unwrap().push(why);
        c.lock().unwrap().pop()
    }));
    let choose = |dir: &std::path::Path| chosen.lock().unwrap().push(dir.to_path_buf());
    h.step();
    // New project…: an empty folder becomes a project and opens.
    let new = base.join("new");
    choose(&new);
    h.get_by_label("New project…").click();
    frames(&mut h, |a| {
        matches!(a.screen, Screen::Opened(_)) && a.opened().ws.idle()
    });
    assert!(new.join("ryucad.json").is_file());
    assert_eq!(asked.lock().unwrap().pop(), Some(Pick::New));
    menu(&mut h, "File", "Close");
    frames(&mut h, |a| matches!(a.screen, Screen::Start(_)));
    // Open sample… into a folder holding something: refused before
    // anything is written, with a card saying why.
    let full = base.join("full");
    std::fs::create_dir_all(&full).unwrap();
    std::fs::write(full.join("notes.txt"), b"mine").unwrap();
    choose(&full);
    h.step();
    h.get_by_label("Open sample…").click();
    frames(
        &mut h,
        |a| matches!(&a.screen, Screen::Start(s) if s.error.is_some()),
    );
    h.step();
    h.get_by_label_contains("isn't empty");
    assert_eq!(std::fs::read_dir(&full).unwrap().count(), 1);
    h.get_by_label("Close").click();
    frames(
        &mut h,
        |a| matches!(&a.screen, Screen::Start(s) if s.error.is_none()),
    );
    // Into an empty one: the sample, opened, its model built.
    let sample = base.join("sample");
    choose(&sample);
    h.get_by_label("Open sample…").click();
    frames(&mut h, |a| {
        matches!(a.screen, Screen::Opened(_))
            && a.opened().ws.idle()
            && ["bracket", "pin", "rig"]
                .iter()
                .all(|id| a.opened().ws.part(id).is_some())
    });
    assert_eq!(asked.lock().unwrap().pop(), Some(Pick::Sample));
    assert!(
        h.state()
            .opened()
            .ws
            .part("rig")
            .is_some_and(|p| p.assembly)
    );
    // It rebuilds clean and checks clean, as an agent finds it.
    let out = common::ryucad_cmd(&ryucad().exe)
        .arg("check")
        .current_dir(&sample)
        .output()
        .unwrap();
    let checked: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    // Interference isn't run unasked (design 525): the sample's assembly
    // says so, and nothing else is found.
    let findings = checked["result"]["findings"].as_array().unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f["code"] == "interference_not_checked"),
        "{checked}"
    );
    assert!(
        findings
            .iter()
            .all(|f| f["code"] == "interference_not_checked" && f["severity"] == "info"),
        "{checked}"
    );
}

#[test]
fn ctrl_w_closes_the_project_and_menus_show_their_shortcuts() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::app::Screen;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.get_by_label("File").click();
    h.run_steps(2);
    let close = h.ctx.format_shortcut(&egui::KeyboardShortcut::new(
        egui::Modifiers::COMMAND,
        egui::Key::W,
    ));
    h.get_by_label_contains(&close);
    h.key_press(egui::Key::Escape);
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::W);
    frames(&mut h, |a| matches!(a.screen, Screen::Start(_)));
}

#[test]
fn dialogs_open_clear_of_the_menus() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let menus = h.get_by_label("File").rect().bottom();
    for (m, item, title) in [
        ("Edit", "Preferences…", "Preferences"),
        ("Project", "Settings…", "Project settings"),
        ("Project", "Doctor…", "Doctor"),
    ] {
        menu(&mut h, m, item);
        h.run_steps(3);
        let top = h.get_by_label(title).rect().top();
        assert!(top > menus, "{title} at {top}, over the menus (to {menus})");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
    }
}

#[test]
fn a_typed_folder_path_opens_without_the_os_dialog() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::app::Screen;
    let p = Project::new().with_part();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1000.0, 700.0))
        .wgpu()
        .build_eframe(|cc| App::open(&cc.egui_ctx, None, ryucad()));
    h.step();
    h.get_by_label("Folder path").click();
    h.step();
    h.get_by_label("Folder path")
        .type_text(&p.root.display().to_string());
    h.step();
    h.get_by_label("Open folder").click();
    frames(&mut h, |a| {
        matches!(a.screen, Screen::Opened(_)) && a.opened().ws.idle()
    });
    assert_eq!(h.state().opened().ws.root, p.root);
}

#[test]
fn the_viewport_shows_the_colours_it_draws() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.run_steps(3);
    let rect = h.state().opened().view.rect;
    let (dark, ppp) = (
        h.ctx.global_style().visuals.dark_mode,
        h.ctx.pixels_per_point(),
    );
    let img = h.render().unwrap();
    // A corner of the viewport: background, framed with a margin.
    let at = rect.min + egui::vec2(6.0, 6.0);
    let px = img.get_pixel((at.x * ppp) as u32, (at.y * ppp) as u32).0;
    let want = h
        .state()
        .opened()
        .view
        .look
        .viewport_background(dark, ryucad_app::ui::style::Contrast::Normal)
        .map(|c| (c * 255.0).round() as u8);
    assert!(
        px.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3),
        "the background shows as {px:?}, drawn as {want:?}"
    );
}

fn sketched(app: &App) -> bool {
    loaded(app) && app.opened().ws.model.sketches.len() == 1
}

/// Where model point `p` is in the window now.
fn on_screen(h: &Harness<'static, App>, p: [f64; 3]) -> egui::Pos2 {
    let o = h.state().opened();
    let rect = o.view.rect;
    let aspect = f64::from(rect.width() / rect.height());
    let pr = ryucad_app::core::nav::Projector::new(&o.view.nav.camera, aspect, p, 0.05);
    let n = pr.ndc(p).unwrap();
    egui::pos2(
        rect.min.x + ((n[0] + 1.0) / 2.0) as f32 * rect.width(),
        rect.min.y + ((1.0 - n[1]) / 2.0) as f32 * rect.height(),
    )
}

#[test]
fn a_click_on_a_cut_face_selects_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // A pocket 6 × 4 × 2 mm cut into the base's top.
    let p = Project::new().with_part();
    p.ok(&[
        "feature",
        "add",
        "p",
        "box",
        "--id",
        "pocket",
        "--operation",
        "cut",
        "--target",
        "base",
        "--param",
        "x=6",
        "--param",
        "y=4",
        "--param",
        "z=2",
        "--origin",
        "10,3,3",
    ]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    // Looking down into the pocket, framed: its floor fills the view.
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [0.009, 0.002, 0.003],
            [0.017, 0.008, 0.005],
            ryucad::view::StandardView::Top,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    // The middle of the pocket's floor: a face of the base the cut made.
    let at = on_screen(&h, [0.013, 0.005, 0.003]);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    let hover = h.state().opened().view.hover.clone().unwrap();
    assert_eq!(hover.kind.as_str(), "face");
    let name = hover.entity.strip_prefix("p/base/").unwrap().to_owned();
    let floor = p.ok(&["inspect", "p"])["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|b| b["faces"].as_array().unwrap().clone())
        .find(|f| f["name"] == name)
        .unwrap();
    assert_eq!(floor["origin"], serde_json::json!({"feature": "pocket"}));
    let z = floor["surface"]["frame"]["origin"][2].as_f64().unwrap();
    assert!((z - 0.003).abs() < 1e-12, "{floor}");
    click(&h, at);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == [hover.entity.clone()])
            && a.opened().ws.idle()
    });
    assert_eq!(
        p.ok(&["selection"])["selection"],
        serde_json::json!([hover.entity])
    );
}

/// Every solid of part `e` meshed: an inserted project's window loaded.
fn inserted(app: &App) -> bool {
    let ryucad_app::ui::app::Screen::Opened(o) = &app.screen else {
        return false;
    };
    o.ws.idle()
        && o.ws.model.parts.get("e").is_some_and(|p| {
            !p.solids.is_empty()
                && p.solids.iter().all(|s| {
                    o.ws.model
                        .meshes
                        .contains_key(&("e".to_owned(), s.id.clone()))
                })
        })
        && !o.ws.pdm.states.by_part.is_empty()
}

#[test]
fn an_inserted_face_is_picked_by_its_full_reference() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_inserts();
    let mut h = window(&p);
    frames(&mut h, inserted);
    // The insert is one row, behind B, its acted-on base under it.
    h.get_by_label("brd (insert of pcb @ label A, behind, 2 solids)");
    h.get_by_label("d (delete brd/boss)");
    // Looking down on the inserted base's top, 25 mm up.
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [0.0, 0.0, 0.02],
            [0.02, 0.01, 0.025],
            ryucad::view::StandardView::Top,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    let at = on_screen(&h, [0.012, 0.006, 0.025]);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    let hover = h.state().opened().view.hover.clone().unwrap();
    assert_eq!(hover.kind.as_str(), "face");
    assert!(hover.entity.starts_with("e/brd/base/"), "{}", hover.entity);
    click(&h, at);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == [hover.entity.clone()])
            && a.opened().ws.idle()
    });
    // The CLI reads the same reference, and inspect finds the face in the
    // inserted solid (as nub left it: `inspect e` counts inserted solids
    // under their insert rather than listing them).
    assert_eq!(
        p.ok(&["selection"])["selection"],
        serde_json::json!([hover.entity])
    );
    let name = hover.entity.rsplit('/').next().unwrap();
    let all = p.ok(&["inspect", "e", "nub"]);
    let body = all["bodies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["solid"] == "brd/base")
        .unwrap_or_else(|| panic!("{all}"));
    assert!(
        body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["name"] == name)
    );
}

#[test]
fn an_inserts_pin_is_previewed_and_moved_from_its_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_inserts();
    let mut h = window(&p);
    frames(&mut h, inserted);
    h.get_by_label("brd (insert of pcb @ label A, behind, 2 solids)")
        .click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.of.is_some())
    });
    h.step();
    h.get_by_label("Update to B").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .insert_preview
            .as_ref()
            .is_some_and(|p| p.answer.is_some())
    });
    h.step();
    h.get_by_label("Moving the pin to label B: 1 solid changed");
    h.get_by_label("Nothing fails after it");
    assert_eq!(p.ok(&["feature", "show", "e", "brd"])["rev"]["label"], "A");
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    assert_eq!(p.ok(&["feature", "show", "e", "brd"])["rev"]["label"], "B");
}

#[test]
fn hovering_a_tapped_hole_shows_its_spec() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // A 30 × 30 × 6 mm plate, one M3 through hole at its centre.
    let p = Project::new();
    p.ok(&["part", "create", "p"]);
    p.ok(&[
        "feature", "add", "p", "box", "--id", "plate", "--param", "x=30", "--param", "y=30",
        "--param", "z=6",
    ]);
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,6",
    ]);
    let ops = r#"[{"op": "add", "type": "point", "at": [15, 15]},
                  {"op": "add", "type": "fix", "a": "p1"}]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    p.ok(&[
        "feature",
        "add",
        "p",
        "hole",
        "--id",
        "h",
        "--sketch",
        "s",
        "--spec",
        "M3x0.5-6H THRU",
    ]);
    let mut h = window(&p);
    // One body, the plate (`loaded` waits for `with_part`'s two).
    frames(&mut h, |a| {
        matches!(&a.screen, ryucad_app::ui::app::Screen::Opened(o)
            if o.ws.idle() && o.ws.model.meshes.len() == 1)
    });
    let t = Instant::now();
    while !h
        .state()
        .opened()
        .ws
        .model
        .holes
        .get("p")
        .is_some_and(|t| !t.rows.is_empty())
    {
        let m = &h.state().opened().ws.model;
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "no holes: {:?} asked {:?}, revision {:?}",
            m.holes,
            m.holes_asked,
            m.parts.get("p").map(|p| &p.revision)
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // Looking into the bore from above and aside, framed on it.
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [0.012, 0.012, 0.003],
            [0.018, 0.018, 0.006],
            ryucad::view::StandardView::Iso,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    // The wall shows on the bore's far side: try round it, 0.4 mm down.
    let r = 0.00125;
    let mut found = None;
    for k in 0..16 {
        let a = std::f64::consts::TAU * f64::from(k) / 16.0;
        let (sin, cos) = ryu_math::sin_cos(a);
        let at = on_screen(&h, [0.015 + r * cos, 0.015 + r * sin, 0.0056]);
        h.event(egui::Event::PointerMoved(at));
        h.step();
        let o = h.state().opened();
        if let Some(hover) = o.view.hover.clone()
            && hover.kind.as_str() == "face"
            && ryucad_app::core::threads::hole(&o.ws.model, &hover.entity).is_some()
        {
            found = Some(hover);
            break;
        }
    }
    let hover = found.expect("the bore's wall under the pointer somewhere round it");
    let text = ryucad_app::ui::view::describe(&h.state().opened().ws, &hover);
    assert!(
        text.contains("M3x0.5-6H THRU") && text.contains("p/h/p1"),
        "{text}"
    );
}

#[test]
fn a_click_on_a_sketch_line_selects_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().with_top_sketch();
    let mut h = window(&p);
    frames(&mut h, sketched);
    h.step();
    // The middle of line l1, on the box's top.
    let at = on_screen(&h, [0.011, 0.002, 0.005]);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    let hover = h.state().opened().view.hover.clone().unwrap();
    assert_eq!(hover.entity, "p/top/l1");
    assert_eq!(hover.kind.as_str(), "line");
    click(&h, at);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == ["p/top/l1"])
            && a.opened().ws.idle()
    });
    assert_eq!(
        p.ok(&["selection"])["selection"],
        serde_json::json!(["p/top/l1"])
    );
}

#[test]
fn a_dimension_label_opens_its_value() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().with_top_sketch();
    let mut h = window(&p);
    frames(&mut h, sketched);
    h.step();
    h.get_by_label("1.5 mm").click();
    frames(&mut h, |a| a.opened().ws.forms.dimension.is_some());
    h.step();
    let field = h.get_all_by_value("1.5 mm").next().unwrap();
    field.set_text_value_accesskit("2 mm");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .dimension
            .as_ref()
            .is_some_and(|f| !f.saving && f.value.read == "2 mm")
    });
    let shown = p.ok(&["feature", "show", "p", "top"]);
    assert_eq!(shown["constraints"]["d1"]["value"]["value"], "2 mm");
    // The label follows.
    frames(&mut h, |a| {
        a.opened()
            .ws
            .model
            .sketches
            .values()
            .any(|d| d.labels[0].text == "2 mm")
    });
}

#[test]
fn the_tree_shows_sketches_and_what_features_read() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_sketch();
    let mut h = window(&p);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.model.meshes.len() == 1 && o.ws.model.sketches.len() == 1
    });
    h.step();
    h.get_by_label("s (sketch, well)");
    common::expand_all(&mut h);
    h.get_by_label("e (extrude)");
    h.get_by_label("uses s");
    // A sketch that can't hold fails what reads it.
    let ops = r#"[{"op": "remove", "id": "c1"}]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .part("p")
            .and_then(|p| p.feature("s"))
            .and_then(|f| f.sketch.as_ref())
            .is_some_and(|s| s.state == "under")
    });
    h.step();
    h.get_by_label("s (sketch, 1 free)");
    // Choosing the sketch frames it.
    let before = h.state().opened().view.nav.camera.clone();
    h.get_by_label("s (sketch, 1 free)").click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    assert_ne!(h.state().opened().view.nav.camera, before);
}

/// The band says what is open, at the window's right (ryucad 59.A).
#[test]
fn the_band_names_what_is_open() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["part", "create", "q"]);
    let project = p.root.file_name().unwrap().to_string_lossy().into_owned();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    h.step();
    h.get_by_label(&project);
    for part in ["p", "q"] {
        h.state_mut().opened_mut().ws.model.focus = Some(part.into());
        h.step();
        h.get_by_label(&format!("{part}, in {project}"));
    }
}

/// The colours `text` is painted in this frame, a piece at a time.
fn painted(h: &Harness<'static, App>, text: &str) -> Vec<egui::Color32> {
    let mut out = Vec::new();
    for s in &h.output().shapes {
        if let egui::Shape::Text(t) = &s.shape
            && t.galley.text() == text
        {
            out = t
                .galley
                .job
                .sections
                .iter()
                .map(|s| s.format.color)
                .collect();
        }
    }
    out
}

/// Weak text on the pointed row's fill is under 4.5:1, so the whole row
/// reads in the text colour there (ryucad 59.A).
#[test]
fn a_hovered_row_reads() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle() && !a.opened().ws.model.meshes.is_empty()
    });
    common::expand_all(&mut h);
    h.step();
    let row = "base (box)";
    let look = h
        .state()
        .opened()
        .view
        .palette(h.ctx.theme() == egui::Theme::Dark);
    let (text, weak) = (
        ryucad_app::ui::style::rgb(look.text),
        ryucad_app::ui::style::rgb(look.text_weak),
    );
    h.event(egui::Event::PointerGone);
    h.step();
    assert_eq!(painted(&h, row), [text, weak]);
    h.get_by_label(row).hover();
    h.step();
    h.step();
    // One piece now: what is drawn in one colour is laid out as one.
    assert_eq!(painted(&h, row), [text]);
}

#[test]
fn a_parameter_is_edited_in_its_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_sketch();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    show_tab(&mut h, "parameters");
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.parameters.params.is_some() && o.ws.model.sketches.len() == 1
    });
    h.step();
    h.get_by_label("Parameters, p");
    let field = h.get_all_by_value("20 mm").next().unwrap();
    field.set_text_value_accesskit("35 mm");
    h.step();
    h.get_by_label("Apply parameters").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .parameters
            .params
            .as_ref()
            .is_some_and(|p| !p.saving && !p.dirty() && p.params[0].field.read == "35 mm")
    });
    let list = p.ok(&["param", "list", "p"]);
    assert_eq!(list["parameters"][0]["value"], "35 mm");
    // The sketch's label follows.
    frames(&mut h, |a| {
        a.opened()
            .ws
            .model
            .sketches
            .values()
            .any(|d| d.labels[0].text == "width = 35 mm")
    });
}

#[test]
fn a_project_parameter_is_edited_in_the_equations_tile() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    p.ok(&["feature", "edit", "p", "base", "--param", "x=wall * 3"]);
    let mut h = window(&p);
    // The window has read the model, so the table is read after it.
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Equations");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .parameters
            .equations
            .as_ref()
            .is_some_and(|e| e.rows.len() == 2)
    });
    h.step();
    // The project's parameter, and the box's field that reads it.
    h.get_by_label("p/base, /params/x, wall * 3, 12 mm");
    let field = h.get_all_by_value("4 mm").next().unwrap();
    field.set_text_value_accesskit("6 mm");
    h.run_steps(2);
    h.get_by_label("Apply project wall").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .parameters
            .equations
            .as_ref()
            .is_some_and(|e| {
                e.saving.is_none() && e.rows[0].field.read == "6 mm" && e.rows[1].value == "18 mm"
            })
    });
    let list = p.ok(&["param", "list", "--project"]);
    assert_eq!(list["parameters"][0]["value"], "6 mm");
    // The box's field, written by its pointer.
    let field = h.get_all_by_value("wall * 3").next().unwrap();
    field.set_text_value_accesskit("wall * 2");
    h.run_steps(2);
    h.get_by_label("Apply p/base /params/x").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .parameters
            .equations
            .as_ref()
            .is_some_and(|e| e.saving.is_none() && e.rows[1].value == "12 mm")
    });
    let shown = p.ok(&["feature", "show", "p", "base"]);
    assert_eq!(shown["params"]["x"]["value"], "wall * 2");
}

/// Design 1835: Parameters' refusals in words under its table, gone with
/// Revert; nothing to type in View, what was typed there again after it;
/// and each Apply says how much it writes.
#[test]
fn the_parameter_panels_say_what_is_wrong_and_view_shows_no_fields() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::NodeT;
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_sketch();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    show_tab(&mut h, "parameters");
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.parameters.params.is_some()
    });
    h.run_steps(2);
    let typed = |h: &Harness<'static, App>, t: &str| {
        (h.query_all_by_role(Role::TextInput)).any(|n| n.value().as_deref() == Some(t))
    };
    let said = |h: &Harness<'static, App>, from: &str| {
        h.query_all_by(|n| {
            n.value().is_some_and(|v| v.starts_with(from))
                || n.label().is_some_and(|v| v.starts_with(from))
        })
        .count()
    };
    let field = |h: &Harness<'static, App>, from: &str, to: &str| {
        let f = (h.query_all_by_role(Role::TextInput)).find(|n| n.value().as_deref() == Some(from));
        f.unwrap().set_text_value_accesskit(to);
    };
    field(&h, "20 mm", "nope * 2");
    h.step();
    h.get_by_label("Apply parameters").click();
    frames(&mut h, |a| {
        let p = a.opened().ws.parameters.params.as_ref().unwrap();
        !p.saving && (p.error.is_some() || p.params.iter().any(|p| p.field.error.is_some()))
    });
    h.run_steps(2);
    let p1 = h.state().opened().ws.parameters.params.clone().unwrap();
    assert!(p1.error.is_some() || said(&h, "width: ") > 0, "{p1:?}");
    h.get_by_label("Revert parameters").click();
    h.run_steps(2);
    assert!(typed(&h, "20 mm") && said(&h, "width: ") == 0);
    // Its fault as it is typed is said the same way.
    field(&h, "20 mm", "2 * (3 mm");
    h.run_steps(2);
    assert!(said(&h, "width: ") > 0);
    h.get_by_label("Apply parameters").hover();
    h.run_steps(8);
    assert!(said(&h, "Writes every changed row") > 0);
    menu(&mut h, "Tools", "Equations");
    frames(&mut h, |a| a.opened().ws.parameters.equations.is_some());
    h.run_steps(2);
    field(&h, "20 mm", "21 mm");
    h.run_steps(2);
    h.get_by_label("Apply p width").hover();
    h.run_steps(8);
    assert!(said(&h, "Apply p width\nWrites only this row") > 0);
    // View: text only, in both; then what was typed again.
    let fields = |h: &Harness<'static, App>| {
        let inputs = h.query_all_by_role(Role::TextInput);
        let of = [
            "width",
            "p width",
            "new parameter's name",
            "new equation's name",
        ];
        inputs
            .filter(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| of.contains(&l.as_str()))
            })
            .count()
    };
    assert_eq!(fields(&h), 4);
    h.state_mut().opened_mut().ws.set_mode(Mode::View);
    frames(&mut h, |a| a.opened().ws.idle());
    h.run_steps(2);
    assert_eq!(fields(&h), 0);
    for gone in [
        "Apply parameters",
        "Apply p width",
        "Add a parameter",
        "Add parameter",
    ] {
        assert!(h.query_by_label(gone).is_none(), "{gone}");
    }
    assert_eq!(said(&h, "width: "), 0, "it is of what was typed");
    h.state_mut().opened_mut().ws.set_mode(Mode::Edit);
    frames(&mut h, |a| a.opened().ws.idle());
    h.run_steps(2);
    assert!(typed(&h, "2 * (3 mm") && typed(&h, "21 mm"));
}

/// 35.F: a parameter with an open mark reads "unconfirmed" in the
/// Parameters tile (the tree has no parameter rows), and a project
/// parameter's mark, a pin with no part, reads so in the Equations tile.
#[test]
fn a_parameter_with_an_open_mark_reads_unconfirmed() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_sketch();
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    let part = p.ok(&[
        "assume",
        "param:p/width",
        "--comment",
        "a 20 mm width",
        "--confirm",
        "the drawing",
    ]);
    let project = p.ok(&[
        "assume",
        "param:wall",
        "--comment",
        "4 mm walls",
        "--confirm",
        "the molder",
    ]);
    let ids = [&part, &project].map(|m| m["annotation"]["id"].as_str().unwrap().to_owned());
    let mut h = window(&p);
    frames(&mut h, |a| {
        // A sketch only: no solid to mesh.
        a.opened().ws.idle()
            && ids
                .iter()
                .all(|id| a.opened().ws.annotations.all.contains_key(id))
    });
    show_tab(&mut h, "parameters");
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.parameters.params.is_some()
    });
    h.step();
    h.get_by_label("Parameters, p");
    h.get_by_label("width: unconfirmed, a 20 mm width");
    menu(&mut h, "Tools", "Equations");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .parameters
            .equations
            .as_ref()
            .is_some_and(|e| e.rows.len() >= 2)
    });
    h.step();
    // Each row's sign says it on hover.
    for (row, why) in [
        ("project, wall, 4 mm, 4 mm", "unconfirmed, 4 mm walls"),
        ("p, width, 20 mm, 20 mm", "unconfirmed, a 20 mm width"),
    ] {
        h.get_by_label(row).hover();
        h.run_steps(8);
        h.get_by(|n| n.value().is_some_and(|v| v == why) || n.label().is_some_and(|l| l == why));
    }
}

/// The compare has its diff and every ghost it wants.
fn compared(app: &App) -> bool {
    let o = app.opened();
    o.ws.idle()
        && o.ws
            .comparing
            .compare
            .as_ref()
            .is_some_and(|c| c.loaded && c.ghosts.len() == c.wanted.len())
}

#[test]
fn a_compare_marks_the_tree_and_shows_what_changed() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    p.ok(&["feature", "edit", "p", "base", "--param", "x=30"]);
    p.ok(&["feature", "delete", "p", "boss"]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.meshes.len() == 1
    });
    menu(&mut h, "View", "Compare with HEAD");
    frames(&mut h, compared);
    h.step();
    common::expand_all(&mut h);
    h.get_by_label("base (box) [changed]");
    h.get_by_label("1 removed");
    // A removed feature is chosen for its changes.
    h.get_by_label("boss [removed]").click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    h.step();
    show_tab(&mut h, "changes");
    h.get_by_label("boss, removed");
    h.get_by_label("result, built, absent");
    let heads = |h: &Harness<'static, App>| {
        let at = |text: &str| {
            (h.output().shapes.iter().rev())
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos.x),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {text} is drawn"))
        };
        at("HEAD") < at("Now")
    };
    assert!(heads(&h));
    // With the revision drawn, the sides swap, and so do their headings.
    // B is the viewport's: the pointer is over it.
    let rect = h.state().opened().view.rect;
    h.event(egui::Event::PointerMoved(rect.center()));
    h.step();
    hooked(&mut h, egui::Key::B, egui::Modifiers::NONE);
    frames(&mut h, |a| {
        let c = a.opened().ws.comparing.compare.as_ref();
        compared(a) && c.is_some_and(|c| c.swapped.is_some())
    });
    h.step();
    h.get_by_label("result, absent, built");
    assert!(!heads(&h));
    hooked(&mut h, egui::Key::B, egui::Modifiers::NONE);
    frames(&mut h, |a| {
        let c = a.opened().ws.comparing.compare.as_ref();
        compared(a) && c.is_some_and(|c| c.swapped.is_none())
    });
    h.step();
    h.get_by_label("Stop comparing").click();
    frames(&mut h, |a| a.opened().ws.comparing.compare.is_none());
    h.step();
    assert!(h.query_by_label("base (box) [changed]").is_none());
    h.get_by_label("base (box)");
    // A commit in the history is compared with by its button.
    h.get_by_label("History").click();
    frames(&mut h, |a| a.opened().ws.activity.history.is_some());
    h.step();
    let commit = {
        let log = h.state().opened().ws.activity.history.as_ref().unwrap();
        log["commits"][0]["id"].as_str().unwrap()[..10].to_owned()
    };
    h.get_by_label(&format!("Compare with {commit}")).click();
    frames(&mut h, compared);
    h.step();
    h.get_by_label(&format!("Stop comparing with {commit}"));
    let head = p.ok(&["compare"])["compare"]["commit"].clone();
    assert_eq!(
        Some(
            h.state()
                .opened()
                .ws
                .comparing
                .compare
                .as_ref()
                .unwrap()
                .rev
                .as_str()
        ),
        head.as_str()
    );
    // A revision typed in.
    menu(&mut h, "View", "Compare with…");
    h.step();
    h.get_by_label("revision to compare with")
        .set_text_value_accesskit("main");
    h.step();
    h.get_by_label("Start comparing").click();
    frames(&mut h, |a| {
        compared(a) && a.opened().ws.comparing.compare.as_ref().unwrap().rev == "main"
    });
}

#[test]
fn b_swaps_a_compare_and_writes_wait_for_the_working_files() {
    use ryucad_app::core::command;
    use ryucad_app::core::compare::{Blink, SWAPPED};
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    p.ok(&["feature", "edit", "p", "base", "--param", "x=30"]);
    p.ok(&["feature", "delete", "p", "boss"]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.meshes.len() == 1
    });
    menu(&mut h, "View", "Compare with HEAD");
    frames(&mut h, compared);
    // B over the viewport: HEAD's box and cylinder, the working box
    // ghosted.
    let rect = h.state().opened().view.rect;
    h.event(egui::Event::PointerMoved(rect.center()));
    h.step();
    hooked(&mut h, egui::Key::B, egui::Modifiers::NONE);
    frames(&mut h, |a| {
        compared(a)
            && a.opened().ws.model.meshes.len() == 2
            && a.opened()
                .ws
                .comparing
                .compare
                .as_ref()
                .is_some_and(|c| c.swapped.as_deref() == Some("HEAD"))
    });
    h.step();
    h.get_by_label("Showing HEAD · working ghosted");
    // Undo waits for the working files, and says why.
    let state = ryucad_app::ui::commands::state(h.state_mut().opened_mut());
    assert_eq!(command::enabled("edit.undo", &state), Err(SWAPPED));
    // An agent's write lands; the ghost follows it.
    let key = ("p".to_owned(), "base".to_owned());
    let before = h
        .state()
        .opened()
        .ws
        .comparing
        .compare
        .as_ref()
        .unwrap()
        .wanted[&key]
        .clone();
    p.ok(&["feature", "edit", "p", "base", "--param", "x=25"]);
    frames(&mut h, |a| {
        compared(a)
            && a.opened()
                .ws
                .comparing
                .compare
                .as_ref()
                .is_some_and(|c| c.wanted.get(&key).is_some_and(|h| *h != before))
    });
    // HEAD alone; B blinks to the working files alone.
    h.get_by_label("Only HEAD").click();
    frames(&mut h, |a| a.opened().ws.painted().is_none());
    h.event(egui::Event::PointerMoved(rect.center()));
    h.step();
    hooked(&mut h, egui::Key::B, egui::Modifiers::NONE);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.model_rev().is_none() && ws.model.meshes.len() == 1
    });
    shown(&mut h, "Showing only the working files");
    h.get_by_label("Both").click();
    frames(&mut h, |a| a.opened().ws.painted().is_some());
    // Stop comparing ends the blink.
    h.get_by_label("Stop comparing").click();
    frames(&mut h, |a| {
        a.opened().ws.comparing.compare.is_none()
            && a.opened().ws.comparing.blink == Blink::default()
    });
}

/// #670 (ryucad 38): the blink is in the View menu beside the compares,
/// greyed outside a compare, and runs as `B` and the compare bar do.
#[test]
fn the_view_menu_swaps_and_blinks_a_compare() {
    use egui_kittest::kittest::NodeT;
    use ryucad_app::core::compare::{Blink, Front};
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    const BLINK: [&str; 3] = [
        "Swap compared sides",
        "Show only the compared revision",
        "Show only the working files",
    ];
    let p = Project::new().with_part().committed();
    p.ok(&["feature", "edit", "p", "base", "--param", "x=30"]);
    p.ok(&["feature", "delete", "p", "boss"]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.meshes.len() == 1
    });
    // Outside a compare the three are listed, greyed. A toggle with keys
    // is labelled with them after its title ("Swap compared sides B").
    h.get_by_label("View").click();
    h.run_steps(3);
    for title in BLINK {
        let greyed = h
            .get_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .unwrap()
            .get_by(|n| n.label().is_some_and(|l| l.starts_with(title)))
            .accesskit_node()
            .is_disabled();
        assert!(greyed, "{title} is enabled outside a compare");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    menu(&mut h, "View", "Compare with HEAD");
    frames(&mut h, compared);
    // Swapped: HEAD drawn, the working files ghosted.
    menu(&mut h, "View", "Swap compared sides");
    frames(&mut h, |a| {
        compared(a)
            && a.opened().ws.comparing.blink.front == Front::Rev
            && a.opened()
                .ws
                .comparing
                .compare
                .as_ref()
                .is_some_and(|c| c.swapped.as_deref() == Some("HEAD"))
    });
    h.step();
    h.get_by_label("Showing HEAD · working ghosted");
    // The working files alone: no ghost and no paint.
    menu(&mut h, "View", "Show only the working files");
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle()
            && o.ws.comparing.blink.alone
            && o.ws.comparing.blink.front == Front::Working
            && o.ws.painted().is_none()
    });
    // The compared revision alone.
    menu(&mut h, "View", "Show only the compared revision");
    frames(&mut h, |a| {
        let b = &a.opened().ws.comparing.blink;
        a.opened().ws.idle() && b.alone && b.front == Front::Rev
    });
    // Stop comparing ends the blink.
    menu(&mut h, "View", "Stop comparing");
    frames(&mut h, |a| {
        a.opened().ws.comparing.compare.is_none()
            && a.opened().ws.comparing.blink == Blink::default()
    });
}

#[test]
fn a_merge_conflict_is_settled_from_its_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed().diverged();
    assert!(!p.try_git(&["merge", "--no-edit", "theirs"]));
    let mut h = window(&p);
    frames(&mut h, |a| {
        let o = a.opened();
        // The conflicted box fails in its place; the cylinder builds.
        o.ws.idle() && o.ws.branches.merge.is_some() && o.ws.model.meshes.len() == 1
    });
    h.step();
    assert!(h.state().title().contains("(merge in progress)"));
    h.get_by_label_contains(" (merge in progress)");
    // The Conflicts tile opened, the first of the right tabs, showing.
    assert!(ryucad_app::ui::shell::is_open(
        &h.state().opened().tiles,
        "conflicts"
    ));
    h.get_by_label("Merge in progress, 1 left");
    // Open, with nothing pressed.
    h.get_by_label("p/base, value");
    for (label, value) in [
        ("Where", "/params/x"),
        ("Ours", "12 mm"),
        ("Theirs", "15 mm"),
    ] {
        h.get_by_label(label);
        h.get_by_label(value);
    }
    // View has Show, and nothing that writes.
    let mode = h.state().opened().ws.session.mode;
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::View);
    h.run_steps(3);
    assert!(h.query_by_label("Take ours").is_none());
    h.get_by_label("Show").click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    h.state_mut().opened_mut().ws.set_mode(mode);
    h.run_steps(3);
    h.get_by_label("Take theirs").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .branches
            .merge
            .as_ref()
            .is_some_and(|m| m.clean() && !m.resolving)
    });
    h.step();
    // Said in the panel and the status line.
    assert_eq!(
        h.get_all_by_label("merge: settled, ready to git add and commit")
            .count(),
        2
    );
    h.get_by_label("Settled, 1");
    h.get_by_label("parts/p/features/base.json");
    // Once committed, the panel goes.
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "--no-edit"]);
    frames(&mut h, |a| a.opened().ws.branches.merge.is_none());
    h.step();
    // The tile closed itself with the merge.
    assert!(!ryucad_app::ui::shell::is_open(
        &h.state().opened().tiles,
        "conflicts"
    ));
    assert!(h.query_by_label_contains("in progress").is_none());
    assert!(!h.state().title().contains("in progress"));
}

#[test]
fn parts_show_their_release_state_and_a_compare_marks_proposals() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["pdm", "init"]);
    p.ok(&["props", "set", "p", "number=100"]);
    let p = p.committed();
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.pdm.states.get("p").is_some()
    });
    h.step();
    h.get_by_label("p (in work)");
    p.ok(&["release", "propose", "p"]);
    frames(&mut h, |a| {
        a.opened().ws.pdm.states.badge("p").as_deref() == Some("in work, A proposed")
    });
    h.step();
    h.get_by_label("p (in work, A proposed)");
    // Compared with HEAD, the part is marked with what it proposes, and
    // its changes listed with a feature's.
    menu(&mut h, "View", "Compare with HEAD");
    frames(&mut h, |a| {
        compared(a)
            && a.opened()
                .ws
                .comparing
                .compare
                .as_ref()
                .is_some_and(|c| c.pdm.contains_key("p"))
    });
    h.step();
    h.get_by_label("p (in work, A proposed) [proposes A]");
    common::expand_all(&mut h);
    h.get_by_label("base (box)").click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    h.step();
    show_tab(&mut h, "changes");
    h.get_by_label("Part p, proposes A");
    h.get_by_label("state, in work, in work, A proposed");
}

#[test]
fn a_property_is_edited_in_the_part_section_and_pdm_set_up() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = sized(&p, 1200.0);
    frames(&mut h, loaded);
    show_tab(&mut h, "part");
    frames(&mut h, |a| {
        let o = a.opened();
        loaded(a) && o.ws.pdm.props.is_some() && o.ws.pdm.pdm_config.is_some()
    });
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::Heading, "p, in work");
    // No ID yet: PDM is set up from the window, but not in View.
    let mode = h.state().opened().ws.session.mode;
    let set = |h: &mut Harness<'static, App>, mode| {
        h.state_mut().opened_mut().ws.set_mode(mode);
        h.run_steps(3);
    };
    set(&mut h, ryucad_app::core::modes::Mode::View);
    h.get_by_label_contains("PDM isn't set up");
    assert!(h.query_by_label("Set up PDM").is_none());
    set(&mut h, mode);
    h.get_by_label("Set up PDM").click();
    // Set up, the window reads the part's properties again; typing before
    // that answer lands would be lost under it (seen on Windows CI, where
    // the round trip is slow). Wait for it: nothing pending.
    frames(&mut h, |a| {
        a.opened().ws.pdm_ready() && a.opened().ws.idle()
    });
    h.step();
    assert!(h.query_by_label("Set up PDM").is_none());
    h.get_by_label("number *").click();
    let field = h.get_by_label("number *");
    field.set_text_value_accesskit("100-0042");
    h.step();
    h.get_by_label("Apply properties").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .pdm
            .props
            .as_ref()
            .is_some_and(|p| !p.saving && !p.dirty() && p.props[0].field.read == "100-0042")
    });
    let got = p.ok(&["props", "show", "p"]);
    assert_eq!(got["properties"][0]["value"], "100-0042");
    // In View the same is read, and nothing is there to press.
    set(&mut h, ryucad_app::core::modes::Mode::View);
    h.get_by_label("100-0042");
    assert!(h.query_by_label("Apply properties").is_none());
}

#[test]
fn a_release_is_proposed_synced_and_made_obsolete_from_the_releases_tab() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["pdm", "init"]);
    p.ok(&["props", "set", "p", "number=100"]);
    let p = p.committed();
    // Taller: the tab's buttons sit under the status line at 1000 under
    // the mode bar.
    let mut h = sized(&p, 1500.0);
    frames(&mut h, loaded);
    h.get_by_label("Releases").click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.pdm.releases.list.is_some()
    });
    h.step();
    let heading = egui::accesskit::Role::Heading;
    h.get_by(|n| n.role() == heading && n.label().is_some_and(|l| l.starts_with("p,")));
    h.get_by_label("No release records yet");
    // Propose: the dialog says the label, then the record is written.
    h.get_by_label("Propose…").click();
    frames(&mut h, |a| a.opened().ws.pdm.releases.proposal.is_some());
    shown(&mut h, "It will be revision A.");
    h.get_by_label("Note").click();
    h.get_by_label("Note").set_text_value_accesskit("first");
    h.step();
    h.get_by_label("Propose").click();
    frames(&mut h, |a| {
        a.opened().ws.pdm.releases.records("p").len() == 1
    });
    shown(&mut h, "wrote releases/p/A.json");
    assert!(h.query_by_label("It will be revision A.").is_none());
    // Official once main holds it; its tag is synced after confirming.
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "release p A"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && !a.opened().ws.pdm.releases.to_sync().is_empty()
    });
    h.step();
    h.get_by_label("Sync tags…").click();
    shown(&mut h, "create ryupdm/p/A");
    h.get_by_label("Sync").click();
    frames(&mut h, |a| {
        let t = &a.opened().ws.pdm.releases;
        a.opened().ws.idle() && !t.busy && t.done.is_some() && t.to_sync().is_empty()
    });
    shown(&mut h, "tags: 1 created, 0 moved");
    // Obsolete, confirmed.
    h.get_by_label("Obsolete…").click();
    shown(&mut h, "Make obsolete");
    h.get_by_label("Make obsolete").click();
    frames(&mut h, |a| {
        a.opened().ws.pdm.releases.records("p").len() == 2
    });
    let list = p.ok(&["release", "list", "p"]);
    assert_eq!(list["records"][1]["kind"], "obsolete");
}

#[test]
fn a_release_approved_by_the_services_tag_says_who_approved_it() {
    use ryupdm::attest::*;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["pdm", "init"]);
    p.ok(&["props", "set", "p", "number=100"]);
    let approvals = serde_json::json!({"keys": {test_key_id(): hex(&public_key(&TEST_SEED))},
        "rules": [{"count": 1, "from": ["alice"], "parts": ["*"]}]});
    p.ok(&["pdm", "configure", "--approvals", &approvals.to_string()]);
    let p = p.committed();
    p.ok(&["release", "propose", "p"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "release p A"]);
    let list = p.ok(&["release", "list", "p"]);
    let r = &list["records"][0];
    let commit = r["commit"].as_str().unwrap().to_owned();
    let bytes = std::fs::read(p.root.join("releases/p/A.json")).unwrap();
    let record: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    let a = Attestation {
        approvals: vec![Approval {
            at: "2026-11-02T09:14:03Z".into(),
            commit: commit.clone(),
            github: User {
                id: 1,
                login: "alice".into(),
            },
            review: 1,
            via: vec![],
            by_self: false,
        }],
        commit: commit.clone(),
        label: "A".into(),
        missing: vec![],
        outcome: Outcome::Approved,
        part: ryucad::doc::id::Id::parse("p", "part").unwrap(),
        project: ryucad::doc::id::ProjectId::parse(record["project"].as_str().unwrap()).unwrap(),
        proposed_by: User {
            id: 2,
            login: "dana".into(),
        },
        pull: Some(Pull {
            number: 1,
            repo: "acme/widgets".into(),
        }),
        record: blake3::hash(&bytes).to_hex().to_string(),
        record_kind: ryupdm::attest::RecordKind::Release,
        rules: vec![ryupdm::approvals::Rule {
            priority: vec![],
            parts: vec!["*".into()],
            count: 1,
            from: vec!["alice".into()],
        }],
        rules_at: r["approval"]["rules_at"].as_str().unwrap().to_owned(),
        signed_at: "2026-11-02T09:20:11Z".into(),
    };
    std::fs::write(p.root.join(".git/ATTEST_MSG"), sign(&a, &TEST_SEED)).unwrap();
    p.git(&[
        "tag",
        "-a",
        "--cleanup=verbatim",
        "-F",
        ".git/ATTEST_MSG",
        "ryupdm/p/A",
        &commit,
    ]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.get_by_label("Releases").click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.pdm.releases.list.is_some()
    });
    h.step();
    let record = format!("A release, official at {}, tag ok", &commit[..10]);
    h.get_by_label_contains(&record);
    h.get_by_label_contains(", Approved by alice");
    // Nothing for Sync tags to do: the tag is the service's.
    frames(&mut h, |a| a.opened().ws.pdm.releases.to_sync().is_empty());
}

#[test]
fn an_assembly_lists_its_instances_and_offers_what_to_show() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "pair", "--assembly"]);
    p.ok(&[
        "feature", "add", "pair", "instance", "--id", "left", "--of", "bolt",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "p1", "--of", "pair", "--fixed",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.idle()
                && o.ws
                    .model
                    .meshes
                    .contains_key(&("frame".into(), "p1/left/shank".into()))
        }
        _ => false,
    });
    h.step();
    h.get_by(|n| {
        n.label()
            .is_some_and(|l| l.starts_with("frame") && l.ends_with("(assembly)"))
    });
    h.get_by_label("p1 (pair @ working, fixed)");
    // The pair's own instance, under the one that places it.
    common::expand_all(&mut h);
    let under = h.get_all_by_label("left (bolt @ working)").count();
    assert_eq!(under, 2, "in the frame, and in the pair itself");
    // View > Open offers the whole project and each part.
    h.get_by_label("View").click();
    shown(&mut h, "Open");
    // View flows into columns from its second frame (#728).
    h.run_steps(3);
    // The strip's button and View's own command have the same name.
    let whole = h.get_all_by_label("Whole project").count();
    h.get_by_label("Open").click();
    shown(&mut h, "frame (assembly)");
    assert_eq!(h.get_all_by_label("Whole project").count(), whole + 1);
}

#[test]
fn the_measure_tool_measures_two_faces_and_esc_leaves_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // The base's top at 5 mm, the boss's top 8 mm above it.
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [-0.004, -0.004, 0.0],
            [0.021, 0.011, 0.013],
            ryucad::view::StandardView::Top,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    menu(&mut h, "Tools", "Measure");
    frames(&mut h, |a| a.opened().ws.view.measure.on);
    let pick = |h: &mut Harness<'static, App>, p: [f64; 3]| {
        let at = on_screen(h, p);
        h.event(egui::Event::PointerMoved(at));
        h.step();
        click(h, at);
        h.step();
    };
    pick(&mut h, [0.015, 0.005, 0.005]);
    pick(&mut h, [0.0, 0.0, 0.013]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .view
            .measure
            .reading
            .as_ref()
            .is_some_and(|r| r.line.is_some())
    });
    // Picks measure; they don't select.
    assert!(
        h.state()
            .opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.is_empty())
    );
    let r = h.state().opened().ws.view.measure.reading.clone().unwrap();
    assert_eq!(r.label.as_deref(), Some("8 mm"), "{r:?}");
    // Two parallel planar faces: auto's rule says so (35.D).
    assert_eq!(
        h.state().opened().ws.view.measure.answer.as_ref().unwrap()["rule"],
        "parallel_planes"
    );
    // The normal distance, the minimum and the nearest points' ΔZ: all
    // 8 mm.
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("8 mm (exact)").count(), 3);
    h.get_by_label("Copy");
    // Esc clears the picks first, then leaves the tool, and its panel
    // goes.
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| {
        let m = &a.opened().ws.view.measure;
        m.picks.is_empty() && m.on
    });
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| !a.opened().ws.view.measure.on);
    h.run_steps(2);
    assert!(h.query_by_label("8 mm (exact)").is_none());
}

/// A part with two ⌀2 mm bores 12 mm apart in line along x, measured
/// bore to bore: the window, with the reading's centre line come.
fn two_bores_measured() -> (Project, Harness<'static, App>) {
    let p = Project::new().with_part();
    for (id, at) in [("h1", "4,5,0"), ("h2", "16,5,0")] {
        p.ok(&[
            "feature",
            "add",
            "p",
            "cylinder",
            "--id",
            id,
            "--param",
            "radius=1",
            "--param",
            "height=5",
            "--origin",
            at,
            "--operation",
            "cut",
            "--target",
            "base",
        ]);
    }
    let body = p.ok(&["inspect", "p"])["bodies"][0].clone();
    let bore = |feature: &str| {
        body["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["origin"]["feature"] == feature && f["surface"]["type"] == "cylinder")
            .map(|f| format!("p/base/{}", f["name"].as_str().unwrap()))
            .unwrap_or_else(|| panic!("no bore of {feature}: {body}"))
    };
    let (b1, b2) = (bore("h1"), bore("h2"));
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Measure");
    frames(&mut h, |a| a.opened().ws.view.measure.on);
    // Picked as a click picks them (`ui::view`): the tool takes each.
    h.state_mut()
        .opened_mut()
        .ws
        .measure_pick(serde_json::json!(b1));
    h.state_mut()
        .opened_mut()
        .ws
        .measure_pick(serde_json::json!(b2));
    frames(&mut h, |a| {
        a.opened()
            .ws
            .view
            .measure
            .reading
            .as_ref()
            .is_some_and(|r| r.centre_line.is_some())
    });
    (p, h)
}

/// #1053: Measure on two holes' bores reads the distance between their
/// centres and draws it as a second dimension line.
#[test]
fn the_measure_tool_reads_two_holes_centres() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (_p, mut h) = two_bores_measured();
    let r = h.state().opened().ws.view.measure.reading.clone().unwrap();
    assert_eq!(r.centre_label.as_deref(), Some("12 mm"), "{r:?}");
    shown(&mut h, "Centres");
    shown(&mut h, "12 mm (exact)");
}

/// #1252: two bores in line give two colinear dimension lines sharing a
/// midpoint; their labels (nearest and centres) are drawn apart.
#[test]
fn two_in_line_bores_labels_do_not_overlap() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (_p, mut h) = two_bores_measured();
    // Seen from the top, the lines lie along the screen's x.
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [0.0, 0.0, 0.0],
            [0.02, 0.01, 0.005],
            ryucad::view::StandardView::Top,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(3);
    let r = h.state().opened().ws.view.measure.reading.clone().unwrap();
    let ((a, b), (c, d)) = (r.line.unwrap(), r.centre_line.unwrap());
    // The overprinting case: the two lines' midpoints a few points apart
    // on screen, where the same offset put both labels.
    let mid = |p: [f64; 3], q: [f64; 3]| on_screen(&h, p).lerp(on_screen(&h, q), 0.5);
    let (m1, m2) = (mid(a, b), mid(c, d));
    assert!((m1 - m2).length() < 4.0, "{m1:?} {m2:?}");
    let labels = h.state().opened().view.dimension_labels.clone();
    assert_eq!(labels.len(), 2, "{labels:?}");
    let texts: Vec<&str> = labels.iter().map(|(t, _)| t.as_str()).collect();
    assert_eq!(texts, [r.label.as_deref().unwrap(), "12 mm"], "{labels:?}");
    let (one, two) = (labels[0].1, labels[1].1);
    assert!(!one.intersects(two), "{labels:?}");
}

#[test]
fn tools_appearance_colours_a_face_and_ctrl_z_undoes_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [-0.004, -0.004, 0.0],
            [0.021, 0.011, 0.013],
            ryucad::view::StandardView::Top,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    // The base's top, selected by a click.
    let at = on_screen(&h, [0.015, 0.005, 0.005]);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    click(&h, at);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.len() == 1)
    });
    let face = h.state().opened().ws.myself().unwrap().selection[0].clone();
    assert!(face.starts_with("p/base/"), "{face}");
    menu(&mut h, "Tools", "Appearance");
    shown(&mut h, "Colour what");
    assert_eq!(
        h.state().opened().ws.view.appearance.target(),
        Some(face.as_str())
    );
    let before = h.state().opened().ws.view.appearance.typed.clone();
    // Typed, and written once Enter is pressed.
    h.get_by_label("Hex").click();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_label("Hex").type_text("#ff0000");
    h.key_press(egui::Key::Enter);
    let file = p.root.join("parts/p/appearance.json");
    let name = face.rsplit('/').next().unwrap().to_owned();
    frames(&mut h, |a| {
        file.is_file()
            && a.opened()
                .ws
                .model
                .looks
                .get(&("p".to_owned(), "base".to_owned()))
                .is_some_and(|l| l.face(&name).colour == Some([1.0, 0.0, 0.0]))
    });
    assert_eq!(
        p.ok(&["appearance", "p"])["solids"][0]["faces"][&name]["colour"],
        "#ff0000"
    );
    // One undoable change: Ctrl+Z takes it back, and the face is plain.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    frames(&mut h, |a| {
        !file.exists() && a.opened().ws.model.looks.is_empty()
    });
    // The open window reads its target again: the old colour (#577).
    frames(&mut h, |a| a.opened().ws.view.appearance.typed == before);
    h.step();
    assert_eq!(
        h.get_by_label("Hex").value().as_deref(),
        Some(before.as_str())
    );
    // An opacity dragged previews on the model, written when let go.
    h.state_mut().opened_mut().ws.view.appearance.chosen = 1;
    h.state_mut()
        .opened_mut()
        .ws
        .preview_appearance(ryucad_app::core::appearance::Preview {
            colour: None,
            opacity: Some(0.4),
        });
    assert!(
        h.state()
            .opened()
            .ws
            .model
            .looks
            .values()
            .any(|l| l.translucent())
    );
    assert!(!file.exists(), "a preview writes nothing");
    h.state_mut().opened_mut().ws.view.appearance.opacity = 0.4;
    h.state_mut().opened_mut().ws.write_appearance("opacity");
    frames(&mut h, |a| {
        file.is_file()
            && a.opened().ws.view.appearance.dragging.is_none()
            && a.opened().ws.model.looks.values().any(|l| l.translucent())
    });
    assert_eq!(p.ok(&["appearance", "p"])["solids"][0]["opacity"], 0.4);
    h.state_mut().opened_mut().ws.close_appearance();
    h.step();
}

#[test]
fn tools_mass_properties_and_clearance_list_their_values() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // Blocks, not cylinders: a curved body's certified mass and clearance
    // take tens of seconds in a debug build (#195), and this test is about
    // the window, not the kernel's bounds.
    let p = two_bolts_as("box", &["x=6", "y=6", "z=20"]);
    // A third bolt 0.2 mm clear of the first.
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b3", "--of", "bolt", "--origin", "6.2,0,0",
    ]);
    p.ok(&[
        "materials",
        "set",
        "steel",
        "--density",
        "7850 kg/m^3",
        "--default",
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    menu(&mut h, "Tools", "Mass properties");
    frames(&mut h, |a| {
        a.opened().ws.view.mass.as_ref().is_some_and(|m| m.loaded)
    });
    let m = h.state().opened().ws.view.mass.clone().unwrap();
    assert!(m.error.is_none() && m.centre.is_some(), "{m:?}");
    assert_eq!(m.lines[0].0, "Mass", "{m:?}");
    shown(&mut h, "Centre of mass");
    menu(&mut h, "Tools", "Clearance");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .assembly
            .clearance
            .as_ref()
            .is_some_and(|c| c.loaded)
    });
    let c = h.state().opened().ws.assembly.clearance.clone().unwrap();
    assert!(c.error.is_none(), "{c:?}");
    assert_eq!(c.gaps.len(), 1, "{c:?}");
    assert_eq!(
        (c.gaps[0].a.as_str(), c.gaps[0].b.as_str()),
        ("frame/b1/shank", "frame/b3/shank")
    );
    shown(&mut h, "Show");
    let before = h.state().opened().view.nav.camera.clone();
    h.get_by_label("Show").click();
    h.run_steps(4);
    assert_ne!(h.state().opened().view.nav.camera, before);
    assert_eq!(
        h.state()
            .opened()
            .ws
            .assembly
            .clearance
            .as_ref()
            .unwrap()
            .shown,
        Some(0)
    );
    h.state_mut().opened_mut().dialogs.clearance = false;
    h.state_mut().opened_mut().dialogs.mass = false;
    h.step();
    assert!(
        h.state().opened().ws.assembly.clearance.is_none()
            && h.state().opened().ws.view.mass.is_none()
    );
}

#[test]
fn tools_check_interference_lists_and_paints_the_pairs() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    // A third bolt into the first.
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b3", "--of", "bolt", "--origin", "4,0,0",
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    menu(&mut h, "Tools", "Check interference");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .assembly
            .interference
            .as_ref()
            .is_some_and(|i| i.loaded)
    });
    // A new window is laid out a frame or two after it opens.
    let row = |h: &Harness<'static, App>| {
        // A label's text is its value, on the label and its text run.
        h.query_all_by(|n| {
            [n.label(), n.value()]
                .into_iter()
                .flatten()
                .any(|l| l.starts_with("b1/shank and b3/shank: "))
        })
        .next()
        .is_some()
    };
    for _ in 0..20 {
        if row(&h) {
            break;
        }
        h.step();
    }
    assert!(
        row(&h),
        "no row for the pair (dialog open: {}): {:?}",
        h.state().opened().dialogs.interference,
        h.state().opened().ws.assembly.interference
    );
    // Its faces are painted, and Show frames them.
    let before = h.state().opened().view.nav.camera.clone();
    h.get_by_label("Show").click();
    for _ in 0..4 {
        h.step();
    }
    assert_ne!(h.state().opened().view.nav.camera, before);
    let i = h.state().opened().ws.assembly.interference.clone().unwrap();
    assert!(i.faces().count() >= 2, "{i:?}");
    // Closing the dialog ends the paint (#138).
    h.state_mut().opened_mut().dialogs.interference = false;
    h.step();
    assert!(h.state().opened().ws.assembly.interference.is_none());
}

#[test]
fn choosing_a_subassembly_frames_everything_it_places() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    // A pair of bolts 80 mm apart, and a frame placing the pair, with a
    // third bolt well away so the pair alone isn't the whole view.
    p.ok(&["part", "create", "pair", "--assembly"]);
    p.ok(&[
        "feature", "add", "pair", "instance", "--id", "l", "--of", "bolt",
    ]);
    p.ok(&[
        "feature", "add", "pair", "instance", "--id", "r", "--of", "bolt", "--origin", "80,0,0",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "s1", "--of", "pair", "--fixed",
    ]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "far", "--of", "bolt", "--origin", "0,500,0",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.idle()
                && ["s1/l/shank", "s1/r/shank", "far/shank"].iter().all(|k| {
                    o.ws.model
                        .meshes
                        .contains_key(&("frame".into(), (*k).into()))
                })
        }
        _ => false,
    });
    h.step();
    h.get_by_label("s1 (pair @ working, fixed)").click();
    for _ in 0..4 {
        h.step();
    }
    // Both bolts framed (issue #107): the view's target between them,
    // not on the first.
    let t = h.state().opened().view.nav.camera.target;
    assert!((0.03..0.05).contains(&t[0]), "{t:?}");
    assert!(t[1].abs() < 0.01, "{t:?}");
}

/// The open part or assembly is named on the viewport's tab and in the
/// window's title, whoever opened it (#2403).
#[test]
fn the_viewports_tab_and_the_title_name_what_is_open() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let project = p.root.file_name().unwrap().to_str().unwrap().to_owned();
    // `name` is the tab's text and in its spoken name; the title has both.
    let named = |h: &Harness<'static, App>, name: &str| {
        h.get_by_role_and_label(egui::accesskit::Role::Button, &format!("Viewport: {name}"));
        assert_eq!(h.state().title(), format!("{name}, in {project} — ryucad"));
    };
    // The project's root assembly, with nothing opened by hand.
    named(&h, "frame");
    // An agent opens a part in this window, then the project again.
    p.ok(&["focus", "bolt"]);
    frames(&mut h, |a| a.opened().ws.model.shown() == ["bolt"]);
    h.step();
    named(&h, "bolt");
    p.ok(&["focus", "--project"]);
    frames(&mut h, |a| a.opened().ws.model.shown() == ["frame"]);
    h.step();
    named(&h, "frame");
    // Another tab in front of it hides neither.
    menu(&mut h, "Help", "Keyboard shortcuts");
    h.run_steps(3);
    named(&h, "frame");
}

#[test]
fn find_in_tree_goes_to_the_deepest_instance_clicked() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // frame places a pair (s1) of bolts, l and r, 80 mm apart.
    let p = Project::new();
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "pair", "--assembly"]);
    p.ok(&[
        "feature", "add", "pair", "instance", "--id", "l", "--of", "bolt",
    ]);
    p.ok(&[
        "feature", "add", "pair", "instance", "--id", "r", "--of", "bolt", "--origin", "80,0,0",
    ]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "s1", "--of", "pair", "--fixed",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.idle()
                && o.ws
                    .model
                    .meshes
                    .contains_key(&("frame".into(), "s1/r/shank".into()))
        }
        _ => false,
    });
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [-0.005, -0.005, 0.0],
            [0.085, 0.005, 0.02],
            ryucad::view::StandardView::Front,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    // The front of bolt r's shank, right-clicked.
    let at = on_screen(&h, [0.08, -0.003, 0.01]);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    let hover = h.state().opened().view.hover.clone().unwrap();
    assert!(hover.entity.starts_with("frame/s1/r/"), "{}", hover.entity);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    context_item(&mut h, "Find in tree");
    // Its row: the keyboard's, its parents opened; the instance selected.
    frames(&mut h, |a| {
        let o = a.opened();
        o.view.tree.cursor.as_deref() == Some("placed:frame/s1/r")
            && o.ws
                .myself()
                .is_some_and(|m| m.selection == ["frame/s1/r".to_owned()])
    });
    let o = h.state().opened();
    let rows = ryucad_app::ui::tiles::tree::rows(&o.ws).0;
    let s1 = rows.iter().find(|r| r.id == "feature:frame/s1").unwrap();
    assert!(o.view.tree.is_open(s1));
    assert!(
        h.query_by_label("Search tree").is_some(),
        "the tree is open"
    );
}

#[test]
fn rows_opened_in_the_tree_are_remembered_when_the_project_opens_again() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    let rows =
        |h: &Harness<'static, App>| ryucad_app::ui::tiles::tree::rows(&h.state().opened().ws).0;
    let open = |h: &Harness<'static, App>, id: &str| {
        let rows = rows(h);
        let r = rows.iter().find(|r| r.id == id).unwrap().clone();
        h.state().opened().view.tree.is_open(&r)
    };
    // The shown part opens one level; its solid starts closed.
    assert!(open(&h, "part:p") && !open(&h, "solid:p/base"));
    h.get_by(|n| n.label().is_some_and(|l| l.starts_with("Expand base")))
        .click();
    frames(&mut h, |a| {
        let o = a.opened();
        let rows = ryucad_app::ui::tiles::tree::rows(&o.ws).0;
        rows.iter()
            .find(|r| r.id == "solid:p/base")
            .is_some_and(|r| o.view.tree.is_open(r))
    });
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.save_tree_before_closing();
    }
    drop(h);
    // In the user's config folder for this project, not in the project.
    assert!(
        !std::fs::read_to_string(p.root.join("ryucad.json"))
            .unwrap()
            .contains("ui.tree")
    );
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    assert!(open(&h, "solid:p/base"), "remembered");
}

#[test]
fn a_mates_angle_is_edited_in_the_property_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = common::mated();
    p.ok(&["feature", "edit", "frame", "m1", "--angle", "30deg"]);
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.idle()
                && o.ws
                    .model
                    .meshes
                    .contains_key(&("frame".into(), "ring:3/pin/shank".into()))
        }
        _ => false,
    });
    h.step();
    // The tree: the assembly's solve, what its mates leave each instance,
    // the mate and the pattern's copies.
    h.get_by(|n| {
        n.label()
            .is_some_and(|l| l.starts_with("frame") && l.ends_with("(assembly, well)"))
    });
    h.get_by_label("pin (bolt @ working, 0 dof)");
    h.get_by_label("base (plate @ working, fixed)");
    h.get_by_label("ring (instance_pattern, 3 copies)");
    common::expand_all(&mut h);
    h.get_by_label("ring:2/pin");
    // The tree says where its value stands (ryucad 26.C).
    h.get_by_label("m1 (revolute: base → pin, 30.0°)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    // Chosen, the mate draws both its connectors' frames: three axes each,
    // from where the report says they are.
    let (lines, names) = {
        let o = h.state_mut().opened_mut();
        o.view.mate_frames(&o.ws)
    };
    assert_eq!(lines.len(), 6);
    assert_eq!(
        names.iter().map(|n| n.0.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let report = p.ok(&["rebuild", "frame"]);
    let m1 = report["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "m1")
        .unwrap()
        .clone();
    let origin = |v: &serde_json::Value| [0, 1, 2].map(|k| v[k].as_f64().unwrap());
    assert_eq!(names[0].1, origin(&m1["mate"]["frames"]["a"]["origin_m"]));
    assert_eq!(names[1].1, origin(&m1["mate"]["frames"]["b"]["origin_m"]));
    h.step();
    let field = h.get_all_by_value("30 deg").next().unwrap();
    field.set_text_value_accesskit("45 deg");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "frame", "m1"]);
    assert_eq!(shown["angle"]["value"], "45 deg");
    // The pin turned with it, written.
    let solved = p.ok(&["assembly", "solve", "frame"]);
    assert_eq!(solved["solve"]["stale"], false);
}

/// A bolt, and an assembly `frame` placing it twice, 40 mm apart.
/// Runs frames until both bolts are drawn.
fn both_bolts(h: &mut Harness<'static, App>) {
    frames(h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.idle()
                && ["b1/shank", "b2/shank"].iter().all(|k| {
                    o.ws.model
                        .meshes
                        .contains_key(&("frame".into(), (*k).into()))
                })
        }
        _ => false,
    });
    h.step();
}

/// A point of the view over `feature`'s body, found by moving the
/// pointer across the view.
fn over_body(h: &mut Harness<'static, App>, feature: &str) -> egui::Pos2 {
    let rect = h.state().opened().view.rect;
    for j in 1..16 {
        for i in 1..24 {
            let at = egui::pos2(
                rect.min.x + rect.width() * i as f32 / 24.0,
                rect.min.y + rect.height() * j as f32 / 16.0,
            );
            h.event(egui::Event::PointerMoved(at));
            h.step();
            if h.state()
                .opened()
                .view
                .hover
                .as_ref()
                .is_some_and(|x| x.feature == feature)
            {
                return at;
            }
        }
    }
    panic!("{feature} isn't in view");
}

fn hidden(app: &App) -> Vec<String> {
    app.opened().ws.model.hidden.iter().cloned().collect()
}

/// Presses Tab with `modifiers` as the window gets it: through the app's
/// input hook, which takes Tab over the viewport away from egui (#136).
fn tab(h: &mut Harness<'static, App>, modifiers: egui::Modifiers) {
    hooked(h, egui::Key::Tab, modifiers);
}

/// Presses `key` with `modifiers` through the app's input hook, as the
/// window gets it: the viewport's keys and Tab into a tile are taken
/// there, before egui sees them.
fn hooked(h: &mut Harness<'static, App>, key: egui::Key, modifiers: egui::Modifiers) {
    let ctx = h.ctx.clone();
    let mut raw = egui::RawInput::default();
    for pressed in [true, false] {
        raw.events.push(egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        });
    }
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    for e in raw.events {
        h.event(e);
    }
    h.step();
}

#[test]
fn occurrences_hide_and_show_with_tab_and_the_tree() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    // Tab hides the bolt under the mouse: the session hears of it, and
    // it is no longer drawn or picked.
    let at = over_body(&mut h, "b2/shank");
    let focus = h.ctx.memory(|m| m.focused());
    tab(&mut h, egui::Modifiers::NONE);
    frames(&mut h, |a| hidden(a) == ["frame/b2"]);
    // Keyboard focus stays where it was (#136).
    assert_eq!(h.ctx.memory(|m| m.focused()), focus);
    let me = h.state().opened().ws.me().to_owned();
    let people = p.ok(&["participants"]);
    let mine = people["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == me.as_str())
        .unwrap()
        .clone();
    assert_eq!(mine["hidden"], serde_json::json!(["frame/b2"]));
    assert_eq!(h.state().opened().ws.model.drawn().count(), 1);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    h.step();
    assert!(
        h.state()
            .opened()
            .view
            .hover
            .as_ref()
            .is_none_or(|x| x.feature != "b2/shank")
    );
    // The tree says so; Shift+Tab over where it was shows it again.
    h.get_by_label("Show frame/b2");
    h.event(egui::Event::PointerMoved(at));
    h.step();
    tab(&mut h, egui::Modifiers::SHIFT);
    frames(&mut h, |a| hidden(a).is_empty());
    // The tree's checkbox hides and shows; Ctrl+Shift+Tab shows all.
    h.get_by_label("Show frame/b1").click();
    frames(&mut h, |a| hidden(a) == ["frame/b1"]);
    h.get_by_label("Show frame/b1").click();
    frames(&mut h, |a| hidden(a).is_empty());
    p.ok(&["hide", "frame/b1", "frame/b2"]);
    frames(&mut h, |a| hidden(a).len() == 2);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    tab(&mut h, egui::Modifiers::COMMAND | egui::Modifiers::SHIFT);
    frames(&mut h, |a| hidden(a).is_empty());
    // Ctrl+Shift+Tab as macOS sends it, Ctrl not being Command there (#142).
    p.ok(&["hide", "frame/b1"]);
    frames(&mut h, |a| hidden(a).len() == 1);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    tab(
        &mut h,
        egui::Modifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        },
    );
    frames(&mut h, |a| hidden(a).is_empty());
}

/// [`frames`], saying what it waited for and the Move tool's state when
/// it times out.
fn waited(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let t = Instant::now();
    loop {
        h.step();
        if done(h.state()) {
            return;
        }
        let o = h.state().opened();
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}: {:?}, {:?}, {:?}, {} meshes, idle {}",
            o.ws.assembly.mover,
            o.ws.assembly.mating,
            o.ws.assembly.drag_note,
            o.ws.model.meshes.len(),
            o.ws.idle()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Where the Move tool's handle `k` (an arrow, or with `ring` a ring's
/// rightmost point) is in the window now.
fn move_handle(h: &mut Harness<'static, App>, k: usize, ring: bool) -> egui::Pos2 {
    let o = h.state_mut().opened_mut();
    let length = o.view.handle_length(&o.ws);
    let m = o.ws.assembly.mover.clone().expect("the Move tool is on");
    let (arrows, rings) = m.handles(length);
    let p = if ring {
        let r = rings[k];
        // Off the arrows: the ring's point half way between the two axes
        // its plane holds.
        let axes = m.axes();
        let (a, b) = (axes[(k + 1) % 3], axes[(k + 2) % 3]);
        let h = std::f64::consts::FRAC_1_SQRT_2;
        [0, 1, 2].map(|i| r.centre[i] + r.radius * h * (a[i] + b[i]))
    } else {
        let a = arrows[k];
        [0, 1, 2].map(|i| a.from[i] + a.dir[i] * a.length * 0.7)
    };
    on_screen(h, p)
}

#[test]
fn a_typed_move_by_the_handle_is_written_in_direct_edit_and_proposed_in_annotate() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let x_of = |p: &Project| {
        p.ok(&["feature", "show", "frame", "b2"])["pose"]["origin_m"][0]
            .as_f64()
            .unwrap()
    };
    // Select b2 and press Move: three arrows and rings at its middle.
    let at = over_body(&mut h, "b2/shank");
    click(&h, at);
    waited(&mut h, "b2 selected", |a| {
        !a.opened().ws.myself().unwrap().selection.is_empty()
    });
    h.get_by_label("Move").click();
    waited(&mut h, "the Move tool on", |a| {
        a.opened().ws.assembly.mover.is_some()
    });
    h.run_steps(2);
    // A click on x's arrow opens the field at 0; 20 typed and Enter.
    let x = move_handle(&mut h, 0, false);
    click(&h, x);
    waited(&mut h, "a handle's value", |a| {
        a.opened()
            .ws
            .assembly
            .mover
            .as_ref()
            .is_some_and(|m| m.grip.is_some())
    });
    h.run_steps(2);
    h.get_by_label("Move value").type_text("20");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    waited(&mut h, "the move sent", |a| {
        a.opened().ws.assembly.mover.is_none() && a.opened().ws.idle()
    });
    let t = Instant::now();
    while (x_of(&p) - 0.06).abs() > 1e-9 {
        assert!(t.elapsed() < Duration::from_secs(30), "{}", x_of(&p));
        h.step();
    }
    // In Annotate the same edit is a proposal: nothing moves.
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::Annotate);
    // The window reads its draft now: wait until both bolts are drawn
    // from it.
    frames(&mut h, |a| a.opened().ws.idle());
    both_bolts(&mut h);
    h.run_steps(2);
    h.get_by_label("Move").click();
    waited(&mut h, "the Move tool on", |a| {
        a.opened().ws.assembly.mover.is_some()
    });
    h.run_steps(2);
    // Framed again: the draft's reading may leave b2 out of the view.
    {
        let o = h.state_mut().opened_mut();
        o.view.fit(&mut o.ws, None);
    }
    for _ in 0..30 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    let x = move_handle(&mut h, 0, false);
    assert!(
        h.state().opened().view.rect.contains(x),
        "{x:?} out of the view"
    );
    click(&h, x);
    waited(&mut h, "a handle's value in Annotate", |a| {
        a.opened()
            .ws
            .assembly
            .mover
            .as_ref()
            .is_some_and(|m| m.grip.is_some())
    });
    h.run_steps(2);
    h.get_by_label("Move value").type_text("5");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    let t = Instant::now();
    loop {
        let listed = p.ok(&["annotations", "list"]);
        if let Some(a) = listed["annotations"].as_array().unwrap().first() {
            assert_eq!(a["change"]["request"]["method"], "assembly.move", "{a}");
            assert_eq!(a["change"]["rough"], false, "{a}");
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "no proposal");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!((x_of(&p) - 0.06).abs() < 1e-9, "unchanged: {}", x_of(&p));
}

#[test]
fn a_dragged_ring_previews_and_esc_drops_the_value_then_the_tool() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let at = over_body(&mut h, "b2/shank");
    click(&h, at);
    frames(&mut h, |a| {
        !a.opened().ws.myself().unwrap().selection.is_empty()
    });
    h.get_by_label("Move").click();
    frames(&mut h, |a| a.opened().ws.assembly.mover.is_some());
    h.run_steps(2);
    // Round z's ring by a drag: it snaps to 15° steps and previews.
    let from = move_handle(&mut h, 2, true);
    h.event(egui::Event::PointerMoved(from));
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    let middle = on_screen(
        &h,
        h.state()
            .opened()
            .ws
            .assembly
            .mover
            .as_ref()
            .unwrap()
            .middle,
    );
    let r = from - middle;
    for i in 1..=12 {
        let t = std::f32::consts::FRAC_PI_2 * i as f32 / 12.0;
        let (s, c) = t.sin_cos();
        let q = middle + egui::vec2(r.x * c - r.y * s, r.x * s + r.y * c);
        h.event(egui::Event::PointerMoved(q));
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.event(egui::Event::PointerButton {
        pos: middle + egui::vec2(-r.y, r.x),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    frames(&mut h, |a| !a.opened().ws.model.preview.is_empty());
    {
        let m = h.state().opened().ws.assembly.mover.clone().unwrap();
        assert_eq!(m.grip, Some(ryucad_app::core::mover::Grip::Ring(2)));
        let steps = m.value / ryucad_app::core::mover::ANGLE_STEP;
        assert!(
            m.value != 0.0 && (steps - steps.round()).abs() < 1e-9,
            "{}",
            m.value
        );
    }
    // Esc drops the value and its preview, a second Esc the tool; nothing
    // was written.
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .assembly
            .mover
            .as_ref()
            .is_some_and(|m| m.grip.is_none())
            && a.opened().ws.model.preview.is_empty()
    });
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| a.opened().ws.assembly.mover.is_none());
    let x = p.ok(&["feature", "show", "frame", "b2"])["pose"]["x"].clone();
    assert_eq!(x, serde_json::json!([1, 0, 0]));
}

/// #753, #731: Move acts on an instance chosen by its row or a whole-body
/// pick, and a fixed one says why it can't before Move is tried.
#[test]
fn move_works_on_an_instance_chosen_by_its_row_or_a_whole_body_pick() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let chosen =
        |a: &App, i: &str| a.opened().view.chosen == Some(("frame".to_owned(), i.to_owned()));
    h.get_by_label("b1 (bolt @ working, fixed)").click();
    frames(&mut h, |a| chosen(a, "b1"));
    h.run_steps(2);
    assert!(h.get_by_label("Move").accesskit_node().is_disabled());
    h.get_by_label_contains("Can't move: b1 is fixed");
    h.get_by(|n| {
        n.label()
            .is_some_and(|l| l.starts_with("b2 (bolt @ working"))
    })
    .click();
    frames(&mut h, |a| chosen(a, "b2"));
    h.run_steps(2);
    assert!(h.state().opened().ws.myself().unwrap().selection.is_empty());
    assert!(!h.get_by_label("Move").accesskit_node().is_disabled());
    h.get_by_label("Move").click();
    waited(&mut h, "the Move tool on b2", |a| {
        a.opened()
            .ws
            .assembly
            .mover
            .as_ref()
            .is_some_and(|m| m.instance == "b2")
    });
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| a.opened().ws.assembly.mover.is_none());
    h.state_mut().opened_mut().view.filter.bodies = true;
    h.run_steps(2);
    let at = over_body(&mut h, "b2/shank");
    click(&h, at);
    frames(&mut h, |a| chosen(a, "b2"));
    h.run_steps(2);
    assert!(!h.get_by_label("Move").accesskit_node().is_disabled());
}

#[test]
fn a_fixed_instance_shows_no_handles_and_says_why() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let at = over_body(&mut h, "b1/shank");
    click(&h, at);
    frames(&mut h, |a| {
        !a.opened().ws.myself().unwrap().selection.is_empty()
    });
    h.run_steps(2);
    assert!(h.get_by_label("Move").accesskit_node().is_disabled());
    h.get_by_label("Move").click();
    h.run_steps(2);
    assert!(h.state().opened().ws.assembly.mover.is_none());
    h.run_steps(2);
    h.get_by_label_contains("b1 is fixed: free it with --fixed false");
}

#[test]
fn a_mate_is_picked_previewed_and_added_from_its_dialog() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, _, _) = common::plate_and_bolt();
    let mut h = window(&p);
    waited(&mut h, "the frame drawn", |a| {
        a.opened().ws.idle() && a.opened().ws.model.middles("frame").len() == 2
    });
    h.step();
    menu(&mut h, "Edit", "Mate…");
    waited(&mut h, "step 2", |a| {
        a.opened().ws.assembly.mating.is_some()
    });
    shown(&mut h, "Mate");
    // The bolt, then the plate: each click picks for the next side.
    let pin = over_body(&mut h, "pin/shank");
    click(&h, pin);
    waited(&mut h, "step 3", |a| {
        a.opened().ws.assembly.mating.as_ref().unwrap().a.is_some()
    });
    // A second pick on the same instance is refused in the dialog.
    click(&h, pin);
    waited(&mut h, "step 4", |a| {
        a.opened()
            .ws
            .assembly
            .mating
            .as_ref()
            .unwrap()
            .note
            .is_some()
    });
    assert!(
        h.state()
            .opened()
            .ws
            .assembly
            .mating
            .as_ref()
            .unwrap()
            .b
            .is_none()
    );
    let base = over_body(&mut h, "base/slab");
    click(&h, base);
    waited(&mut h, "step 5", |a| {
        a.opened().ws.assembly.mating.as_ref().unwrap().b.is_some()
    });
    // Fastened holds wherever they are: Add is enabled once it solved.
    waited(&mut h, "step 6", |a| {
        a.opened()
            .ws
            .assembly
            .mating
            .as_ref()
            .is_some_and(|d| d.addable())
    });
    assert!(
        h.state().opened().ws.myself().unwrap().selection.is_empty(),
        "picks don't select"
    );
    h.run_steps(2);
    let add = h.get_by_label("Add");
    assert!(!add.accesskit_node().is_disabled());
    add.click();
    waited(&mut h, "step 7", |a| {
        a.opened().ws.assembly.mating.is_none() && a.opened().ws.idle()
    });
    let t = Instant::now();
    while !p
        .ok(&["feature", "list", "frame"])
        .to_string()
        .contains("\"mate\"")
    {
        assert!(t.elapsed() < Duration::from_secs(30), "no mate written");
        h.step();
    }
}

#[test]
fn the_mate_dialogs_add_waits_for_both_picks_and_esc_closes_it() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, _, _) = common::plate_and_bolt();
    let mut h = window(&p);
    waited(&mut h, "the frame drawn", |a| {
        a.opened().ws.idle() && a.opened().ws.model.middles("frame").len() == 2
    });
    h.step();
    menu(&mut h, "Edit", "Mate…");
    shown(&mut h, "Mate");
    let pin = over_body(&mut h, "pin/shank");
    click(&h, pin);
    waited(&mut h, "step 2", |a| {
        a.opened().ws.assembly.mating.as_ref().unwrap().a.is_some()
    });
    h.run_steps(2);
    assert!(h.get_by_label("Add").accesskit_node().is_disabled());
    // In View it can't be opened at all.
    h.key_press(egui::Key::Escape);
    waited(&mut h, "step 3", |a| {
        a.opened().ws.assembly.mating.is_none()
    });
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::View);
    waited(&mut h, "step 4", |a| a.opened().ws.idle());
    menu(&mut h, "Edit", "Mate…");
    h.run_steps(2);
    assert!(h.state().opened().ws.assembly.mating.is_none());
}

#[test]
fn a_free_instance_is_dragged_and_written_once() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    // Where the left button doesn't navigate, a left-drag moves.
    p.ok(&["config", "set", "ui.navigation", "solidworks"]);
    let mut h = window(&p);
    both_bolts(&mut h);
    frames(&mut h, |a| {
        a.opened().view.nav.style == ryucad_app::core::nav::Navigation::Solidworks
    });
    let moves = |p: &Project| {
        p.ok(&["activity"])["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["method"] == "assembly.move")
            .count()
    };
    let before = moves(&p);
    let press = |h: &Harness<'static, App>, pos: egui::Pos2, pressed: bool| {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    };
    // The fixed bolt doesn't move, and the status line says why.
    let fixed = over_body(&mut h, "b1/shank");
    press(&h, fixed, true);
    for i in 1..=5 {
        h.event(egui::Event::PointerMoved(
            fixed + egui::vec2(8.0 * i as f32, 0.0),
        ));
        h.step();
    }
    press(&h, fixed + egui::vec2(40.0, 0.0), false);
    h.step();
    assert!(
        h.state()
            .opened()
            .ws
            .assembly
            .drag_note
            .as_deref()
            .is_some_and(|n| n.starts_with("b1 is fixed"))
    );
    // The free one follows the pointer, previewed by solves, and one move
    // is written when it is let go.
    let at = over_body(&mut h, "b2/shank");
    press(&h, at, true);
    for i in 1..=10 {
        h.event(egui::Event::PointerMoved(
            at + egui::vec2(6.0 * i as f32, 0.0),
        ));
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    frames(&mut h, |a| !a.opened().ws.model.preview.is_empty());
    press(&h, at + egui::vec2(60.0, 0.0), false);
    frames(&mut h, |a| {
        a.opened().ws.assembly.drag.is_none() && a.opened().ws.idle()
    });
    let t = Instant::now();
    while moves(&p) == before {
        assert!(t.elapsed() < Duration::from_secs(30), "no move written");
        h.step();
    }
    assert_eq!(moves(&p), before + 1, "one write for the whole drag");
    let shown = p.ok(&["feature", "show", "frame", "b2"]);
    let x = shown["pose"]["origin_m"][0].as_f64().unwrap();
    assert!(x > 0.04 + 1e-4, "moved along x: {x}");
    // Undone like any other change.
    let entries = p.ok(&["activity"])["entries"].clone();
    let seq = entries
        .as_array()
        .unwrap()
        .iter()
        .rfind(|e| e["method"] == "assembly.move")
        .unwrap()["seq"]
        .to_string();
    p.ok(&["undo", "--entry", &seq]);
    let back = p.ok(&["feature", "show", "frame", "b2"]);
    assert_eq!(back["pose"]["origin_m"][0], 0.04);
    p.ok(&["config", "set", "ui.navigation", "ryucad"]);
}

fn occt(name: &str) -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../ryustep/tests/data/occt")
        .join(name)
}

/// Types `text` into the field labelled `label`.
fn type_into(h: &mut Harness<'static, App>, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.step();
    h.get_by_label(label).type_text(text);
    h.step();
}

#[test]
fn file_import_step_plans_then_imports() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    menu(&mut h, "File", "Import STEP…");
    shown(&mut h, "STEP file");
    type_into(
        &mut h,
        "STEP file",
        &occt("box_ap214.stp").display().to_string(),
    );
    // Healed: references are a_step_file_imports_as_a_reference's.
    h.get_by_label("Convert to solids (heal)").click();
    h.step();
    h.get_by_label("Plan").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .exchange
            .import
            .as_ref()
            .is_some_and(|i| i.current().is_some())
    });
    shown(&mut h, "part-2 (new part, product part 2)");
    let first = h
        .state()
        .opened()
        .ws
        .exchange
        .import
        .as_ref()
        .and_then(|i| i.current())
        .map(|p| p.transfer[0].clone())
        .unwrap();
    assert!(first.starts_with("geometry: "), "{first}");
    shown(&mut h, "What the file holds:");
    shown(&mut h, &format!("    {first}"));
    assert!(!p.root.join("imports").exists(), "a plan writes nothing");
    h.get_by_label("Import").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .part("part-2")
            .and_then(|p| p.feature("body"))
            .is_some_and(|f| f.import.is_some())
    });
    common::expand_all(&mut h);
    shown(&mut h, "body (import: box_ap214.step / part 2)");
    // Chosen, the import offers its update, for its own file.
    h.get_by_label("body (import: box_ap214.step / part 2)")
        .click();
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    // The dialog's, past the tiles' tabs' close buttons.
    h.get_all_by_label("Close").last().unwrap().click();
    h.step();
    menu(&mut h, "File", "Update import…");
    shown(&mut h, "Update import");
    assert_eq!(
        h.state()
            .opened()
            .ws
            .exchange
            .import
            .as_ref()
            .unwrap()
            .update
            .as_deref(),
        Some("imports/box_ap214.step")
    );
}

/// Import STEP… leaves "Convert to solids (heal)" off: the body is a
/// reference import, its rows say so, and its solid's menu converts it to
/// a solid, whose menu then offers to keep it as a reference.
#[test]
fn a_step_file_imports_as_a_reference_and_its_row_converts_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    menu(&mut h, "File", "Import STEP…");
    shown(&mut h, "Convert to solids (heal)");
    type_into(
        &mut h,
        "STEP file",
        &occt("box_ap214.stp").display().to_string(),
    );
    h.get_by_label("Plan").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .exchange
            .import
            .as_ref()
            .is_some_and(|i| i.current().is_some())
    });
    shown(
        &mut h,
        "    body (body 0, reference): 6 faces, 12 edges, 8 vertices",
    );
    h.get_by_label("Import").click();
    let mode = |a: &App| {
        a.opened()
            .ws
            .part("part-2")
            .and_then(|p| p.feature("body"))
            .and_then(|f| f.import.as_ref())
            .map(|i| i.reference)
    };
    frames(&mut h, |a| mode(a) == Some(true));
    // The dialog's, past the tiles' tabs' close buttons.
    h.get_all_by_label("Close").last().unwrap().click();
    h.step();
    common::expand_all(&mut h);
    shown(&mut h, "body (import: box_ap214.step / part 2, reference)");
    h.get_by_label("body (solid, reference)").click_secondary();
    context_item(&mut h, "Convert to solid");
    frames(&mut h, |a| mode(a) == Some(false));
    common::expand_all(&mut h);
    shown(&mut h, "body (import: box_ap214.step / part 2)");
    h.get_by_label("body (solid)").click_secondary();
    context_item(&mut h, "Keep as reference");
    frames(&mut h, |a| mode(a) == Some(true));
    shown(&mut h, "body (solid, reference)");
}

/// Converting an import writes the part's files and can't be suggested
/// (`import.convert` isn't proposable): in View and Annotate the solid's
/// menu and the property panel's button are disabled, saying Direct edit
/// does it; in Direct edit the button converts.
#[test]
fn converting_an_import_is_gated_by_mode() {
    use egui_kittest::kittest::NodeT;
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    p.ok(&[
        "import",
        &occt("box_ap214.stp").display().to_string(),
        "--part",
        "box",
    ]);
    let mut h = viewing(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.part("box").is_some()
    });
    let mode = |a: &App| {
        a.opened()
            .ws
            .part("box")
            .and_then(|p| p.feature("body"))
            .and_then(|f| f.import.as_ref())
            .map(|i| i.reference)
    };
    frames(&mut h, |a| mode(a) == Some(true));
    let row = "body (import: box_ap214.step / part 2, reference)";
    common::expand_all(&mut h);
    h.get_by_label(row).click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.run_steps(2);
    for m in [Mode::View, Mode::Annotate] {
        h.state_mut().opened_mut().ws.set_mode(m);
        frames(&mut h, |a| a.opened().ws.idle());
        h.run_steps(2);
        assert!(
            h.query_by_label("Convert to solid").is_none(),
            "the panel's button in {m:?}"
        );
        h.get_by_label("body (solid, reference)").click_secondary();
        for _ in 0..10 {
            h.step();
        }
        let item = h
            .get_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .unwrap()
            .get_by_label("Convert to solid")
            .accesskit_node()
            .is_disabled();
        assert!(item, "the solid's menu in {m:?}");
        h.key_press(egui::Key::Escape);
        h.run_steps(2);
        assert_eq!(mode(h.state()), Some(true), "nothing written in {m:?}");
    }
    h.state_mut().opened_mut().ws.set_mode(Mode::Edit);
    frames(&mut h, |a| a.opened().ws.idle());
    h.run_steps(2);
    let button = h.get_by_label("Convert to solid");
    assert!(!button.accesskit_node().is_disabled());
    button.click();
    frames(&mut h, |a| mode(a) == Some(false));
}

#[test]
fn file_export_writes_the_shown_part() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "File", "Export…");
    shown(&mut h, "Save as");
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("p.step");
    type_into(&mut h, "Save as", &path.display().to_string());
    h.get_by_label("Export").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .exchange
            .export
            .as_ref()
            .is_some_and(|e| e.done.is_some() || e.error.is_some())
    });
    let e = h.state().opened().ws.exchange.export.clone().unwrap();
    assert!(e.error.is_none(), "{:?}", e.error);
    assert_eq!(e.part, "p");
    let bytes = std::fs::read(&path).unwrap();
    assert!(bytes.starts_with(b"ISO-10303-21;"));
    assert_eq!(e.done.unwrap().bytes, bytes.len() as u64);
    // Chosen STL, the path's extension follows, and the file is the
    // daemon's: the window held no bytes.
    h.get_by_label("Format").click();
    h.run();
    h.get_by_label("STL").click();
    h.run();
    shown(&mut h, "Chord");
    let stl = out.path().join("p.stl");
    assert_eq!(
        h.state().opened().ws.exchange.export.as_ref().unwrap().path,
        stl.display().to_string()
    );
    h.get_by_label("Export").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .exchange
            .export
            .as_ref()
            .is_some_and(|e| !e.waiting && (e.done.is_some() || e.error.is_some()))
    });
    let e = h.state().opened().ws.exchange.export.clone().unwrap();
    assert!(e.error.is_none(), "{:?}", e.error);
    let bytes = std::fs::read(&stl).unwrap();
    assert!(bytes.starts_with(b"ryucad "));
    assert!(e.done.unwrap().triangles.is_some_and(|t| t > 0));
}

/// A bolt (a cylinder) and a frame placing it twice, and a nut once.
fn framed_bolts() -> Project {
    let p = Project::new();
    p.ok(&["part", "create", "bolt"]);
    p.ok(&[
        "feature",
        "add",
        "bolt",
        "cylinder",
        "--id",
        "shank",
        "--param",
        "radius=3",
        "--param",
        "height=20",
    ]);
    p.ok(&["part", "create", "nut"]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    for (id, of, at) in [
        ("b1", "bolt", "0,0,0"),
        ("b2", "bolt", "40,0,0"),
        ("n1", "nut", "0,0,0"),
    ] {
        p.ok(&[
            "feature", "add", "frame", "instance", "--id", id, "--of", of, "--origin", at,
        ]);
    }
    p
}

fn bolts_drawn(a: &App) -> bool {
    match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.idle()
                && o.ws
                    .model
                    .meshes
                    .contains_key(&("frame".into(), "b2/shank".into()))
        }
        _ => false,
    }
}

/// Opens the BOM tab of a window on `framed_bolts`, read.
/// Tall enough for a few more lines: a table draws only those in view.
fn bom_tab(p: &Project) -> Harness<'static, App> {
    let mut h = sized(p, 1500.0);
    frames(&mut h, bolts_drawn);
    h.get_by_label("BOM").click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.pdm.bom.root.is_some()
    });
    shown(&mut h, "BOM line: frame, the assembly itself");
    h
}

#[test]
fn the_bom_tab_chooses_a_line_and_goes_flat() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = framed_bolts();
    let mut h = bom_tab(&p);
    // Pointing at a line lights its occurrences up, and only them.
    let lit = |h: &Harness<'static, App>| -> Vec<String> {
        let lit = &h.state().opened().ws.model.lit;
        lit.iter().map(|(r, _)| r.clone()).collect()
    };
    h.get_by_label("BOM line 1: bolt").hover();
    h.run_steps(2);
    assert_eq!(lit(&h), ["frame/b1", "frame/b2"]);
    h.get_by_label("BOM line: frame, the assembly itself")
        .hover();
    h.run_steps(2);
    assert_eq!(lit(&h), ["frame/b1", "frame/b2", "frame/n1"]);
    // Choosing a line selects its occurrences and frames them (the bolts are
    // all there is to draw, so from a view that isn't already framed).
    let camera = &mut h.state_mut().opened_mut().view.nav.camera;
    camera.eye[2] += 0.1;
    camera.target[2] += 0.1;
    let before = h.state().opened().view.nav.camera.clone();
    h.get_by_label("BOM line 1: bolt").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == ["frame/b1", "frame/b2"])
    });
    // The camera eases there.
    frames(&mut h, |a| a.opened().view.nav.turn.is_none());
    assert_ne!(h.state().opened().view.nav.camera, before);
    // Flat: one line per part.
    h.get_by_label("Flat").click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && !a.opened().ws.pdm.bom.flat_lines.is_empty()
    });
    shown(&mut h, "BOM line: bolt working");
}

#[test]
fn an_item_number_is_set_in_the_bom_tab() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = framed_bolts();
    let csv = |p: &Project| p.ok(&["bom", "frame", "--format", "csv"]).to_string();
    let before = csv(&p);
    let mut h = bom_tab(&p);
    let field = "Item of bolt in frame";
    assert!(h.query_by_label("Set Item of bolt in frame").is_none());
    let set = |h: &mut Harness<'static, App>, n: u64| {
        frames(h, move |a| {
            let t = &a.opened().ws.pdm.bom;
            a.opened().ws.idle() && t.editing.is_none() && t.tree[0].item == Some(n)
        });
    };
    // Its row's tick sets it.
    h.get_by_label(field).set_text_value_accesskit("7");
    shown(&mut h, "Set Item of bolt in frame");
    h.get_by_label("Set Item of bolt in frame").click();
    set(&mut h, 7);
    let bom = p.ok(&["bom", "frame"]);
    assert_eq!(bom["tree"]["children"][0]["item"], 7);
    // What isn't a number says so and has no tick; Esc puts it back.
    h.get_by_label(field).click();
    h.step();
    h.get_by_label(field).set_text_value_accesskit("0");
    h.step();
    h.step();
    assert!(h.query_by_label("Set Item of bolt in frame").is_none());
    assert!(h.query_by_label_contains("whole number from 1").is_some());
    h.key_press(egui::Key::Escape);
    h.step();
    h.step();
    let value = |h: &Harness<'static, App>| h.get_by_label(field).value();
    assert_eq!(value(&h).as_deref(), Some("7"));
    // Enter sets it too.
    h.get_by_label(field).click();
    h.step();
    h.get_by_label(field).set_text_value_accesskit("1");
    h.step();
    h.key_press(egui::Key::Enter);
    set(&mut h, 1);
    assert_eq!(csv(&p), before, "the CSV is as it was");
    // View has no field, and says the number.
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::View);
    frames(&mut h, |a| a.opened().ws.idle());
    h.step();
    assert!(h.query_by_label(field).is_none());
    h.get_by_label("BOM line 1: bolt");
    // The flat BOM's numbers aren't edited.
    h.get_by_label("Flat").click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && !a.opened().ws.pdm.bom.flat_lines.is_empty()
    });
    h.step();
    assert!(h.query_by_label("Item of bolt in frame").is_none());
}

#[test]
fn where_used_shows_an_assembly() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = framed_bolts();
    let mut h = window(&p);
    frames(&mut h, bolts_drawn);
    // The bolt chosen in the tree: the Part section says where it is used.
    common::expand_all(&mut h);
    h.get_by_label("shank (cylinder)").click();
    show_tab(&mut h, "part");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .pdm
            .where_used
            .as_ref()
            .is_some_and(|w| w.part == "bolt")
    });
    shown(&mut h, "Used in, 1");
    h.get_by_label("frame (2)");
    // A click lands where the button is drawn, so the panel must have
    // settled with it in view: the chosen feature's form arrives on its
    // own and pushes the section down, past the window's foot where text
    // runs taller (Windows' software adapter).
    frames(&mut h, |a| a.opened().ws.idle());
    h.get_by_label("Show frame").scroll_to_me();
    for _ in 0..30 {
        h.step();
    }
    let r = h.get_by_label("Show frame").rect();
    assert!(r.bottom() <= 700.0, "Show frame is out of view at {r:?}");
    // Choosing the shank showed the bolt alone, so the frame's row lights
    // nothing. With the frame on screen again and the shank still chosen,
    // the row lights the bolts in it, and nothing else.
    let lit = |h: &Harness<'static, App>| -> Vec<String> {
        let lit = &h.state().opened().ws.model.lit;
        lit.iter().map(|(r, _)| r.clone()).collect()
    };
    let row = h.get_by_label("frame (2)").rect().center();
    h.hover_at(row);
    h.run_steps(3);
    assert!(lit(&h).is_empty());
    h.state_mut().opened_mut().ws.set_focus(None);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.model.shown() == ["frame"]
    });
    h.run_steps(3);
    let row = h.get_by_label("frame (2)").rect().center();
    h.hover_at(row);
    h.run_steps(3);
    assert_eq!(lit(&h), ["frame/b1", "frame/b2"]);
    h.event(egui::Event::PointerGone);
    h.run_steps(3);
    assert!(lit(&h).is_empty());
    h.get_by_label("Show frame").click();
    frames(&mut h, |a| {
        a.opened().ws.model.focus.as_deref() == Some("frame")
    });
}

/// #1967: an organization's use opens its repository in the browser (here
/// a record of it).
#[test]
fn an_organizations_use_opens_its_repository() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = framed_bolts();
    let mut h = window(&p);
    frames(&mut h, bolts_drawn);
    common::expand_all(&mut h);
    h.get_by_label("shank (cylinder)").click();
    show_tab(&mut h, "part");
    frames(&mut h, |a| {
        a.opened().ws.idle()
            && a.opened()
                .ws
                .pdm
                .where_used
                .as_ref()
                .is_some_and(|w| w.part == "bolt")
    });
    let opened = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = opened.clone();
    h.state_mut().opener = Box::new(move |u| sink.lock().unwrap().push(u.to_owned()));
    // The review service's answer, as it arrives.
    let used = ryucad_app::core::where_used::Use {
        assembly: "crane".into(),
        label: None,
        state: None,
        count: 2,
        paths: Vec::new(),
        folder: None,
        project_name: None,
        repo: Some("acme/crane".into()),
    };
    h.state_mut()
        .opened_mut()
        .ws
        .pdm
        .where_used
        .as_mut()
        .unwrap()
        .org = Some(Ok(vec![used]));
    h.step();
    // A table draws the rows in view: its heading first, then the row.
    for label in ["Organization, 1", "Open acme/crane"] {
        shown(&mut h, label);
        h.get_by_label(label).scroll_to_me();
        for _ in 0..30 {
            h.step();
        }
    }
    h.get_by_label("Open acme/crane").click();
    h.step();
    h.step();
    let opened = opened.lock().unwrap();
    assert_eq!(opened.len(), 1, "{opened:?}");
    assert!(opened[0].ends_with("/acme/crane"), "{opened:?}");
}

#[test]
fn a_compare_marks_the_bom_tab() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = framed_bolts().committed();
    let mut h = bom_tab(&p);
    // An agent adds a bolt; compared with HEAD, the tab says so.
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "b3", "--of", "bolt",
    ]);
    menu(&mut h, "View", "Compare with HEAD");
    frames(&mut h, |a| {
        compared(a) && a.opened().ws.idle() && a.opened().ws.pdm.bom.diff.is_some()
    });
    shown(&mut h, "Compared with HEAD: 0 new, 1 changed, 0 removed");
    shown(&mut h, "BOM line 1: bolt, Quantity 3 (was 2), changed");
    // A part placed since is added, and a line like any other: chosen,
    // it selects its occurrence, and its item number is set.
    p.ok(&["part", "create", "washer"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "w1", "--of", "washer",
    ]);
    frames(&mut h, |a| {
        let t = &a.opened().ws.pdm.bom;
        a.opened().ws.idle() && t.summary().as_deref() == Some("1 new, 1 changed, 0 removed")
    });
    shown(&mut h, "BOM line 3: washer, new");
    h.get_by_label("BOM line 3: washer, new").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == ["frame/w1"])
    });
    h.get_by_label("Item of washer in frame")
        .set_text_value_accesskit("9");
    shown(&mut h, "Set Item of washer in frame");
    h.get_by_label("Set Item of washer in frame").click();
    frames(&mut h, |a| {
        let t = &a.opened().ws.pdm.bom;
        a.opened().ws.idle() && t.editing.is_none() && t.tree.iter().any(|l| l.item == Some(9))
    });
    let bom = p.ok(&["bom", "frame"]);
    assert_eq!(bom["tree"]["children"][2]["part"], "washer");
    assert_eq!(bom["tree"]["children"][2]["item"], 9);
    // A changed number is still a field, beside what it was.
    let field = "Item of bolt in frame";
    h.get_by_label(field).set_text_value_accesskit("5");
    shown(&mut h, "Set Item of bolt in frame");
    h.get_by_label("Set Item of bolt in frame").click();
    let first = |a: &App| {
        let t = &a.opened().ws.pdm.bom;
        t.tree.iter().any(|l| l.part == "bolt" && l.item == Some(5))
    };
    frames(&mut h, move |a| a.opened().ws.idle() && first(a));
    shown(&mut h, "(was 1)");
    h.get_by_label(field);
    // A part placed no more is still a line, and does nothing.
    p.ok(&["feature", "delete", "frame", "n1"]);
    frames(&mut h, |a| {
        let t = &a.opened().ws.pdm.bom;
        a.opened().ws.idle() && t.summary().as_deref() == Some("1 new, 1 changed, 1 removed")
    });
    h.step();
    let was = h.state().opened().ws.myself().unwrap().selection.clone();
    let gone = "BOM line: nut, removed";
    h.get_by_label(gone).click();
    h.run_steps(3);
    assert_eq!(h.state().opened().ws.myself().unwrap().selection, was);
    assert!(h.query_by_label("Item of nut in frame").is_none());
}

/// Runs frames until no turn to a view is under way.
fn turned(h: &mut Harness<'static, App>) {
    frames(h, |a| a.opened().view.nav.turn.is_none());
}

/// The window camera's direction from the target towards the eye.
fn back(app: &App) -> [f64; 3] {
    let (_, _, f) = app.opened().view.nav.camera.basis();
    f.map(|x| -x)
}

fn along(a: [f64; 3], b: [f64; 3]) -> bool {
    let n = (b[0] * b[0] + b[1] * b[1] + b[2] * b[2]).sqrt();
    (0..3).all(|k| (a[k] - b[k] / n).abs() < 1e-9)
}

/// The middle, on screen, of the cube's tile that gives the view `name`,
/// as the window's camera turns the cube.
fn tile(h: &Harness<'static, App>, name: &str) -> egui::Pos2 {
    let o = h.state().opened();
    let want = ryucad::view::StandardView::named(name).unwrap();
    let (_, pts, _) = o
        .view
        .cube_widget()
        .visible(&o.view.nav.camera)
        .into_iter()
        .find(|(t, ..)| ryucad::view::StandardView::cube(t.view) == Some(want))
        .unwrap_or_else(|| panic!("{name}'s tile isn't seen"));
    let n = pts.len() as f32;
    egui::pos2(
        pts.iter().map(|p| p[0]).sum::<f32>() / n,
        pts.iter().map(|p| p[1]).sum::<f32>() / n,
    )
}

#[test]
fn the_cube_turns_the_view_and_never_picks() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // The first view is iso: the cube shows its front, right and top.
    let top = tile(&h, "top");
    h.event(egui::Event::PointerMoved(top));
    h.step();
    click(&h, top);
    h.step();
    turned(&mut h);
    assert!(
        along(back(h.state()), [0.0, 0.0, 1.0]),
        "{:?}",
        back(h.state())
    );
    // The click turned the view; it picked nothing under the cube.
    let me = h.state().opened().ws.myself().unwrap().selection.clone();
    assert!(me.is_empty(), "{me:?}");
    // From the top, the top face's corner tiles are the cube's corners.
    let corner = tile(&h, "front_top_right");
    click(&h, corner);
    h.step();
    turned(&mut h);
    assert!(along(back(h.state()), [1.0, -1.0, 1.0]));
    // An arrow rolls the view a quarter turn about the line of sight.
    let (before_back, before_up) = (back(h.state()), h.state().opened().view.nav.camera.up);
    let cube = h.state().opened().view.cube_widget();
    let (_, tri) = cube
        .arrows()
        .into_iter()
        .find(|(hit, _)| *hit == ryucad_app::core::cube::Hit::Roll(1))
        .unwrap();
    let mid = egui::pos2(
        (tri[0][0] + tri[1][0] + tri[2][0]) / 3.0,
        (tri[0][1] + tri[1][1] + tri[2][1]) / 3.0,
    );
    h.event(egui::Event::PointerMoved(mid));
    h.step();
    click(&h, mid);
    h.step();
    turned(&mut h);
    let c = h.state().opened().view.nav.camera.clone();
    assert!(along(back(h.state()), before_back));
    let dot: f64 = (0..3).map(|k| c.up[k] * before_up[k]).sum();
    assert!(dot.abs() < 1e-9, "{:?} against {before_up:?}", c.up);
    // The camera the session holds is where the turn ended.
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.camera.as_ref() == Some(&c))
    });
}

#[test]
fn space_opens_the_view_selector_and_named_views_restore_and_save() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "view",
        "save",
        "p",
        "detail",
        "--eye",
        "60,-40,30",
        "--target",
        "10,5,2",
        "--up",
        "0,0,1",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.view.views.camera("detail").is_some()
    });
    let mid = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(mid));
    h.step();
    let isometric = h.query_all_by_label("Isometric").count();
    h.key_press(egui::Key::Space);
    shown(&mut h, "View selector");
    // Its isometric button says so (#410).
    assert_eq!(h.query_all_by_label("Isometric").count(), isometric + 1);
    h.get_by_label("detail").click();
    h.step();
    turned(&mut h);
    let c = h.state().opened().view.nav.camera.clone();
    assert!(
        (0..3).all(|k| (c.eye[k] - [0.06, -0.04, 0.03][k]).abs() < 1e-12),
        "{:?}",
        c.eye
    );
    h.run_steps(2);
    assert!(h.query_by_label("View selector").is_none());
    // Save view… keeps the window's camera under a name, in Git.
    h.event(egui::Event::PointerMoved(mid));
    h.key_press(egui::Key::Space);
    shown(&mut h, "View selector");
    h.get_by_label("Save view…").click();
    h.run_steps(2);
    h.event(egui::Event::Text("close".into()));
    h.run_steps(2);
    h.get_by_label("Save").click();
    frames(&mut h, |a| {
        a.opened().ws.view.views.camera("close").is_some()
    });
    assert!(p.root.join("parts/p/views/close.json").is_file());
    let saved = p.ok(&["view", "list", "p"]);
    let close = saved["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["view"] == "close")
        .unwrap();
    assert_eq!(close["camera"]["eye"], serde_json::json!(c.eye));
    // Enter in the name saves as the button does (#426).
    h.event(egui::Event::PointerMoved(mid));
    h.key_press(egui::Key::Space);
    shown(&mut h, "View selector");
    h.get_by_label("Save view…").click();
    h.run_steps(2);
    h.event(egui::Event::Text("entered".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().ws.view.views.camera("entered").is_some()
    });
    assert!(p.root.join("parts/p/views/entered.json").is_file());
    // Esc closes it.
    h.event(egui::Event::PointerMoved(mid));
    h.key_press(egui::Key::Space);
    shown(&mut h, "View selector");
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("View selector").is_none());
}

#[test]
fn the_navigation_styles_preset_keys_turn_the_view() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // ryucad's own: 1 is the front, as in FreeCAD.
    h.key_press(egui::Key::Num1);
    h.step();
    turned(&mut h);
    assert!(along(back(h.state()), [0.0, -1.0, 0.0]));
    // SolidWorks': Ctrl+5 is the top; 1 alone no longer turns anything.
    p.ok(&["config", "set", "ui.navigation", "solidworks"]);
    frames(&mut h, |a| {
        a.opened().view.nav.style == ryucad_app::core::nav::Navigation::Solidworks
    });
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Num5);
    h.step();
    turned(&mut h);
    assert!(along(back(h.state()), [0.0, 0.0, 1.0]));
    h.key_press(egui::Key::Num1);
    h.step();
    turned(&mut h);
    assert!(along(back(h.state()), [0.0, 0.0, 1.0]));
    // The View menu shows the preset's keys.
    h.get_by_label("View").click();
    h.run_steps(2);
    let named = |n: &egui_kittest::kittest::AccessKitNode<'_>| {
        n.label()
            .is_some_and(|l| l.starts_with("Front ") && l.contains('1'))
    };
    assert!(h.query_by(named).is_some());
    // Every window test shares the preferences.
    p.ok(&["config", "set", "ui.navigation", "ryucad"]);
}

#[test]
fn the_branches_tab_previews_and_compares_another_worktree() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    let v = p.ok(&[
        "--as",
        "agent-b",
        "worktree",
        "add",
        "../arm",
        "-b",
        "arm",
        "--no-warm",
    ]);
    let arm = std::path::PathBuf::from(v["path"].as_str().unwrap());
    // Both set the box's length: merging arm in would conflict.
    let out = common::ryucad_cmd(&ryucad().exe)
        .args(["feature", "edit", "p", "base", "--param", "x=15"])
        .current_dir(&arm)
        // In process: a daemon there would say who is attached.
        .env("RYUCAD_NO_DAEMON", "1")
        .output()
        .unwrap();
    assert!(out.status.success());
    p.ok(&["feature", "edit", "p", "base", "--param", "x=12"]);
    // Tall enough for both tables' rows.
    let mut h = sized(&p, 1300.0);
    frames(&mut h, loaded);
    show_tab(&mut h, "branches");
    let arm_s = arm.to_str().unwrap().to_owned();
    frames(&mut h, |a| {
        a.opened().ws.branches.previews.contains_key(&arm_s)
    });
    shown(&mut h, "Worktree arm");
    let row = h.get_by_label("Worktree arm");
    let cells = egui_kittest::kittest::NodeT::accesskit_node(&row)
        .description()
        .unwrap_or_default();
    assert!(cells.contains("agent-b (expected)"), "{cells}");
    assert!(cells.ends_with("1 conflict"), "{cells}");
    h.get_by_label("Show what merging arm in would leave")
        .click();
    shown(&mut h, "Merging arm in would leave, 1");
    h.get_by_label("value in p/base");
    // Compare puts the window into a compare with arm's working files.
    h.get_by_label("Compare with arm's working files").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .comparing
            .compare
            .as_ref()
            .is_some_and(|c| c.rev == format!("worktree:{arm_s}") && c.loaded)
    });
}

#[test]
fn a_branch_is_checked_out_from_its_row_and_the_dialog_names_who_is_attached() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    p.git(&["branch", "arm"]);
    p.ok(&["--as", "claude-1", "status", "reviewing"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    show_tab(&mut h, "branches");
    frames(&mut h, |a| a.opened().ws.branches.branch_list.is_some());
    shown(&mut h, "Branch main (checked out)");
    h.get_by_label("Check out arm").click();
    shown(&mut h, "claude-1 is attached and may be writing");
    h.get_by_label("Switch to arm").click();
    frames(&mut h, |a| {
        let b = &a.opened().ws.branches;
        b.checkout.is_none() && b.current_branch() == Some("arm")
    });
    shown(&mut h, "Branch arm (checked out)");
}

#[test]
fn a_branch_double_clicked_is_checked_out_and_the_status_line_follows() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    p.git(&["switch", "-q", "-c", "arm"]);
    p.ok(&["feature", "edit", "p", "base", "--param", "x=15"]);
    p.git(&["commit", "-q", "-am", "longer"]);
    p.git(&["switch", "-q", "main"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    // The branch shows in the status line, with no tab open for it.
    frames(&mut h, |a| {
        a.opened().ws.branches.status_text().as_deref() == Some("main")
    });
    h.step();
    h.get_by_label("main");
    let before = h.state().opened().ws.part("p").map(|p| p.revision.clone());
    show_tab(&mut h, "branches");
    shown(&mut h, "Branch main (checked out)");
    // A double-click on arm's row: the Check out dialog.
    // The harness's clock runs 0.75 s between the two clicks, past egui's
    // 0.3 s double-click delay: give the test a longer one.
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    let at = h.get_by_label("Branch arm").rect().center();
    click(&h, at);
    click(&h, at);
    h.step();
    shown(&mut h, "Switch to arm");
    h.get_by_label("Switch to arm").click();
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.branches.checkout.is_none()
            && ws.branches.status_text().as_deref() == Some("arm")
            && ws.part("p").map(|p| p.revision.clone()) != before
    });
    shown(&mut h, "Branch arm (checked out)");
    // The status line's branch lists the others in the palette.
    h.get_by_label("arm").click();
    shown(&mut h, "Search commands");
}
/// The status line's branch takes a click though a request starts between
/// the press and the release: its left's spinner must not move its id.
#[test]
fn the_status_lines_branch_takes_a_click_while_a_request_starts() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    let mut h = window(&p);
    frames(&mut h, loaded);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.branches.status_text().as_deref() == Some("main")
    });
    h.run_steps(2);
    let pos = h.get_by_label("main").rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    };
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    assert!(h.state().opened().ws.idle(), "idle at the press");
    h.event(button(true));
    h.step();
    h.state_mut().opened_mut().ws.load_branches();
    assert!(!h.state().opened().ws.idle(), "busy at the release");
    h.event(button(false));
    h.step();
    shown(&mut h, "Search commands");
}

/// Presses on the middle of `label`, changes the app by `change`, and
/// releases there.
fn click_across(h: &mut Harness<'static, App>, label: &str, change: impl FnOnce(&mut App)) {
    let pos = h.get_by_label(label).rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    h.event(button(true));
    h.step();
    change(h.state_mut());
    h.step();
    h.event(button(false));
    h.step();
}

/// #2195: the compare bar's buttons take a click though the diff comes, or
/// is asked for again, between the press and the release.
#[test]
fn the_compare_bars_buttons_take_a_click_as_the_diff_comes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    p.ok(&["feature", "edit", "p", "base", "--param", "x=30"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "View", "Compare with HEAD");
    frames(&mut h, compared);
    h.run_steps(2);
    // As it is while the diff is on its way (`false`), and once it came.
    let diff = |loaded: bool| {
        move |a: &mut App| {
            let c = a.opened_mut().ws.comparing.compare.as_mut().unwrap();
            c.loaded = loaded;
            c.commit = loaded.then(|| "0123456789abcdef".to_owned());
        }
    };
    diff(false)(h.state_mut());
    h.run_steps(2);
    click_across(&mut h, "Only working", diff(true));
    assert!(h.state().opened().ws.comparing.blink.alone, "Only working");
    click_across(&mut h, "Both", diff(false));
    assert!(!h.state().opened().ws.comparing.blink.alone, "Both");
    click_across(&mut h, "Stop comparing", diff(true));
    frames(&mut h, |a| a.opened().ws.comparing.compare.is_none());
}

/// #2195: the Check out dialog's Cancel takes a click though the check-out
/// starts or ends between the press and the release.
#[test]
fn the_check_out_dialogs_cancel_takes_a_click_as_it_starts_and_ends() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    let mut h = window(&p);
    frames(&mut h, loaded);
    for busy in [true, false] {
        let dialog = |busy: bool| {
            move |a: &mut App| {
                a.opened_mut().ws.branches.checkout = Some(ryucad_app::core::branches::Checkout {
                    branch: "arm".into(),
                    standing: "even".into(),
                    attached: Vec::new(),
                    expected: None,
                    busy,
                    refused: None,
                });
            }
        };
        dialog(!busy)(h.state_mut());
        h.run_steps(3);
        click_across(&mut h, "Cancel", dialog(busy));
        let open = h.state().opened().ws.branches.checkout.is_some();
        assert!(!open, "busy at the release: {busy}");
    }
}

#[test]
fn view_show_scrolls_to_every_part() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // More parts than the 1000-point window has rows (issue #209).
    let p = Project::new();
    let ids: Vec<String> = (0..80).map(|k| format!("p{k:02}")).collect();
    for id in &ids {
        p.ok(&["part", "create", id]);
    }
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.parts.len() == 80,
        _ => false,
    });
    h.step();
    // The tree lists the parts by the same names: the menu's rows are
    // the ones that weren't there before it opened.
    let in_tree = |h: &Harness<'static, App>, id: &str| -> Vec<egui::Rect> {
        h.query_all_by_label(id).map(|n| n.rect()).collect()
    };
    let (first, last) = (in_tree(&h, "p00"), in_tree(&h, "p79"));
    // The strip has the name of the list's first item, and so has one of
    // View's own commands.
    let whole = h.get_all_by_label("Whole project").count();
    menu(&mut h, "View", "Open");
    // The list opens over a frame or two.
    h.run_steps(5);
    assert_eq!(h.get_all_by_label("Whole project").count(), whole + 2);
    let in_menu = |h: &Harness<'static, App>, id: &str, tree: &[egui::Rect]| {
        h.query_all_by_label(id)
            .map(|n| n.rect())
            .find(|r| !tree.contains(r))
            .unwrap_or_else(|| panic!("{id} isn't in the menu"))
    };
    // View flows into columns here (#728): Show's submenu opens beside
    // its column, clear of the column's wider items, whose clicks would
    // otherwise take the rows over them (#974).
    let wide = h
        .query_all_by_label_contains("Compare with")
        .map(|n| n.rect().right())
        .fold(0.0_f32, f32::max);
    let rows = in_menu(&h, "p00", &first);
    assert!(wide > 0.0 && rows.left() >= wide, "{rows:?} over x {wide}");
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
    // The wheel over the list scrolls it until the last part shows.
    h.event(egui::Event::PointerMoved(
        in_menu(&h, "p00", &first).center(),
    ));
    for _ in 0..60 {
        if screen.contains_rect(in_menu(&h, "p79", &last)) {
            break;
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -3.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.step();
    }
    // The wheel scrolls smoothly: let the list come to rest before the
    // click, or it lands on whatever row has moved under it.
    let mut row = in_menu(&h, "p79", &last);
    for _ in 0..60 {
        h.step();
        let now = in_menu(&h, "p79", &last);
        if now == row {
            break;
        }
        row = now;
    }
    assert!(
        screen.contains_rect(row),
        "p79 never came into view: {row:?}"
    );
    click(&h, row.center());
    frames(&mut h, |a| {
        a.opened().ws.model.focus.as_deref() == Some("p79")
    });
}

#[test]
fn showing_a_part_frames_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // Two parts a metre apart (issue #211).
    let p = Project::new();
    for (part, at) in [("near", "0,0,0"), ("far", "1000,0,0")] {
        p.ok(&["part", "create", part]);
        p.ok(&[
            "feature", "add", part, "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=10", "--origin", at,
        ]);
    }
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.meshes.len() == 2,
        _ => false,
    });
    h.run_steps(2);
    let target = |h: &Harness<'static, App>| h.state().opened().view.nav.camera.target;
    // The project's model is both parts: the camera looks between them.
    let t = target(&h);
    assert!(t[0] > 0.1 && t[0] < 0.9, "{t:?}");
    // Shown as View > Open shows it (`view.focus` for this window), the
    // far part is framed: the camera turns to it, not left where it was.
    p.ok(&["focus", "far"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("far")
    });
    h.run_steps(4);
    let t = target(&h);
    assert!(t[0] > 0.99 && t[0] < 1.02, "{t:?}");
    // And back: the near one.
    p.ok(&["focus", "near"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("near")
    });
    h.run_steps(4);
    let t = target(&h);
    assert!(t[0] > -0.01 && t[0] < 0.02, "{t:?}");
}

/// #673: a part shown while it is empty is framed as its geometry comes
/// (a point, lines, then a body), not left on its first point; once the
/// person moves the camera it is theirs, and more geometry leaves it be.
#[test]
fn a_part_shown_empty_is_framed_as_its_first_geometry_comes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // Every corner of what the window draws is in view.
    let in_view = |h: &Harness<'static, App>, what: &str| {
        let o = h.state().opened();
        let (lo, hi) = ryucad_app::core::pick::Picker::new(&o.ws.model)
            .bounds()
            .unwrap();
        let centre = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let aspect = f64::from(o.view.rect.width() / o.view.rect.height());
        let pr = ryucad_app::core::nav::Projector::new(&o.view.nav.camera, aspect, centre, 0.2);
        for corner in 0..8 {
            let c = [0, 1, 2].map(|k| if corner >> k & 1 == 1 { hi[k] } else { lo[k] });
            let n = pr.ndc(c).unwrap_or([f64::INFINITY; 2]);
            assert!(
                n[0].abs() <= 1.0 && n[1].abs() <= 1.0,
                "{what}: {c:?} is out of view at {n:?}"
            );
        }
    };
    // Drawn out to `x` metres along x, and the window idle.
    let reaches = |x: f64| {
        move |a: &App| {
            let o = a.opened();
            o.ws.idle()
                && ryucad_app::core::pick::Picker::new(&o.ws.model)
                    .bounds()
                    .is_some_and(|(_, hi)| hi[0] > x)
        }
    };
    // An empty part shown: nothing to frame yet.
    p.ok(&["part", "create", "bracket"]);
    p.ok(&["focus", "bracket"]);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle()
            && o.ws.model.focus.as_deref() == Some("bracket")
            && ryucad_app::core::pick::Picker::new(&o.ws.model)
                .bounds()
                .is_none()
    });
    h.run_steps(2);
    // The agent builds it a step at a time: a fixed point at the origin...
    p.ok(&["feature", "add", "bracket", "sketch", "--id", "s"]);
    let ops = r#"[{"op": "add", "type": "point", "at": [0, 0]},
                  {"op": "add", "type": "fix", "a": "p1"}]"#;
    p.ok(&["sketch", "edit", "bracket", "s", ops]);
    frames(&mut h, reaches(-1.0));
    h.run_steps(4);
    // ...a line 200 mm long (off screen when the point alone was framed)...
    let ops = r#"[{"op": "add", "type": "point", "at": [200, 0]},
                  {"op": "add", "type": "line", "start": "p1", "end": "p2"}]"#;
    p.ok(&["sketch", "edit", "bracket", "s", ops]);
    frames(&mut h, reaches(0.19));
    h.run_steps(4);
    in_view(&h, "the first line");
    // ...the rest of the outline...
    let ops = r#"[{"op": "add", "type": "point", "at": [200, 80]},
                  {"op": "add", "type": "point", "at": [0, 80]},
                  {"op": "add", "type": "line", "start": "p2", "end": "p3"},
                  {"op": "add", "type": "line", "start": "p3", "end": "p4"},
                  {"op": "add", "type": "line", "start": "p4", "end": "p1"}]"#;
    p.ok(&["sketch", "edit", "bracket", "s", ops]);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle()
            && ryucad_app::core::pick::Picker::new(&o.ws.model)
                .bounds()
                .is_some_and(|(_, hi)| hi[1] > 0.079)
    });
    h.run_steps(4);
    in_view(&h, "the outline");
    // ...and its extrude: framed once more, a body at last.
    p.ok(&[
        "feature", "add", "bracket", "extrude", "--id", "e", "--sketch", "s", "--length", "30",
    ]);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.model.drawn().next().is_some()
    });
    h.run_steps(4);
    in_view(&h, "the extrude");
    // Another empty part, shown, and the person's drag before anything
    // comes: from then on the camera is theirs.
    p.ok(&["part", "create", "plate"]);
    p.ok(&["focus", "plate"]);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.model.focus.as_deref() == Some("plate")
    });
    h.run_steps(2);
    let c = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(c));
    h.event(egui::Event::PointerButton {
        pos: c,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    for i in 1..6 {
        h.event(egui::Event::PointerMoved(
            c + egui::vec2(10.0 * i as f32, 0.0),
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: c + egui::vec2(50.0, 0.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_steps(4);
    let theirs = h.state().opened().view.nav.camera.clone();
    p.ok(&[
        "feature", "add", "plate", "box", "--id", "b", "--param", "x=10", "--param", "y=10",
        "--param", "z=10", "--origin", "500,0,0",
    ]);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.model.drawn().next().is_some()
    });
    h.run_steps(4);
    assert_eq!(h.state().opened().view.nav.camera, theirs);
}

#[test]
fn the_palette_runs_a_command_and_goes_to_a_feature() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let edges = h.state().opened().view.edges;
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    shown(&mut h, "Search commands");
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.get_by_label("Search commands").type_text("edges");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| a.opened().view.edges != edges);
    assert!(h.state().opened().palette.is_none());
    assert_eq!(h.state().opened().recent_commands, ["view.edges"]);
    // `@` goes to a feature, choosing and framing it as the tree does.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    shown(&mut h, "Search commands");
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.get_by_label("Search commands").type_text("@boss");
    h.run_steps(2);
    h.get_by_label("p/boss (cylinder)");
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().view.chosen == Some(("p".to_owned(), "boss".to_owned()))
    });
    // Esc closes it, and Mod+K again too.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    shown(&mut h, "Search commands");
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| a.opened().palette.is_none());
    p.ok(&[
        "config",
        "set",
        "display.edges",
        if edges { "true" } else { "false" },
    ]);
}

#[test]
fn a_rebound_key_is_used_and_a_conflict_refused() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::core::keys::Chord;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Help", "Keyboard shortcuts");
    shown(&mut h, "Search shortcuts");
    h.get_by_label("Search shortcuts").click();
    h.run_steps(2);
    h.get_by_label("Search shortcuts").type_text("measure");
    h.run_steps(2);
    h.get_by_label("Keys of Measure").click();
    h.run_steps(2);
    // Mod+K is the palette's: refused, naming it, and nothing written.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    h.run_steps(2);
    h.get_by_label_contains("is already Command palette (palette.open)");
    assert_eq!(
        p.ok(&["config", "get", "ui.keys"])["value"],
        serde_json::json!({})
    );
    // G is free.
    h.key_press(egui::Key::G);
    frames(&mut h, |a| {
        a.opened().keymap.chords("measure.tool") == [Chord::key(egui::Key::G)]
    });
    assert_eq!(
        p.ok(&["config", "get", "ui.keys"])["value"],
        serde_json::json!({"measure.tool": ["G"]})
    );
    // And it is the key now.
    let over = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(over));
    h.step();
    h.key_press(egui::Key::G);
    frames(&mut h, |a| a.opened().ws.view.measure.on);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| !a.opened().ws.view.measure.on);
    // Every window test shares the preferences.
    h.get_by_label("Reset all").click();
    frames(&mut h, |a| {
        a.opened().keymap.chords("measure.tool") == [Chord::key(egui::Key::M)]
    });
}

/// #385: a chord with modifiers arrives as the modifiers' own key presses
/// first (egui reports `ControlLeft`, `ShiftLeft`), then its key: the
/// chord bound is the key with the modifiers held, and a chord another
/// command has is refused naming it, never written as `ControlLeft`.
#[test]
fn a_modified_chord_is_rebound_past_its_modifiers_own_keys() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::core::keys::Chord;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Help", "Keyboard shortcuts");
    shown(&mut h, "Search shortcuts");
    h.get_by_label("Search shortcuts").click();
    h.run_steps(2);
    h.get_by_label("Search shortcuts").type_text("measure");
    h.run_steps(2);
    h.get_by_label("Keys of Measure").click();
    h.run_steps(2);
    let press = |h: &mut Harness<'static, App>, key: egui::Key, modifiers: egui::Modifiers| {
        h.event(egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers,
        });
        h.step();
    };
    let ctrl = egui::Modifiers::CTRL | egui::Modifiers::COMMAND;
    let shift = ctrl | egui::Modifiers::SHIFT;
    // Ctrl+Z, Undo's: refused naming it, as a modifier's own key isn't a chord.
    press(&mut h, egui::Key::ControlLeft, ctrl);
    press(&mut h, egui::Key::Z, ctrl);
    h.run_steps(2);
    h.get_by_label_contains("is already Undo");
    // Ctrl+Shift+G: bound as Mod+Shift+G.
    press(&mut h, egui::Key::ControlLeft, ctrl);
    press(&mut h, egui::Key::ShiftLeft, shift);
    press(&mut h, egui::Key::G, shift);
    frames(&mut h, |a| {
        a.opened().keymap.chords("measure.tool") == [Chord::parse("Mod+Shift+G").unwrap()]
    });
    assert_eq!(
        p.ok(&["config", "get", "ui.keys"])["value"],
        serde_json::json!({"measure.tool": ["Mod+Shift+G"]})
    );
    // Every window test shares the preferences.
    h.get_by_label("Reset all").click();
    frames(&mut h, |a| {
        a.opened().keymap.chords("measure.tool") == [Chord::key(egui::Key::M)]
    });
}

/// #387: at 200 % the tree's filters and search and the Dependencies
/// tile's Add row stay inside their tiles, wrapping where they must.
#[test]
fn at_twice_the_scale_the_tree_and_dependencies_fit() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (_lib, url) = common::library();
    let p = Project::new().with_part();
    p.ok(&["deps", "add", &url]);
    p.ok(&["config", "set", "ui.scale", "2"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    show_tab(&mut h, "deps");
    frames(&mut h, |a| a.opened().ws.deps.row("fasteners").is_some());
    h.run_steps(4);
    let tile =
        |h: &Harness<'static, App>, id: &'static str| h.state().opened().focus.rect(id).unwrap();
    let inside = |h: &Harness<'static, App>, id: &'static str, label: &str| {
        let t = tile(h, id).expand(0.5);
        let nodes: Vec<_> = h.query_all_by_label(label).collect();
        assert!(!nodes.is_empty(), "no {label}");
        for n in nodes {
            assert!(
                t.contains_rect(n.rect()),
                "{label} {:?} outside {id} {t:?}",
                n.rect()
            );
        }
    };
    for label in ["Failing", "Changed", "Hidden", "Search tree"] {
        inside(&h, "tree", label);
    }
    // Down to the fields, and sideways to a row's last icon.
    for label in ["Git URL", "Folder in the repository", "Remove fasteners"] {
        h.get_by_label(label).scroll_to_me();
        h.run_steps(30);
        inside(&h, "deps", label);
    }
    p.ok(&["config", "set", "ui.scale", "1"]);
}

/// #508: at 200 % in a window of 974 × 690 pixels (487 × 345 points) the
/// People strip stays on the toolbar's row, cut short, and the tiles keep
/// the rest (before the fix the viewport had no height at all).
#[test]
fn at_twice_the_scale_a_small_window_keeps_its_tiles() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["config", "set", "ui.scale", "2"]);
    // Another participant, an agent, beside the window's own.
    p.ok(&["status", "modelling a long bracket with a long name"]);
    let root = p.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(487.0, 345.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    frames(&mut h, loaded);
    h.run_steps(4);
    let viewport = h.state().opened().focus.rect("viewport");
    p.ok(&["config", "set", "ui.scale", "1"]);
    let viewport = viewport.expect("the viewport is laid out");
    assert!(viewport.height() > 100.0, "{viewport:?}");
}

/// #389: each tab's close button names its tab for screen readers.
#[test]
fn tab_close_buttons_name_their_tabs() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.get_by_label("Close Tree");
    h.get_by_label("Close Activity");
    // The viewport's tab doesn't close, and no close button is unnamed.
    assert!(h.query_by_label("Close Viewport").is_none());
    assert_eq!(h.query_all_by_label("Close").count(), 0);
    // A tab closed by its button stays closed: the layout is saved (#409).
    h.get_by_label("Close History").click();
    h.run_steps(2);
    let saved = || p.ok(&["config", "get", "ui.layout"])["value"].to_string();
    let t = Instant::now();
    while !saved().contains("activity") || saved().contains("history") {
        h.step();
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "never saved: {}",
            saved()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// #729, #735: Zoom to fit frames a part's helix, not only its solids.
#[test]
fn zoom_to_fit_frames_paths_and_helices() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "feature", "add", "p", "helix", "--id", "h", "--axis", "z", "--radius", "60mm", "--pitch",
        "10mm", "--turns", "6",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.model.paths.len() == 1
    });
    {
        let o = h.state_mut().opened_mut();
        o.view.fit(&mut o.ws, None);
    }
    frames(&mut h, |a| !a.opened().view.nav.moving());
    h.step();
    let rect = h.state().opened().view.rect;
    let points = h.state().opened().ws.model.paths[&("p".to_owned(), "h".to_owned())]
        .points
        .clone();
    for q in points {
        let at = on_screen(&h, q);
        assert!(
            rect.expand(1.0).contains(at),
            "{q:?} drawn at {at:?}, outside the view {rect:?}"
        );
    }
}

/// #728, #734: the View menu fits in a short window, in columns, and
/// its last items are reached.
#[test]
fn the_view_menu_reaches_its_last_items() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    let mut h = sized(&p, 700.0);
    frames(&mut h, loaded);
    // Reset layout is among View's last items, below a 700-point window
    // in one column: `menu` asserts it is inside the window (#728).
    shell::close(&mut h.state_mut().opened_mut().tiles, "history");
    h.run_steps(2);
    assert!(!shell::is_open(&h.state().opened().tiles, "history"));
    menu(&mut h, "View", "Reset layout");
    frames(&mut h, |a| shell::is_open(&a.opened().tiles, "history"));
}

#[test]
fn tiles_close_reopen_and_the_layout_resets() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::core::layout;
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let open = |h: &Harness<'static, App>, id: &str| shell::is_open(&h.state().opened().tiles, id);
    assert!(open(&h, "history"));
    // View > Panels checks each tile; choosing an open one closes it.
    menu(&mut h, "View", "Panels");
    h.run_steps(2);
    h.get_all_by_role(egui::accesskit::Role::Menu)
        .last()
        .unwrap()
        .get_by_label("History")
        .click();
    frames(&mut h, |a| !shell::is_open(&a.opened().tiles, "history"));
    // The layout is saved, at most once a second.
    let saved = || p.ok(&["config", "get", "ui.layout"])["value"].clone();
    let t = std::time::Instant::now();
    while saved() == serde_json::json!({}) {
        h.step();
        assert!(t.elapsed() < Duration::from_secs(30), "never saved");
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!layout::read(&saved()).root.tiles().contains(&"history"));
    // Chosen again, it comes back at its place, showing.
    menu(&mut h, "View", "Panels");
    h.run_steps(2);
    h.get_all_by_role(egui::accesskit::Role::Menu)
        .last()
        .unwrap()
        .get_by_label("History")
        .click();
    frames(&mut h, |a| shell::is_open(&a.opened().tiles, "history"));
    // Reset layout: the default, and `{}` in the preferences.
    menu(&mut h, "View", "Reset layout");
    frames(&mut h, |a| {
        shell::node(&a.opened().tiles) == Some(layout::default())
    });
    let t = std::time::Instant::now();
    while saved() != serde_json::json!({}) {
        h.step();
        assert!(t.elapsed() < Duration::from_secs(30), "never reset");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// #1370: the Measures tile has a way in besides View > Panels, whose
/// list a short window may scroll: Tools > Measures opens it.
#[test]
fn tools_measures_opens_the_measures_tile() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    assert!(!shell::is_open(&h.state().opened().tiles, "measures"));
    menu(&mut h, "Tools", "Measures");
    frames(&mut h, |a| shell::is_open(&a.opened().tiles, "measures"));
}

/// View > Panels runs down to the window's bottom before it scrolls, at 1
/// and at 2 pixels a point (#1370: on a Retina Mac the list stopped 355 pt
/// short of a 965-pt window, hiding Equations to Assumptions). A row its
/// scroll area cuts off takes no click.
#[test]
fn view_panels_reaches_its_last_tile_unscrolled() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    for ppp in [1.0, 2.0] {
        let mut h = viewing_at(&p, egui::vec2(1900.0, 965.0), ppp);
        frames(&mut h, loaded);
        assert!(!shell::is_open(&h.state().opened().tiles, "assumptions"));
        menu(&mut h, "View", "Panels");
        let last = |h: &Harness<'static, App>| {
            h.query_all_by_role(egui::accesskit::Role::Menu)
                .last()
                .and_then(|m| m.query_by_label("Assumptions").map(|n| n.rect()))
        };
        for _ in 0..10 {
            h.step();
            if last(&h).is_some() {
                break;
            }
        }
        let row = last(&h).expect("View > Panels lists Assumptions");
        h.get_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .unwrap()
            .get_by_label("Assumptions")
            .click();
        h.run_steps(3);
        assert!(
            shell::is_open(&h.state().opened().tiles, "assumptions"),
            "at {ppp} pixels a point, View > Panels cut Assumptions off: its row {row:?}, the window {:?}",
            h.ctx.content_rect()
        );
        // Saved before the next window puts the default tiles back, or a
        // late save would open it with Assumptions already there.
        let saved = || p.ok(&["config", "get", "ui.layout"])["value"].to_string();
        let t = Instant::now();
        while !saved().contains("assumptions") {
            h.step();
            assert!(t.elapsed() < Duration::from_secs(30), "never saved");
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Clicks `item` in the context menu a right-click just opened.
fn context_item(h: &mut Harness<'static, App>, item: &str) {
    for _ in 0..10 {
        h.step();
        let open = h
            .query_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .is_some_and(|m| m.query_by_label(item).is_some());
        if open {
            break;
        }
    }
    h.get_all_by_role(egui::accesskit::Role::Menu)
        .last()
        .unwrap()
        .get_by_label(item)
        .click();
}

#[test]
fn context_menus_follow_what_was_right_clicked() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use egui_kittest::kittest::NodeT;
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // A feature's row frames what it made.
    let before = h.state().opened().view.nav.camera.clone();
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click_secondary();
    context_item(&mut h, "Zoom to fit");
    frames(&mut h, |a| a.opened().view.nav.camera != before);
    // A tile's tab closes it...
    h.get_by_role_and_label(egui::accesskit::Role::Button, "History")
        .click_secondary();
    context_item(&mut h, "Close");
    frames(&mut h, |a| !shell::is_open(&a.opened().tiles, "history"));
    // ...but not the viewport's.
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Viewport: p")
        .click_secondary();
    for _ in 0..10 {
        h.step();
    }
    let close = h
        .get_all_by_role(egui::accesskit::Role::Menu)
        .last()
        .unwrap()
        .get_by_label("Close")
        .accesskit_node()
        .is_disabled();
    assert!(close, "the viewport's tab can't be closed");
    h.key_press(egui::Key::Escape);
    h.step();
    // Every window test shares the preferences.
    menu(&mut h, "View", "Reset layout");
    frames(&mut h, |a| shell::is_open(&a.opened().tiles, "history"));
}

#[test]
fn the_tree_expands_and_collapses_all_and_below_a_row() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("base (box)");
    // The space under the rows collapses the whole tree...
    h.get_by_label("Space under the tree's rows")
        .click_secondary();
    context_item(&mut h, "Collapse all");
    h.run_steps(2);
    assert!(h.query_by_label("base (box)").is_none());
    assert!(h.query_by_label("boss (solid)").is_none());
    // ...and the Edit menu expands it again (the palette lists it too).
    menu(&mut h, "Edit", "Expand all");
    h.run_steps(2);
    h.get_by_label("base (box)");
    h.get_by_label("boss (cylinder)");
    // A row closes what is under it alone, and opens it again.
    h.get_by_label("boss (solid)").click_secondary();
    context_item(&mut h, "Collapse below");
    h.run_steps(2);
    assert!(h.query_by_label("boss (cylinder)").is_none());
    h.get_by_label("base (box)");
    h.get_by_label("boss (solid)").click_secondary();
    context_item(&mut h, "Expand below");
    h.run_steps(2);
    h.get_by_label("boss (cylinder)");
    // A small project loads whole, so nothing was left closed.
    assert!(h.state().opened().view.tree_note.is_none());
}

#[test]
fn a_part_or_instance_row_opens_its_part_as_view_show_does() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let focus = |a: &App| a.opened().ws.model.focus.clone();
    // An instance's row opens the part it places.
    h.get_by_label("b1 (bolt @ working, fixed)")
        .click_secondary();
    context_item(&mut h, "Open");
    frames(&mut h, |a| focus(a).as_deref() == Some("bolt"));
    // A solid's visibility is Hide and Unhide; opening is a part's.
    h.get_all_by_label("shank (solid)")
        .next()
        .unwrap()
        .click_secondary();
    for _ in 0..10 {
        h.step();
    }
    let solid = h
        .get_all_by_role(egui::accesskit::Role::Menu)
        .last()
        .unwrap();
    assert!(solid.query_by_label("Hide").is_some());
    assert!(solid.query_by_label("Open").is_none());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    // A part's row opens that part.
    h.get_by(|n| {
        n.label()
            .is_some_and(|l| l.starts_with("frame") && l.ends_with("(assembly)"))
    })
    .click_secondary();
    context_item(&mut h, "Open");
    frames(&mut h, |a| focus(a).as_deref() == Some("frame"));
}

/// Right-clicks the view at `pos`, and waits for its menu.
fn right_click(h: &mut Harness<'static, App>, pos: egui::Pos2) {
    h.event(egui::Event::PointerMoved(pos));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    for _ in 0..10 {
        h.step();
        if h.query_all_by_role(egui::accesskit::Role::Menu).count() > 0 {
            // It is sized on one frame and drawn on the next.
            h.run_steps(2);
            return;
        }
    }
    panic!("no menu opened");
}

/// What is right-clicked on the model opens, hides, isolates, and is
/// looked at squarely, as its row and the keys do.
#[test]
fn the_models_menu_opens_hides_isolates_and_looks_normal() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let offers = |h: &Harness<'static, App>, item: &str| {
        h.get_all_by_role(egui::accesskit::Role::Menu)
            .last()
            .unwrap()
            .query_by_label(item)
            .is_some()
    };
    // Hide takes the occurrence, as Tab over it does.
    let at = over_body(&mut h, "b2/shank");
    right_click(&mut h, at);
    context_item(&mut h, "Hide");
    frames(&mut h, |a| hidden(a) == ["frame/b2"]);
    // The view's background brings it back.
    let empty = h.state().opened().view.rect.left_top() + egui::vec2(12.0, 12.0);
    right_click(&mut h, empty);
    for item in ["Open", "Hide", "Isolate", "Normal to N"] {
        assert!(!offers(&h, item), "{item} needs something under it");
    }
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.state_mut()
        .opened_mut()
        .ws
        .set_visibility(Vec::new(), Vec::new(), Vec::new(), true);
    frames(&mut h, |a| hidden(a).is_empty());
    // Isolate hides every other occurrence.
    let at = over_body(&mut h, "b2/shank");
    right_click(&mut h, at);
    context_item(&mut h, "Isolate");
    frames(&mut h, |a| hidden(a) == ["frame/b1"]);
    // Normal to looks square to the face clicked, with nothing selected:
    // a bolt's cap or, along its axis, its shank.
    let at = over_body(&mut h, "b2/shank");
    right_click(&mut h, at);
    // (The menu names the key beside it.)
    context_item(&mut h, "Normal to N");
    frames(&mut h, |a| {
        let (_, _, forward) = a.opened().view.nav.camera.basis();
        forward[2].abs() > 0.9999
    });
    // Open shows the part the occurrence places, alone.
    let at = over_body(&mut h, "b2/shank");
    right_click(&mut h, at);
    context_item(&mut h, "Open");
    frames(&mut h, |a| {
        a.opened().ws.model.shown() == ["bolt"] && a.opened().ws.idle()
    });
    // It is open already: its own faces don't offer to open it.
    let at = over_body(&mut h, "shank");
    right_click(&mut h, at);
    assert!(offers(&h, "Hide") && !offers(&h, "Open"));
}

/// Presses or lets go of the primary button at `pos`.
fn press(h: &Harness<'static, App>, pos: egui::Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
}

/// Drags from `from` to `to` in `steps` moves, a frame each.
fn drag(h: &mut Harness<'static, App>, from: egui::Pos2, to: egui::Pos2, steps: u32) {
    h.event(egui::Event::PointerMoved(from));
    h.step();
    press(h, from, true);
    h.step();
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        h.event(egui::Event::PointerMoved(from + (to - from) * t));
        h.step();
    }
    press(h, to, false);
    h.step();
}

#[test]
fn a_section_plane_is_dragged_by_its_arrow_and_written_once() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // An agent cuts the human's window: the box is 5 mm tall.
    p.ok(&["section", "xy", "--offset", "3"]);
    frames(&mut h, |a| a.opened().ws.view.sections.planes.len() == 1);
    menu(&mut h, "View", "Section view");
    shown(&mut h, "Plane 1");
    assert!(h.state().opened().ws.view.sections.handles);
    // The arrow runs up from the plane's origin: drag it up half its
    // length on screen.
    let (base, tip) = {
        let o = h.state_mut().opened_mut();
        let length = o.view.handle_length(&o.ws);
        let plane = o.ws.view.sections.planes[0];
        let tip = [0, 1, 2].map(|k| plane.origin_m[k] + plane.normal[k] * length);
        (plane.origin_m, tip)
    };
    let (b, t) = (on_screen(&h, base), on_screen(&h, tip));
    assert!(
        b.y - t.y > 10.0,
        "the arrow points up the screen: {b:?} {t:?}"
    );
    let from = b + (t - b) * 0.7;
    drag(&mut h, from, from + (t - b) * 0.5, 6);
    // Written once let go: the session's plane is higher.
    let t0 = Instant::now();
    loop {
        let z = p.ok(&["section"])["sections"][0]["origin_m"][2]
            .as_f64()
            .unwrap();
        if z > 0.0031 {
            assert!(h.state().opened().ws.view.sections.dragging.is_none());
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "never written: {z}");
        h.step();
    }
    // Remove all takes the planes away for the session too.
    h.get_by_label("Remove all").click();
    let t0 = Instant::now();
    while p.ok(&["section"])["sections"] != serde_json::json!([]) {
        assert!(t0.elapsed() < Duration::from_secs(30), "never removed");
        h.step();
    }
}

/// A number typed in Preferences is saved once its field is left, the
/// dialog closed under it included, and no number on the way to it is.
#[test]
fn a_number_typed_in_preferences_is_saved_when_it_is_left() {
    use egui::accesskit::Role;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let key = "display.mesh_cache_mib";
    let saved = || p.ok(&["config", "get", key])["value"].clone();
    let before = saved();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    for (text, close) in [("777", false), ("888", true)] {
        let was = saved();
        h.state_mut().opened_mut().dialogs.preferences = true;
        frames(&mut h, |a| {
            a.opened().ws.idle() && !a.opened().ws.session.settings.all.is_empty()
        });
        h.run_steps(20);
        h.get_by_role_and_label(Role::SpinButton, "Mesh cache (MiB)")
            .click();
        h.run_steps(3);
        for c in text.chars() {
            h.event(egui::Event::Text(c.to_string()));
            h.run_steps(2);
            frames(&mut h, |a| a.opened().ws.idle());
        }
        assert_eq!(saved(), was, "saved while typed");
        if close {
            h.state_mut().opened_mut().dialogs.preferences = false;
        } else {
            h.key_press(egui::Key::Enter);
        }
        let want: i64 = text.parse().unwrap();
        frames(&mut h, |a| {
            let now = a.opened().ws.session.settings.get(key).cloned();
            a.opened().ws.idle() && now == Some(serde_json::json!(want))
        });
        assert_eq!(saved(), want);
    }
    p.ok(&["config", "set", key, &before.to_string()]);
}

/// ryucad 59.C: planes are chosen, flipped and removed by their rows, and
/// the chosen one's offset is typed below; all of it in View too, since a
/// section changes only what this window shows.
#[test]
fn section_planes_are_worked_from_their_rows_in_view_too() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    menu(&mut h, "View", "Section view");
    shown(&mut h, "No section planes: the model is drawn whole.");
    for (k, name) in ["XY", "YZ"].into_iter().enumerate() {
        shown(&mut h, name);
        h.get_all_by_label(name).last().unwrap().click();
        frames(&mut h, |a| {
            let ws = &a.opened().ws;
            ws.idle() && ws.view.sections.planes.len() == k + 1
        });
    }
    let planes = |h: &Harness<'static, App>| h.state().opened().ws.view.sections.planes.clone();
    // The second is chosen; its row chooses the first.
    shown(&mut h, "Plane 1");
    h.get_by_label("Plane 1").click();
    shown(&mut h, "plane 1 offset");
    // Typed: the first moves and the second doesn't.
    let second = planes(&h)[1];
    h.get_by_label("plane 1 offset").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("2.5".into()));
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && (ws.view.sections.planes[0].offset() - 0.0025).abs() < 1e-9
    });
    assert_eq!(planes(&h)[1], second);
    // Typed, and the tile closed before the field was left: written too, as
    // the session's other clients see it.
    h.get_by_label("plane 1 offset").click();
    h.run_steps(3);
    for c in ["3", ".", "5"] {
        h.event(egui::Event::Text(c.into()));
        h.run_steps(2);
    }
    assert!((planes(&h)[0].offset() - 0.0035).abs() < 1e-9, "not moved");
    let written = |p: &Project| {
        let at = &human(p)["sections"][0]["origin_m"][2];
        at.as_f64().expect("a plane")
    };
    assert!((written(&p) - 0.0025).abs() < 1e-9, "written while typed");
    ryucad_app::ui::shell::close(&mut h.state_mut().opened_mut().tiles, "section");
    frames(&mut h, |a| a.opened().ws.idle());
    h.run_steps(4);
    frames(&mut h, |a| a.opened().ws.idle());
    assert!((written(&p) - 0.0035).abs() < 1e-9, "{}", written(&p));
    menu(&mut h, "View", "Section view");
    shown(&mut h, "Flip plane 1");
    // Flipped from its row: the same plane, cutting the other side away.
    let up = planes(&h)[0].normal[2];
    h.get_by_label("Flip plane 1").click();
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.view.sections.planes[0].normal[2] * up < 0.0
    });
    h.get_by_label("Remove plane 1").click();
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.view.sections.planes.len() == 1
    });
    assert_eq!(planes(&h)[0], second);
}

/// A section plane's angle is what was typed, though the plane gives it
/// back a little off (`30.5` came out as 30); Esc puts the plane back.
#[test]
fn a_section_planes_angle_is_what_was_typed() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    menu(&mut h, "View", "Section view");
    shown(&mut h, "YZ");
    h.get_all_by_label("YZ").last().unwrap().click();
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.view.sections.planes.len() == 1
    });
    shown(&mut h, "plane 1 azimuth");
    for (key, want) in [(egui::Key::Enter, 30.5), (egui::Key::Escape, 30.5)] {
        h.get_by_label("plane 1 azimuth").click();
        h.run_steps(3);
        let text = if key == egui::Key::Enter {
            "30.5"
        } else {
            "60"
        };
        for c in text.chars() {
            h.event(egui::Event::Text(c.to_string()));
            h.run_steps(2);
        }
        h.key_press(key);
        h.run_steps(4);
        frames(&mut h, |a| a.opened().ws.idle());
        let az = h.state().opened().ws.view.sections.planes[0].angles().0;
        assert!((az - want).abs() < 1e-9, "{key:?}: {az}");
    }
}

/// The window's own participant, as the session reports it.
fn human(p: &Project) -> serde_json::Value {
    p.ok(&["participants"])["participants"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "human")
        .cloned()
        .unwrap_or_default()
}

#[test]
fn a_named_view_restores_its_planes_and_explode_and_save_keeps_them() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    p.ok(&[
        "explode",
        "save",
        "frame",
        "apart",
        "--steps",
        r#"[{"instances": ["b2"], "translate": [0, 0, 30]}]"#,
    ]);
    // An agent cuts three ways, explodes half way and saves it all.
    p.ok(&["camera", "--view", "iso", "--part", "frame"]);
    p.ok(&["section", "xy"]);
    p.ok(&["section", "yz", "--add"]);
    p.ok(&["section", "zx", "--add"]);
    p.ok(&[
        "explode",
        "show",
        "apart",
        "--part",
        "frame",
        "--fraction",
        "0.5",
    ]);
    p.ok(&["view", "save", "frame", "cutaway"]);
    p.ok(&["section", "--off"]);
    p.ok(&["explode", "show", "--off"]);
    let mut h = window(&p);
    both_bolts(&mut h);
    frames(&mut h, |a| {
        a.opened().ws.view.views.camera("cutaway").is_some()
    });
    // Restored by the window: its participant has the planes and explode.
    {
        let o = h.state_mut().opened_mut();
        o.view.restore_view(&mut o.ws, "cutaway");
    }
    let t0 = Instant::now();
    loop {
        let me = human(&p);
        if me["sections"].as_array().is_some_and(|s| s.len() == 3) {
            assert_eq!(me["explode"]["explode"], "apart", "{me}");
            assert_eq!(me["explode"]["fraction"], 0.5, "{me}");
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(30),
            "never restored: {me}"
        );
        h.step();
    }
    frames(&mut h, |a| a.opened().ws.view.sections.planes.len() == 3);
    // Save view… from the window keeps them, with its camera exactly.
    turned(&mut h);
    h.run_steps(2);
    let c = h.state().opened().view.nav.camera.clone();
    h.state_mut().opened_mut().ws.save_view("kept", &c);
    frames(&mut h, |a| {
        a.opened().ws.view.views.camera("kept").is_some()
    });
    let saved = p.ok(&["view", "list", "frame"]);
    let kept = saved["views"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["view"] == "kept")
        .cloned()
        .unwrap();
    assert_eq!(kept["camera"]["eye"], serde_json::json!(c.eye), "{kept}");
    assert_eq!(kept["sections"].as_array().map(Vec::len), Some(3), "{kept}");
    assert_eq!(kept["explode"]["fraction"], 0.5, "{kept}");
}

#[test]
fn an_explode_is_chosen_and_played_from_its_tile() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    p.ok(&[
        "explode",
        "save",
        "frame",
        "apart",
        "--steps",
        r#"[{"instances": ["b2"], "translate": [0, 0, 30]}]"#,
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    let b2 = ("frame".to_owned(), "b2/shank".to_owned());
    let z = |h: &Harness<'static, App>| h.state().opened().ws.model.pose(&b2).origin[2];
    let before = z(&h);
    menu(&mut h, "View", "Exploded view");
    frames(&mut h, |a| a.opened().ws.assembly.explodes.list.len() == 1);
    shown(&mut h, "apart");
    h.get_by_label("apart").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .model
            .pose(&("frame".into(), "b2/shank".into()))
            .origin[2]
            > before + 0.029
    });
    // The slider plays it back: dragged towards its start, the bolt comes
    // down with it, and the fraction is written when let go.
    shown(&mut h, "explode fraction");
    let r = h.get_by_label("explode fraction").rect();
    let from = egui::pos2(r.max.x - 2.0, r.center().y);
    drag(
        &mut h,
        from,
        egui::pos2(r.min.x + r.width() * 0.4, r.center().y),
        8,
    );
    let lifted = z(&h) - before;
    assert!(
        lifted > 0.001 && lifted < 0.029,
        "part of the way: {lifted}"
    );
    let t0 = Instant::now();
    loop {
        let f = p.ok(&["participants"])["participants"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["kind"] == "human")
            .map(|x| x["explode"]["fraction"].as_f64().unwrap_or(1.0))
            .unwrap();
        if f < 1.0 {
            assert!((f * 0.03 - lifted).abs() < 1e-6, "{f} {lifted}");
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(30), "never written");
        h.step();
    }
    // Collapse: the bolt back where its assembly puts it.
    h.get_by_label("Collapse").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .model
            .pose(&("frame".into(), "b2/shank".into()))
            .origin[2]
            == before
    });
}

/// The panel over `frame`'s explode `apart`: two steps, the first naming
/// `gone` too, which `frame` doesn't place.
fn exploded_bolts(p: &Project) {
    p.ok(&[
        "explode",
        "save",
        "frame",
        "apart",
        "--steps",
        r#"[{"instances": ["b2", "gone"], "translate": [0, 0, 30]},
            {"instances": ["b1", "b2"], "translate": [0, "-5 mm", 0]}]"#,
    ]);
}

/// What the panels light up, and whether the last frames changed it.
fn lit(h: &Harness<'static, App>) -> Vec<String> {
    let ws = &h.state().opened().ws;
    ws.model.lit.iter().map(|(r, _)| r.clone()).collect()
}

/// Every control's name in the window now.
fn named(h: &Harness<'static, App>, label: &str) -> bool {
    h.query_by_label(label).is_some()
}

/// ryucad 59.C: a step's row says what it moves in short, lights up
/// exactly that, marks what its assembly no longer places, and is taken
/// out by its own button.
#[test]
fn a_step_lights_what_it_moves_and_is_taken_out_from_its_row() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    exploded_bolts(&p);
    let mut h = window(&p);
    both_bolts(&mut h);
    menu(&mut h, "View", "Exploded view");
    frames(&mut h, |a| a.opened().ws.assembly.explodes.list.len() == 1);
    shown(&mut h, "apart");
    h.get_by_label("apart").click();
    shown_soon(&mut h, "1, b2, gone, 1, Z +30");
    h.get_by_label("1, b2, gone, 1, Z +30").hover();
    h.run_steps(3);
    assert_eq!(lit(&h), ["frame/b2"]);
    h.get_by_label("2, b1, b2, 2, Y −5").hover();
    h.run_steps(3);
    assert_eq!(lit(&h), ["frame/b1", "frame/b2"]);
    h.get_by_label("Remove step 1").click();
    frames(&mut h, |a| {
        let x = &a.opened().ws.assembly.explodes;
        a.opened().ws.idle() && x.list[0].resolved.len() == 1
    });
    shown(&mut h, "1, b1, b2, 2, Y −5");
    let left = &h.state().opened().ws.assembly.explodes.list[0];
    assert!(left.warnings.is_empty(), "{:?}", left.warnings);
    let away = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(away));
    h.run_steps(2);
    assert!(lit(&h).is_empty());
}

/// ryucad 59.C: in View the Explode tile plays and lights, and has no
/// control that edits, not a greyed one; Direct edit has them all.
#[test]
fn the_explode_tile_edits_only_where_the_mode_allows() {
    use egui_kittest::kittest::NodeT;
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    exploded_bolts(&p);
    let mut h = viewing(&p);
    both_bolts(&mut h);
    menu(&mut h, "View", "Exploded view");
    frames(&mut h, |a| a.opened().ws.assembly.explodes.list.len() == 1);
    shown(&mut h, "apart");
    const EDITS: [&str; 2] = ["Add step from selection", "new explode's name"];
    for e in EDITS {
        assert!(!named(&h, e), "{e} in View");
    }
    h.get_by_label("apart").click();
    shown_soon(&mut h, "Collapse");
    assert!(!named(&h, "Remove step 1") && !named(&h, EDITS[0]));
    h.get_by_label("2, b1, b2, 2, Y −5").hover();
    h.run_steps(3);
    assert_eq!(lit(&h).len(), 2, "View lights parts too");
    for mode in [Mode::Annotate, Mode::Edit] {
        h.state_mut().opened_mut().ws.set_mode(mode);
        frames(&mut h, |a| a.opened().ws.session.mode == mode);
        shown(&mut h, "Remove step 2");
        // Allowed, but nothing is selected.
        let add =
            |h: &Harness<'static, App>| h.get_by_label(EDITS[0]).accesskit_node().is_disabled();
        assert!(add(&h), "{mode:?}");
    }
    // A bolt selected, it can be pressed, and Cancel takes it back.
    (h.state_mut().opened_mut().ws)
        .select(vec!["frame/b1".into()], ryucad::live::SelectMode::Replace);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.myself().is_some_and(|m| m.selection.len() == 1)
    });
    h.run_steps(2);
    h.get_by_label(EDITS[0]).click();
    shown(&mut h, "Cancel step");
    h.get_by_label("Cancel step").click();
    shown(&mut h, EDITS[0]);
}

/// #1027: the Motion list follows the shown part: an assembly's motions,
/// then, a plain part shown, none, never the assembly it listed last.
#[test]
fn the_motion_list_follows_the_shown_part() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    p.ok(&[
        "motion",
        "save",
        "frame",
        "slam",
        "--steps",
        "11",
        "--drives",
        r#"[{"instances": ["b2"], "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"}}]"#,
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    menu(&mut h, "View", "Motion");
    frames(&mut h, |a| a.opened().ws.assembly.motions.list.len() == 1);
    shown(&mut h, "slam");
    p.ok(&["focus", "bolt"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("bolt")
    });
    shown(
        &mut h,
        "Open an assembly to play its motions (View > Open).",
    );
    assert!(!named(&h, "slam"));
    p.ok(&["focus", "frame"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("frame")
    });
    shown(&mut h, "slam");
}

#[test]
fn the_status_line_says_a_motion_plays_and_stops_it() {
    // #1515: a motion an agent left playing is named in the status line,
    // with Stop, whether or not the Motion tile is open.
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    p.ok(&[
        "motion",
        "save",
        "frame",
        "slam",
        "--steps",
        "11",
        "--drives",
        r#"[{"instances": ["b2"], "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"}}]"#,
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    assert!(h.query_by_label("Playing slam").is_none());
    p.ok(&["motion", "show", "slam", "--part", "frame", "--play"]);
    frames(&mut h, |a| a.opened().ws.assembly.motions.playing());
    h.run_steps(2);
    h.get_by_label("Playing slam");
    h.get_by_label("Stop").click();
    frames(&mut h, |a| !a.opened().ws.assembly.motions.playing());
    h.run_steps(2);
    assert!(h.query_by_label("Playing slam").is_none());
    // It stays shown where it stopped.
    assert!(h.state().opened().ws.assembly.motions.shown.is_some());
}

#[test]
fn the_motion_tile_scrubs_plays_sweeps_and_shows_a_collision() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    p.ok(&[
        "motion",
        "save",
        "frame",
        "slam",
        "--steps",
        "11",
        "--drives",
        r#"[{"instances": ["b2"], "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"}}]"#,
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    let b2 = ("frame".to_owned(), "b2/shank".to_owned());
    let x = |h: &Harness<'static, App>| h.state().opened().ws.model.pose(&b2).origin[0];
    let rest = x(&h);
    menu(&mut h, "View", "Motion");
    frames(&mut h, |a| a.opened().ws.assembly.motions.list.len() == 1);
    shown(&mut h, "slam");
    h.get_by_label("slam").click();
    frames(&mut h, |a| a.opened().ws.assembly.motions.frames_current());
    // Dragged to its end, b2 is drawn 40 mm along -x; written when let go.
    shown(&mut h, "motion fraction");
    let r = h.get_by_label("motion fraction").rect();
    drag(
        &mut h,
        egui::pos2(r.min.x + 2.0, r.center().y),
        egui::pos2(r.max.x + 10.0, r.center().y),
        8,
    );
    frames(&mut h, |a| {
        (a.opened()
            .ws
            .model
            .pose(&("frame".into(), "b2/shank".into()))
            .origin[0]
            - (rest - 0.04))
            .abs()
            < 1e-9
    });
    // The session has it too: said later, it would stop a play begun.
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && (ws.assembly.motions.shown.as_ref()).is_some_and(|s| s.fraction == 1.0)
    });
    // Play, then Pause (the button says Pause from the next frame).
    shown(&mut h, "Play");
    h.get_by_label("Play").click();
    frames(&mut h, |a| a.opened().ws.assembly.motions.playing());
    shown(&mut h, "Pause");
    h.get_by_label("Pause").click();
    frames(&mut h, |a| !a.opened().ws.assembly.motions.playing());
    // Sweep lists the shanks' collision; Show jumps to the contact.
    shown(&mut h, "Sweep");
    h.get_by_label("Sweep").click();
    frames(&mut h, |a| {
        a.opened().ws.idle()
            && a.opened()
                .ws
                .assembly
                .motions
                .sweep
                .as_ref()
                .is_some_and(|w| w.loaded)
    });
    shown(&mut h, "Show b1/shank and b2/shank colliding");
    h.get_by_label("Show b1/shank and b2/shank colliding")
        .click();
    frames(&mut h, |a| a.opened().ws.idle());
    let f = h
        .state()
        .opened()
        .ws
        .assembly
        .motions
        .fraction(Instant::now())
        .unwrap();
    assert!((f - 0.85).abs() < 0.02, "{f}");
    assert!(x(&h) < rest - 0.03, "drawn at the contact");
}

/// ryucad 59.C: a drive's range is fields where the mode lets it be saved
/// and the file's own text in View, where what was typed waits; its Now
/// follows the slider; and a collision lights its two parts and no more.
#[test]
fn a_motion_s_ranges_are_fields_only_where_they_can_be_saved() {
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    p.ok(&[
        "motion",
        "save",
        "frame",
        "slam",
        "--steps",
        "11",
        "--drives",
        r#"[{"instances": ["b2"], "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"}}]"#,
    ]);
    let mut h = window(&p);
    both_bolts(&mut h);
    menu(&mut h, "View", "Motion");
    frames(&mut h, |a| a.opened().ws.assembly.motions.list.len() == 1);
    shown(&mut h, "slam");
    h.get_by_label("slam").click();
    frames(&mut h, |a| a.opened().ws.assembly.motions.frames_current());
    const TO: &str = "drive 1 translate to";
    shown(&mut h, TO);
    h.get_by_label(TO).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("55 mm".into()));
    h.run_steps(2);
    let typed = |h: &Harness<'static, App>| {
        let e = h.state().opened().ws.assembly.motions.editing.clone();
        e.map(|e| e.ranges[0].to.clone())
    };
    assert_eq!(typed(&h).as_deref(), Some("55 mm"));
    h.state_mut().opened_mut().ws.set_mode(Mode::View);
    frames(&mut h, |a| a.opened().ws.session.mode == Mode::View);
    shown(&mut h, "b2, translate, 0 mm, 40 mm, 0 mm");
    assert!(!named(&h, TO) && !named(&h, "Save motion") && !named(&h, "motion steps"));
    // Its value now is the slider's.
    h.state_mut().opened_mut().ws.jump_motion(1.0);
    shown(&mut h, "b2, translate, 0 mm, 40 mm, 40 mm");
    // Sweep is a read: View has it.
    h.get_by_label("Sweep").click();
    frames(&mut h, |a| {
        let w = a.opened().ws.assembly.motions.sweep.as_ref();
        a.opened().ws.idle() && w.is_some_and(|w| w.loaded)
    });
    shown(&mut h, "Sweep again");
    let row = {
        let w = h
            .state()
            .opened()
            .ws
            .assembly
            .motions
            .sweep
            .clone()
            .unwrap();
        assert_eq!(w.pairs.len(), 1);
        format!("b1/shank and b2/shank, {:.1}%", w.pairs[0].t * 100.0)
    };
    h.get_by_label(&row).hover();
    h.run_steps(3);
    assert_eq!(lit(&h), ["frame/b1/shank", "frame/b2/shank"]);
    h.state_mut().opened_mut().ws.set_mode(Mode::Edit);
    frames(&mut h, |a| a.opened().ws.session.mode == Mode::Edit);
    shown(&mut h, TO);
    assert_eq!(
        typed(&h).as_deref(),
        Some("55 mm"),
        "typed text is still there"
    );
    // An agent gives it a second drive, and takes it away once a range is
    // typed for it (#2533): what was typed goes, and saving is safe.
    let drives = |more: &str| {
        let own = r#"{"instances": ["b2"], "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"}}"#;
        let drives = format!("[{own}{more}]");
        let args = ["motion", "save", "frame", "slam", "--steps", "11"];
        p.ok(&[&args[..], &["--drives", &drives]].concat());
    };
    const SECOND: &str = "drive 2 translate to";
    drives(
        r#", {"instances": ["b1"], "translate": {"direction": "z", "from": "0 mm", "to": "10 mm"}}"#,
    );
    frames(&mut h, |a| {
        let m = &a.opened().ws.assembly.motions;
        m.editing.as_ref().is_some_and(|e| e.ranges.len() == 2)
    });
    // Room for both drives' rows in the bottom tile.
    h.set_size(egui::vec2(1280.0, 1600.0));
    shown(&mut h, SECOND);
    assert_eq!(typed(&h).as_deref(), Some("40 mm"), "another set of drives");
    h.get_by_label(SECOND).click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("20 mm".into()));
    h.run_steps(2);
    let e = h.state().opened().ws.assembly.motions.editing.clone();
    assert_eq!(e.unwrap().ranges[1].to, "20 mm");
    drives("");
    frames(&mut h, |a| {
        let m = &a.opened().ws.assembly.motions;
        a.opened().ws.idle() && m.list[0].drives.as_array().unwrap().len() == 1
    });
    h.run_steps(2);
    assert!(!named(&h, SECOND) && named(&h, TO));
    h.get_by_label("Save motion").click();
    frames(&mut h, |a| a.opened().ws.idle());
    let e = h.state().opened().ws.assembly.motions.editing.clone();
    assert_eq!(e.map(|e| e.ranges.len()), Some(1));
}

#[test]
fn a_mates_limits_show_in_the_property_panel() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = common::mated();
    let mut h = window(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle()
            && a.opened()
                .ws
                .part("frame")
                .is_some_and(|f| f.feature("m1").is_some())
    });
    h.state_mut()
        .opened_mut()
        .ws
        .open_form(Some(("frame".into(), "m1".into())));
    show_tab(&mut h, "properties");
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    shown(&mut h, "angle min (empty: none)");
    shown(&mut h, "angle max (empty: none)");
    assert!(
        h.query_by_label("distance min (empty: none)").is_none(),
        "a revolute slides not"
    );
}

#[test]
fn a_failure_opens_its_card_from_the_status_line_and_show_selects() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // A setting the daemon refuses: a failure of the window's own.
    h.state_mut()
        .opened_mut()
        .ws
        .set_config("ui.theme", serde_json::json!("purple"));
    frames(&mut h, |a| !a.opened().ws.errors.is_empty());
    h.step();
    // Its toast, and its title in the status line, which opens the card.
    h.get_by_label("Details");
    h.state_mut().opened_mut().ws.toasts = Default::default();
    h.step();
    h.get_by_label("Invalid setting").click();
    h.run_steps(2);
    h.get_by_label("Copy details");
    h.get_all_by_label("Close").last().unwrap().click();
    h.run_steps(2);
    assert!(h.state().opened().ws.card.is_none());
    // A card naming an entity: Show selects it.
    let faces = p.ok(&["inspect", "p", "boss"])["bodies"][0]["faces"].clone();
    let top = format!("p/boss/{}", faces[0]["name"].as_str().unwrap());
    let e = ryucad::error::Error::new(ryucad::error::Code::BlendFailed, "too large").with(
        "entities",
        serde_json::json!([{"reference": top, "kind": "face"}]),
    );
    let ws = &mut h.state_mut().opened_mut().ws;
    ws.errors.push(e);
    ws.card = Some(ws.errors.len() - 1);
    h.run_steps(2);
    h.get_by_label(&top);
    h.get_by_label("Show").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|me| me.selection.contains(&top))
    });
}

#[test]
fn an_agents_toast_shows_what_it_edited() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=4"]);
    frames(&mut h, |a| !a.opened().ws.toasts.shown().is_empty());
    h.step();
    h.get_by_label("edited boss in p");
    h.get_all_by_label("Show").next().unwrap().click();
    h.run_steps(2);
    let o = h.state().opened();
    assert_eq!(o.view.chosen, Some(("p".to_owned(), "boss".to_owned())));
    // Show closed it.
    assert!(o.ws.toasts.shown().is_empty());
}

#[test]
fn tiles_are_disabled_while_the_daemon_is_lost() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    show_tab(&mut h, "activity");
    assert!(!h.get_by_label("Who").accesskit_node().is_disabled());
    p.ok(&["daemon", "stop"]);
    frames(&mut h, |a| a.opened().ws.lost);
    h.step();
    h.get_by_label("Lost the daemon");
    assert!(h.get_by_label("Who").accesskit_node().is_disabled());
    h.get_by_label("Retry now").click();
    frames(&mut h, |a| !a.opened().ws.lost);
    h.step();
    assert!(!h.get_by_label("Who").accesskit_node().is_disabled());
}

/// The feedback states drawn to `target/feedback/*.png`, for the PR to
/// compare with `design/app/png/feedback` and `progress` by eye (not
/// asserted: the feed's times and the model move).
#[test]
#[ignore]
fn feedback_pictures() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=4"]);
    frames(&mut h, |a| !a.opened().ws.toasts.shown().is_empty());
    h.state_mut()
        .opened_mut()
        .ws
        .set_config("ui.theme", serde_json::json!("purple"));
    frames(&mut h, |a| !a.opened().ws.errors.is_empty());
    let ws = &mut h.state_mut().opened_mut().ws;
    ws.card = Some(ws.errors.len() - 1);
    h.run_steps(4);
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/feedback");
    std::fs::create_dir_all(&out).unwrap();
    h.render().unwrap().save(out.join("feedback.png")).unwrap();
}

#[test]
fn the_tree_is_searched_filtered_and_driven_from_the_keyboard() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // Mod+F gives the search the keyboard; typing narrows the rows to
    // what matches and what holds it.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.step();
    h.get_by_label("Search tree").type_text("boss");
    h.run_steps(2);
    h.get_by_label("boss (cylinder)");
    h.get_by_label("boss (solid)");
    assert!(h.query_by_label("base (box)").is_none());
    h.get_by_label("3 rows");
    // Down goes into the rows: the first, then on to the feature, and
    // Enter chooses it.
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowDown);
        h.step();
    }
    assert_eq!(
        h.state().opened().view.tree.cursor.as_deref(),
        Some("feature:p/boss")
    );
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().view.chosen == Some(("p".to_owned(), "boss".to_owned()))
    });
    // Cleared, every row is back; Left on a solid closes it.
    h.get_by_label("Clear search").click();
    h.run_steps(2);
    common::expand_all(&mut h);
    h.get_by_label("base (box)").click();
    h.run_steps(2);
    h.key_press(egui::Key::ArrowUp);
    h.step();
    h.key_press(egui::Key::ArrowLeft);
    h.run_steps(2);
    assert!(h.query_by_label("base (box)").is_none());
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    h.get_by_label("base (box)");
    // A filter with nothing to keep says so.
    h.get_by_label("Failing").click();
    h.run_steps(2);
    h.get_by_label("Nothing matches");
    h.get_by_label("Failing").click();
    h.run_steps(2);
}

#[test]
fn a_clicked_row_keeps_plain_keys_and_leaves_the_windows_modified_ones() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // The window's own change, for its Mod+Z to undo.
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    h.get_all_by_value("3 mm").next().unwrap().click();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.get_all_by_value("3 mm").next().unwrap().type_text("5 mm");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty() && f.params.iter().any(|x| x.read == "5 mm"))
    });
    h.state_mut().opened_mut().ws.toasts = Default::default();
    h.step();
    // A click gives the rows the keyboard; Mod+Z is still the window's.
    h.get_by_label("boss (solid)").click();
    h.run_steps(2);
    let rows = h.state().opened().view.tree_focus.unwrap();
    assert!(
        h.ctx.memory(|m| m.has_focus(rows)),
        "the rows have the keyboard"
    );
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .activity
            .entries
            .iter()
            .any(|e| e["kind"] == "undo")
    });
    let radius =
        |p: &Project| p.ok(&["feature", "show", "p", "boss"])["params"]["radius"]["value"].clone();
    assert_eq!(radius(&p), "3 mm");
    // Shift+F10 opens the row's menu from the keyboard; Esc closes it.
    let hides = |h: &Harness<'static, App>| h.query_all_by_label("Hide").count();
    let before = hides(&h);
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F10);
    h.run_steps(3);
    assert!(hides(&h) > before, "the row's menu opened");
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    assert_eq!(hides(&h), before);
    assert!(h.state().opened().view.tree_menu.is_none());
    // Space hides the solid, which is the rows', not the view selector's.
    h.get_by_label("boss (solid)").click();
    h.run_steps(2);
    h.key_press(egui::Key::Space);
    frames(&mut h, |a| a.opened().ws.model.hidden.contains("p/boss"));
    assert!(h.state().opened().view.selector.is_none());
}

#[test]
fn a_form_marks_checks_applies_on_enter_and_reverts_on_esc() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    let edit = |h: &mut Harness<'static, App>, from: &str, text: &str| {
        h.get_all_by_value(from).next().unwrap().click();
        h.step();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.step();
        h.get_all_by_value(from).next().unwrap().type_text(text);
        h.run_steps(2);
    };
    // A broken expression is marked as it is typed, at its byte, and the
    // field and its label show it was changed.
    edit(&mut h, "3 mm", "2 * (3 mm");
    assert!(
        h.query_all_by(|n| n.value().is_some_and(|l| l.contains("at byte")))
            .next()
            .is_some(),
        "the fault at its byte"
    );
    // The changed dot is a drawn mark: the panel's pieces test it.
    assert!(h.state().opened().ws.forms.form.as_ref().unwrap().dirty());
    // Esc puts back what was read.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    let form = h.state().opened().ws.forms.form.clone().unwrap();
    assert!(!form.dirty(), "{:?}", form.params);
    h.get_all_by_value("3 mm").next().unwrap();
    // Enter applies.
    edit(&mut h, "3 mm", "4 mm");
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty() && f.params.iter().any(|x| x.read == "4 mm"))
    });
    let shown = p.ok(&["feature", "show", "p", "boss"]);
    assert_eq!(shown["params"]["radius"]["value"], "4 mm");
    // A refusal lands on the field it names.
    edit(&mut h, "4 mm", "4 kg");
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            !f.saving && (f.error.is_some() || f.params.iter().any(|x| x.error.is_some()))
        })
    });
    let form = h.state().opened().ws.forms.form.clone().unwrap();
    let radius = form.params.iter().find(|x| x.name == "radius").unwrap();
    assert!(
        radius.error.is_some() && form.error.is_none(),
        "{:?} {:?}",
        radius,
        form.error
    );
    // Revert puts the value back and the refusal goes with it (#532).
    h.get_by_label("Revert").click();
    h.run_steps(2);
    let form = h.state().opened().ws.forms.form.clone().unwrap();
    let radius = form.params.iter().find(|x| x.name == "radius").unwrap();
    assert!(
        !form.dirty() && radius.error.is_none() && form.error.is_none(),
        "{radius:?} {:?}",
        form.error
    );
}

#[test]
fn the_selection_filter_and_select_other_pick_what_they_say() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    let centre = h.state().opened().view.rect.center();
    let selection = |h: &Harness<'static, App>| {
        h.state()
            .opened()
            .ws
            .myself()
            .map(|m| m.selection.clone())
            .unwrap_or_default()
    };
    // Everything picks: the middle of the view is something.
    click(&h, centre);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.len() == 1)
    });
    // Faces, edges, vertices and sketch entities off: a click picks
    // nothing, and clears.
    for t in [
        "Select faces",
        "Select edges",
        "Select vertices",
        "Select sketch entities",
    ] {
        h.get_by_label(t).click();
        h.step();
    }
    let f = h.state().opened().view.filter;
    assert!(!f.faces && !f.edges && !f.vertices && !f.sketches);
    click(&h, centre);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.is_empty())
    });
    // Whole bodies: a click chooses the solid, as its row does.
    h.get_by_label("Select whole bodies").click();
    h.step();
    click(&h, centre);
    frames(&mut h, |a| a.opened().view.chosen.is_some());
    let chosen = h.state().opened().view.chosen.clone().unwrap();
    assert_eq!(chosen.0, "p");
    assert!(chosen.1 == "base" || chosen.1 == "boss", "{chosen:?}");
    for t in [
        "Select whole bodies",
        "Select faces",
        "Select edges",
        "Select vertices",
        "Select sketch entities",
    ] {
        h.get_by_label(t).click();
        h.step();
    }
    assert_eq!(
        h.state().opened().view.filter,
        ryucad_app::core::pick::Filter::default()
    );
    // Select other… lists what is along the ray, a face behind a face
    // too; choosing one selects it.
    let open_others = |h: &mut Harness<'static, App>| {
        h.event(egui::Event::PointerMoved(centre));
        h.step();
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: centre,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.run_steps(2);
        h.get_by_label("Select other…").click();
        // Run once the frame is drawn, and drawn the frame after.
        frames(h, |a| a.opened().view.others.is_some());
        h.run_steps(2);
    };
    // Esc closes the list and leaves the selection as it was.
    click(&h, centre);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection.len() == 1)
    });
    let before = selection(&h);
    open_others(&mut h);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| a.opened().view.others.is_none());
    h.run_steps(2);
    assert_eq!(selection(&h), before);
    open_others(&mut h);
    let hits = h.state().opened().view.others.clone().unwrap().hits;
    assert!(hits.len() >= 2, "{hits:?}");
    let last = hits.last().unwrap().entity.clone();
    let text = {
        let o = h.state().opened();
        ryucad_app::ui::view::describe(&o.ws, hits.last().unwrap())
    };
    let found = h
        .query_all_by(|n| {
            n.label().is_some_and(|l| l == text) || n.value().is_some_and(|l| l == text)
        })
        .count();
    assert!(found > 0, "{text} not listed");
    h.query_all_by(|n| {
        n.label().is_some_and(|l| l == text) || n.value().is_some_and(|l| l == text)
    })
    .last()
    .unwrap()
    .click();
    frames(&mut h, |a| a.opened().view.others.is_none());
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == [last.clone()])
    });
    assert_eq!(selection(&h), [last]);
}

#[test]
fn framing_eases_and_reduced_motion_lands_at_once() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    // Moved off, then framed again: the camera turns there over frames.
    let far = {
        let c = h.state().opened().view.nav.camera.clone();
        ryucad::view::zoom(&c, 4.0, None)
    };
    h.state_mut().opened_mut().view.nav.camera = far.clone();
    h.get_by_label("Zoom to fit").click();
    h.step();
    assert!(h.state().opened().view.nav.turn.is_some());
    let to = h.state().opened().view.nav.turn.clone().unwrap().to;
    frames(&mut h, |a| a.opened().view.nav.turn.is_none());
    assert_eq!(h.state().opened().view.nav.camera, to);
    // With motion reduced it is there at once.
    p.ok(&["config", "set", "ui.motion", "reduce"]);
    frames(&mut h, |a| !a.opened().view.nav.animate);
    h.state_mut().opened_mut().view.nav.camera = far;
    h.get_by_label("Zoom to fit").click();
    h.step();
    assert!(h.state().opened().view.nav.turn.is_none());
    assert_eq!(h.state().opened().view.nav.camera, to);
    p.ok(&["config", "set", "ui.motion", "animate"]);
}

#[test]
fn with_reduced_motion_a_turn_to_a_view_is_shared_with_the_session() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["config", "set", "ui.motion", "reduce"]);
    let mut h = window(&p);
    frames(&mut h, |a| loaded(a) && !a.opened().view.nav.animate);
    h.step();
    // View > Front lands at once, and the session hears where (#603).
    menu(&mut h, "View", "Front");
    h.step();
    let shown = h.state().opened().view.nav.camera.clone();
    assert!(h.state().opened().view.nav.turn.is_none());
    let t0 = Instant::now();
    while p.ok(&["camera"])["camera"]["eye"] != serde_json::json!(shown.eye) {
        assert!(
            t0.elapsed() < Duration::from_secs(10),
            "the session never heard of the front view: {} against {:?}",
            p.ok(&["camera"]),
            shown.eye
        );
        h.step();
    }
    p.ok(&["config", "set", "ui.motion", "animate"]);
}

#[test]
fn a_dependency_is_added_from_its_tab_and_its_part_placed_from_the_picker() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (lib, url) = common::library();
    let p = Project::new().committed();
    p.ok(&["part", "create", "frame", "--assembly"]);
    p.ok(&["focus", "frame"]);
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    show_tab(&mut h, "deps");
    shown(&mut h, "Add a dependency");
    h.get_by_label("Git URL").click();
    h.run_steps(1);
    h.get_by_label("Git URL").type_text(&url);
    h.run_steps(1);
    h.get_by_label("Add").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .deps
            .row("fasteners")
            .is_some_and(|r| r.fetched)
    });
    shown(&mut h, "Update fasteners");
    // The source said in full in the model; the label may be elided
    // (#1039), so only its start is looked for.
    let source = h
        .state()
        .opened()
        .ws
        .deps
        .row("fasteners")
        .unwrap()
        .source();
    assert_eq!(source, url);
    h.get_by_label_contains("fasteners, file://");
    // Project > Place from dependency…: the dependency, its part, Place.
    menu(&mut h, "Project", "Place from dependency…");
    shown(&mut h, "Place in frame");
    h.get_by(|n| {
        n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some("Dependency")
    })
    .click();
    h.run_steps(2);
    h.get_all_by_label("fasteners").last().unwrap().click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .deps
            .picker
            .as_ref()
            .is_some_and(|p| !p.parts.is_empty())
    });
    shown(&mut h, "B-6 (p): A released");
    h.get_by_label("B-6 (p): A released").click();
    h.run_steps(2);
    h.get_by_label("Place").click();
    frames(&mut h, |a| a.opened().ws.deps.picker.is_none());
    // The tree marks it as the dependency's.
    frames(&mut h, |a| {
        a.opened()
            .ws
            .part("frame")
            .is_some_and(|f| !f.features.is_empty())
    });
    let text = {
        let ws = &h.state().opened().ws;
        let f = &ws.part("frame").unwrap().features[0];
        ryucad_app::core::tree::row_text(f, 0, 0)
    };
    assert!(text.contains("fasteners:p @ label A"), "{text}");
    shown(&mut h, &text);
    // A newer release: Update shows the move before it writes it.
    common::release_again(&lib);
    h.get_by_label("Update all").click();
    frames(&mut h, |a| a.opened().ws.deps.update.is_some());
    shown(&mut h, "Update would move, 1");
    h.run_steps(30);
    h.get_by_label("Move them").click();
    frames(&mut h, |a| {
        let ryucad_app::ui::app::Screen::Opened(o) = &a.screen else {
            return false;
        };
        let ws = &o.ws;
        ws.idle()
            && ws.part("frame").is_some_and(|f| {
                f.features[0]
                    .instance
                    .as_ref()
                    .is_some_and(|i| i.rev == "label B")
            })
    });
}

#[test]
fn an_update_that_breaks_a_mate_says_so_before_it_writes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // Under a deep folder, so the source line is wider than the window
    // whatever the target folder (#1039).
    let (lib, url) = common::deep_library(160);
    let p = Project::new().committed();
    p.ok(&["deps", "add", &url]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    for id in ["b", "c"] {
        p.ok(&[
            "feature",
            "add",
            "frame",
            "instance",
            "--id",
            id,
            "--of",
            "fasteners:p",
            "--rev",
            "A",
        ]);
    }
    // A mate between the bosses' tops, which B takes away: deleting the
    // boss leaves its connectors nothing to resolve.
    let face = common::face_up(&lib, "p", "boss", 1.0);
    p.ok(&[
        "feature",
        "add",
        "frame",
        "mate",
        "--id",
        "m",
        "--form",
        "planar",
        "--a",
        &format!("frame/b/boss/{face}"),
        "--b",
        &format!("frame/c/boss/{face}"),
    ]);
    let built = p.ok(&["rebuild", "frame"]);
    assert_eq!(built["parts"][0]["features"][2]["ok"], true, "{built}");
    lib.ok(&["feature", "delete", "p", "boss"]);
    lib.git(&["commit", "-q", "-am", "no boss"]);
    lib.ok(&["release", "propose", "p"]);
    lib.git(&["add", "."]);
    lib.git(&["commit", "-q", "-m", "p B"]);
    p.ok(&["focus", "frame"]);
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    show_tab(&mut h, "deps");
    shown(&mut h, "Update all");
    h.get_by_label("Update all").click();
    frames(&mut h, |a| a.opened().ws.deps.update.is_some());
    shown(&mut h, "Update would move, 2");
    let u = h.state().opened().ws.deps.update.clone().unwrap();
    assert_eq!(u.moved.len(), 2, "{u:?}");
    assert!(
        u.failing
            .iter()
            .any(|f| f.starts_with("frame/m would fail")),
        "{u:?}"
    );
    // Cancel where it is drawn, at rest and in view (#773): the dry run's
    // answer reads the dependencies again (`load_deps`), and those answers
    // lay the tab out again; this group is the tallest the tab draws, its
    // buttons at the bottom tabs' foot. A click lands where the button was
    // drawn the frame before, so on a fast adapter it missed.
    frames(&mut h, |a| a.opened().ws.idle());
    h.get_by_label("Cancel").scroll_to_me();
    let at = |h: &Harness<'static, App>| h.get_by_label("Cancel").rect();
    for _ in 0..30 {
        h.step();
    }
    let row = at(&h);
    assert!(
        h.ctx.content_rect().contains_rect(row),
        "Cancel is out of the window at {row:?}"
    );
    h.get_by_label("Cancel").click();
    // Cancel drops the dry run in the frame it is clicked: no request.
    h.run_steps(2);
    assert!(
        h.state().opened().ws.deps.update.is_none(),
        "Cancel at {row:?} didn't drop the dry run"
    );
}

#[test]
fn f6_moves_the_keyboard_between_tiles_and_the_viewport_takes_its_keys() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.run_steps(2);
    let order: Vec<&str> = h.state().opened().focus.tiles().collect();
    assert!(
        order.contains(&"tree") && order.contains(&"viewport"),
        "{order:?}"
    );
    // F6 gives the first tile drawn the keyboard, with its ring.
    h.key_press(egui::Key::F6);
    h.run_steps(2);
    let focus = &h.state().opened().focus;
    assert_eq!(focus.tile, Some(order[0]));
    assert!(focus.ring);
    // Round the tiles to the viewport, and back with Shift+F6.
    let to_viewport = order.iter().position(|t| *t == "viewport").unwrap();
    for _ in 0..to_viewport {
        h.key_press(egui::Key::F6);
        h.step();
    }
    h.step();
    assert_eq!(h.state().opened().focus.tile, Some("viewport"));
    assert!(h.state().opened().view.focused);
    // With the viewport's keyboard, wherever the pointer is: the arrows
    // orbit, Shift and an arrow pans, + and - move closer and away.
    h.event(egui::Event::PointerGone);
    let before = h.state().opened().view.nav.camera.clone();
    hooked(&mut h, egui::Key::ArrowLeft, egui::Modifiers::NONE);
    h.run_steps(2);
    let turned = h.state().opened().view.nav.camera.clone();
    assert_ne!(turned.eye, before.eye);
    assert_eq!(turned.target, before.target);
    hooked(&mut h, egui::Key::ArrowUp, egui::Modifiers::SHIFT);
    h.run_steps(2);
    let panned = h.state().opened().view.nav.camera.clone();
    assert_ne!(panned.target, turned.target);
    hooked(&mut h, egui::Key::Plus, egui::Modifiers::NONE);
    h.run_steps(2);
    let closer = h.state().opened().view.nav.camera.distance();
    assert!(closer < panned.distance(), "{closer} {}", panned.distance());
    hooked(&mut h, egui::Key::Minus, egui::Modifiers::NONE);
    h.run_steps(2);
    assert!((h.state().opened().view.nav.camera.distance() - panned.distance()).abs() < 1e-9);
    // Shift+F6 goes back; a click puts the keyboard where it lands,
    // without the ring.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::F6);
    h.run_steps(2);
    assert_eq!(h.state().opened().focus.tile, Some(order[to_viewport - 1]));
    let view = h.state().opened().view.rect;
    click(&h, view.center());
    h.run_steps(2);
    let focus = &h.state().opened().focus;
    assert_eq!(focus.tile, Some("viewport"));
    assert!(!focus.ring);
    // From the tree, Tab takes its first control (the search), not the
    // menu bar's.
    let to_tree = order.iter().position(|t| *t == "tree").unwrap();
    while h.state().opened().focus.tile != Some("tree") {
        h.key_press(egui::Key::F6);
        h.step();
    }
    let _ = to_tree;
    hooked(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    h.run_steps(2);
    let field = h.get_by_label("Search tree");
    assert!(field.is_focused(), "the tree's search has the keyboard");
    // F6 leaves a text field for the next tile.
    h.key_press(egui::Key::F6);
    h.run_steps(2);
    assert_ne!(h.state().opened().focus.tile, Some("tree"));
    assert!(!h.ctx.text_edit_focused());
}

#[test]
fn zoom_in_out_and_actual_size_scale_the_window_and_high_contrast_shows() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["config", "set", "ui.scale", "1"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    // Mod+= is Zoom in: the preference, then the window's size.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Equals);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .settings
            .get("ui.scale")
            .and_then(|v| v.as_f64())
            == Some(1.125)
    });
    h.run_steps(2);
    assert_eq!(h.ctx.zoom_factor(), 1.125);
    assert_eq!(p.ok(&["config", "get", "ui.scale"])["value"], 1.125);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Minus);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .settings
            .get("ui.scale")
            .and_then(|v| v.as_f64())
            == Some(1.0)
    });
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Equals);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .settings
            .get("ui.scale")
            .and_then(|v| v.as_f64())
            == Some(1.125)
    });
    menu(&mut h, "View", "Actual size");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .session
            .settings
            .get("ui.scale")
            .and_then(|v| v.as_f64())
            == Some(1.0)
    });
    h.run_steps(2);
    assert_eq!(h.ctx.zoom_factor(), 1.0);
    // High contrast, as an agent sets it: the status line says so, and
    // the panels take its palette.
    p.ok(&["config", "set", "ui.contrast", "high"]);
    frames(&mut h, |a| {
        a.opened().view.contrast == ryucad_app::ui::style::Contrast::High
    });
    h.run_steps(2);
    h.get_by_label_contains("High contrast · ");
    let fill = h.ctx.style_of(h.ctx.theme()).visuals.panel_fill;
    assert!(
        fill == egui::Color32::WHITE || fill == egui::Color32::BLACK,
        "{fill:?}"
    );
    p.ok(&["config", "set", "ui.contrast", "normal"]);
    frames(&mut h, |a| {
        a.opened().view.contrast == ryucad_app::ui::style::Contrast::Normal
    });
}

#[test]
fn empty_tiles_say_what_fills_them() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // A project with nothing in it yet.
    let p = Project::new();
    let mut h = window(&p);
    frames(&mut h, |a| {
        matches!(a.screen, ryucad_app::ui::app::Screen::Opened(_)) && a.opened().ws.idle()
    });
    h.run_steps(3);
    h.get_by_label("No parts yet");
    h.get_by_label("ryucad part create bracket");
    h.get_by_label("Choose a feature in the tree to see and edit it");
    h.get_by_label("No changes yet");
    show_tab(&mut h, "changes");
    h.get_by_label("Not comparing");
    h.get_by_label("ryucad compare HEAD");
}

/// #559: the Releases tile in a project with no parts says what fills
/// it, with an agent line and Copy, as the tree and History do.
#[test]
fn releases_with_no_parts_say_what_fills_them() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    let mut h = window(&p);
    frames(&mut h, |a| {
        matches!(a.screen, ryucad_app::ui::app::Screen::Opened(_)) && a.opened().ws.idle()
    });
    show_tab(&mut h, "releases");
    h.run_steps(3);
    h.get_by_label("No parts to release yet");
    // The tree's own line shows too; the tile adds one of its own.
    assert_eq!(
        h.query_all_by_label("ryucad part create bracket").count(),
        2
    );
    h.get_by_label("Set up PDM");
}

/// The start window as it draws, to `target/start/start.png`, for a PR
/// to compare with `design/app/png/start` by eye (not asserted: recent
/// projects are whatever this run's tests opened). A project opened and
/// closed first, so one card has its thumbnail.
#[test]
#[ignore]
fn start_pictures() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::named("bracket-demo").with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "File", "Close");
    frames(&mut h, |a| {
        matches!(a.screen, ryucad_app::ui::app::Screen::Start(_))
    });
    h.event(egui::Event::PointerGone);
    h.run_steps(5);
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("../start");
    std::fs::create_dir_all(&out).unwrap();
    h.render().unwrap().save(out.join("start.png")).unwrap();
}

/// ryucad 59.A's visual review: the Export dialog and the start window in
/// every look, light and dark, and Annotate in Studio, whose accent is
/// nearest Annotate's colour; into `RYUCAD_REVIEW_DIR`. The window itself
/// in every look is `looks.rs`'s.
#[test]
#[ignore = "review pictures: RYUCAD_REVIEW_DIR=<dir>"]
fn looks_review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUCAD_REVIEW_DIR").expect("RYUCAD_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let p = Project::named("bracket-demo").with_part();
    let picture = |h: &mut Harness<'static, App>, name: &str| {
        h.event(egui::Event::PointerGone);
        h.run_steps(5);
        h.render()
            .unwrap()
            .save(dir.join(format!("{name}.png")))
            .unwrap();
    };
    for look in ["drafting", "graphite", "studio"] {
        for theme in ["light", "dark"] {
            p.ok(&["config", "set", "ui.style", look]);
            p.ok(&["config", "set", "ui.theme", theme]);
            let mut h = window(&p);
            frames(&mut h, |a| {
                loaded(a) && a.opened().ws.session.settings.text("ui.style", "") == look
            });
            menu(&mut h, "File", "Export…");
            shown(&mut h, "Save as");
            // Something to export to, so the main button is on.
            type_into(&mut h, "Save as", "/tmp/bracket-demo.step");
            picture(&mut h, &format!("export-{look}-{theme}"));
            h.state_mut().opened_mut().ws.exchange.export = None;
            h.run_steps(3);
            assert!(h.query_by_label("Save as").is_none(), "the dialog closed");
            if look == "studio" {
                h.state_mut()
                    .opened_mut()
                    .ws
                    .set_mode(ryucad_app::core::modes::Mode::Annotate);
                h.run_steps(3);
                frames(&mut h, |a| a.opened().ws.idle());
                picture(&mut h, &format!("annotate-{look}-{theme}"));
            }
            menu(&mut h, "File", "Close");
            frames(&mut h, |a| {
                matches!(a.screen, ryucad_app::ui::app::Screen::Start(_))
            });
            picture(&mut h, &format!("start-{look}-{theme}"));
        }
    }
    p.ok(&["config", "set", "ui.style", "drafting"]);
    p.ok(&["config", "set", "ui.theme", "system"]);
}

/// The project `with_part` makes, with a datum plane `d1` 3 mm above the
/// origin's xy plane (through the box, past its sides), and the window
/// open on it once it is drawn.
fn with_datum_plane() -> (Project, Harness<'static, App>) {
    let p = Project::new().with_part();
    p.ok(&[
        "feature",
        "add",
        "p",
        "plane",
        "--id",
        "d1",
        "--by",
        "offset",
        "--from",
        "xy",
        "--distance",
        "3mm",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a)
            && a.opened().ws.model.parts["p"]
                .feature("d1")
                .is_some_and(|f| f.datum.is_some())
    });
    h.step();
    (p, h)
}

/// A loft's start weight and a sweep's twist edited from their forms,
/// each the `feature.edit` an agent would send; the loft chosen draws its
/// sections and the sweep's form shows the path it follows.
#[test]
fn a_lofts_weight_and_a_sweeps_twist_are_edited_from_their_forms() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_loft();
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a)
            && ["l", "w"].iter().all(|f| {
                a.opened().ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    common::expand_all(&mut h);
    h.get_by_label("l (loft)").click();
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.forms.form.as_ref().is_some_and(|f| f.loft.is_some()) && ws.model.swept.is_some()
    });
    h.step();
    h.get_by_label("sketch s2");
    let field = h.get_all_by_value("1.5").next().unwrap();
    field.set_text_value_accesskit("2");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "l"]);
    assert_eq!(shown["start_tangent"]["weight"]["value"], "2");
    h.get_by_label("w (sweep)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.sweep.is_some())
    });
    h.step();
    h.get_by_label("p/s4/l1");
    let twist = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "twist");
    twist.set_text_value_accesskit("90 deg");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "w"]);
    assert_eq!(shown["twist"]["value"], "90 deg");
}

#[test]
fn a_shells_thickness_and_a_splits_flip_are_edited_from_their_forms() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_shell_and_split();
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a)
            && ["sh", "sp"].iter().all(|f| {
                a.opened().ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    common::expand_all(&mut h);
    h.get_by_label("sh (shell)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.shell.is_some())
    });
    h.step();
    let thickness = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "thickness");
    thickness.set_text_value_accesskit("1.5 mm");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "sh"]);
    assert_eq!(shown["thickness"]["value"], "1.5 mm");
    h.get_by_label("sp (split)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.split.is_some())
    });
    h.step();
    // Its plane is shown; its report gives both sides to paint.
    h.get_by_label("yz");
    assert_eq!(split_sides(&h), ["behind", "front"]);
    h.get_by_label("flip the plane").click();
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "sp"]);
    assert_eq!(shown["flip"], true);
}

#[test]
fn a_thickens_front_and_a_fills_tolerance_are_edited_from_their_forms() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_surfaces();
    let mut h = window(&p);
    // `loaded` counts the default project's two meshes: this one has a
    // body for each surface feature, so wait for every shown solid's.
    frames(&mut h, |a| {
        let ryucad_app::ui::app::Screen::Opened(o) = &a.screen else {
            return false;
        };
        let Some(part) = o.ws.model.parts.get("p") else {
            return false;
        };
        o.ws.idle()
            && ["t", "f"]
                .iter()
                .all(|f| part.feature(f).is_some_and(|f| f.hash.is_some()))
            && part.solids.iter().all(|s| {
                o.ws.model
                    .meshes
                    .contains_key(&("p".to_owned(), s.id.clone()))
            })
    });
    h.step();
    // The sheets' rows say what they are.
    h.get_by_label("f (sheet, 1 boundary)");
    h.get_by_label("sw (sheet, closed)");
    let saved = |h: &mut Harness<'static, App>| {
        frames(h, |a| {
            a.opened()
                .ws
                .forms
                .form
                .as_ref()
                .is_some_and(|f| !f.saving && !f.dirty())
        });
    };
    common::expand_all(&mut h);
    h.get_by_label("t (thicken)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.surface_form.is_some())
    });
    h.step();
    let front = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "front");
    front.set_text_value_accesskit("3 mm");
    h.step();
    h.get_by_label("Apply").click();
    saved(&mut h);
    let shown = p.ok(&["feature", "show", "p", "t"]);
    assert_eq!(shown["front"]["value"], "3 mm");
    h.get_by_label("f (fill)").click();
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            matches!(
                f.surface_form,
                Some(ryucad_app::core::edit::SurfaceForm::Fill(_))
            )
        })
    });
    h.step();
    let tolerance = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "tolerance");
    tolerance.set_text_value_accesskit("0.002 mm");
    h.step();
    h.get_by_label("Apply").click();
    saved(&mut h);
    let shown = p.ok(&["feature", "show", "p", "f"]);
    assert_eq!(shown["tolerance"]["value"], "0.002 mm");
}

#[test]
fn a_flanges_angle_and_a_base_flanges_k_factor_are_edited_and_the_part_laid_flat() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_sheet_metal();
    let mut h = window(&p);
    // One solid, so one mesh: `loaded` waits for two.
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.model.meshes.len() == 1
            && ["plate", "f", "u"].iter().all(|f| {
                ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    let save = |h: &mut Harness<'static, App>| {
        h.get_by_label("Apply").click();
        frames(h, |a| {
            a.opened()
                .ws
                .forms
                .form
                .as_ref()
                .is_some_and(|f| !f.saving && !f.dirty())
        });
    };
    common::expand_all(&mut h);
    h.get_by_label("f (flange)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.sheet.is_some())
    });
    h.step();
    // The founder's radius says so.
    h.get_by_label("the base flange's radius: change it to give the flange its own");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "angle")
        .set_text_value_accesskit("100 deg");
    h.step();
    save(&mut h);
    let shown = p.ok(&["feature", "show", "p", "f"]);
    assert_eq!(shown["angle"]["value"], "100 deg");
    h.get_by_label("plate (base_flange)").click();
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            matches!(
                f.sheet,
                Some(ryucad_app::core::edit::SheetMetalForm::BaseFlange(_))
            )
        })
    });
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "allowance")
        .set_text_value_accesskit("0.5");
    h.step();
    save(&mut h);
    let shown = p.ok(&["feature", "show", "p", "plate"]);
    assert_eq!(shown["allowance"]["k_factor"]["value"], "0.5");
    // View > Flat pattern lays the part's one sheet metal solid flat, and
    // again folds it.
    menu(&mut h, "View", "Flat pattern");
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.model.flat.is_some()
            && ws
                .model
                .flat_view
                .as_ref()
                .is_some_and(|v| v.lines.is_some())
    });
    menu(&mut h, "View", "Flat pattern");
    h.step();
    assert!(h.state().opened().ws.model.flat.is_none());
}

/// The Part tile's bend table: a bend pointed at lights its faces, and its
/// eye selects them.
#[test]
fn a_bend_in_the_part_tile_lights_its_faces_and_its_eye_selects_them() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // Folded again: the fixture's last feature unfolds it.
    let p = Project::new().with_sheet_metal();
    p.ok(&["feature", "delete", "p", "u"]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.model.meshes.len() == 1
    });
    show_tab(&mut h, "part");
    shown(&mut h, "Bends, 1");
    let got = p.ok(&["sheet", "p"]);
    let bend = &got["bends"][0]["faces"];
    let faces: Vec<String> = (["inner", "outer"].iter())
        .flat_map(|k| bend[*k].as_array().unwrap())
        .map(|f| f.as_str().unwrap().to_owned())
        .collect();
    assert!(!faces.is_empty());
    h.get_by_label("Show bend 1").scroll_to_me();
    h.run_steps(5);
    let row = h.get_by_label_contains("Bend 1, ").rect().center();
    h.hover_at(row);
    h.run_steps(3);
    let lit = &h.state().opened().ws.model.lit;
    let lit: Vec<String> = lit.iter().map(|(r, _)| r.clone()).collect();
    assert_eq!(lit, faces);
    h.get_by_label("Show bend 1").click();
    frames(&mut h, |a| a.opened().ws.idle());
    assert_eq!(h.state().opened().ws.myself().unwrap().selection, faces);
}

#[test]
fn a_beads_width_is_edited_from_its_form() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_formed_plate();
    let mut h = window(&p);
    // One solid, the plate, so one mesh.
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.model.meshes.len() == 1
            && ["plate", "d", "l", "b"].iter().all(|f| {
                ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    common::expand_all(&mut h);
    h.get_by_label("b (form)").click();
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            matches!(
                f.sheet,
                Some(ryucad_app::core::edit::SheetMetalForm::Form(_))
            )
        })
    });
    h.step();
    h.get_by_label("the base flange's radius: change it to give the form its own");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "width")
        .set_text_value_accesskit("7 mm");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "b"]);
    assert_eq!(shown["width"], "7 mm", "{shown}");
}
/// #1756: a form's place under the pointer paints its faces: a dimple's
/// point, and a bead's path entity (the whole path).
/// Design 1835: an edge a fillet rounded is gone, and a hole's point is
/// no face, so each one's row lights up what the feature made of it.
#[test]
fn a_blends_edge_and_a_holes_point_under_the_pointer_light_what_was_made_of_them() {
    use egui::accesskit::Role;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let body = p.ok(&["inspect", "p", "base"])["bodies"][0].clone();
    let up: Vec<String> = (body["edges"].as_array().unwrap().iter())
        .filter(|e| {
            e["curve"]["type"] == "line" && e["curve"]["dir"][2].as_f64().unwrap().abs() == 1.0
        })
        .map(|e| format!("p/base/{}", e["name"].as_str().unwrap()))
        .take(2)
        .collect();
    p.ok(&[
        "feature", "add", "p", "sketch", "--id", "s", "--origin", "0,0,5",
    ]);
    let ops = r#"[{"op": "add", "type": "point", "at": [14, 3]},
                  {"op": "add", "type": "point", "at": [14, 7]},
                  {"op": "add", "type": "fix", "a": "p1"},
                  {"op": "add", "type": "fix", "a": "p2"}]"#;
    p.ok(&["sketch", "edit", "p", "s", ops]);
    let hole = "feature add p hole --id h --sketch s --target base --diameter 1 --depth 2 --point p1 --point p2";
    p.ok(&hole.split(' ').collect::<Vec<_>>());
    p.ok(&[
        "feature", "add", "p", "fillet", "--id", "round", "--radius", "1", "--edge", &up[0],
        "--edge", &up[1],
    ]);
    // What the model says each face is of.
    let faces = p.ok(&["inspect", "p", "round"])["bodies"][0]["faces"].clone();
    let of = |feature: &str, key: &str, site: &str| -> Vec<String> {
        let mut out: Vec<String> = (faces.as_array().unwrap().iter())
            .filter(|f| {
                let o = &f["origin"][key];
                f["origin"]["feature"] == feature
                    && (o == site || o.as_array().is_some_and(|a| a.iter().any(|x| x == site)))
            })
            .map(|f| format!("p/base/{}", f["name"].as_str().unwrap()))
            .collect();
        out.sort();
        out
    };
    let mut h = window(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    let last = |r: &str| r.rsplit('/').next().unwrap().to_owned();
    let mut lit_by = Vec::new();
    for (feature, row, key, site) in [
        (
            "round (fillet)",
            format!("edge {}", &up[0][up[0].len() - 8..]),
            "replaces",
            last(&up[0]),
        ),
        (
            "round (fillet)",
            format!("edge {}", &up[1][up[1].len() - 8..]),
            "replaces",
            last(&up[1]),
        ),
        (
            "h (DIA 1 2 DEEP, 2×)",
            "p1".to_owned(),
            "point",
            "p1".to_owned(),
        ),
        (
            "h (DIA 1 2 DEEP, 2×)",
            "p2".to_owned(),
            "point",
            "p2".to_owned(),
        ),
    ] {
        let id = feature.split(' ').next().unwrap();
        h.get_by_label(feature).click();
        frames(&mut h, |a| {
            let ws = &a.opened().ws;
            ws.forms.form.as_ref().is_some_and(|f| f.feature == id)
                && ws.model.made.as_ref().is_some_and(|m| m.feature.1 == id)
        });
        h.run_steps(2);
        h.get_by_role_and_label(Role::Row, &row).hover();
        h.run_steps(2);
        let lit = &h.state().opened().ws.model.lit;
        let mut lit: Vec<String> = lit.iter().map(|(r, _)| r.clone()).collect();
        lit.sort();
        let want = of(id, key, &site);
        assert!(!want.is_empty(), "{feature}: {row} is of no face");
        assert_eq!(lit, want, "{feature}: {row}");
        lit_by.push(lit);
    }
    assert!(lit_by[0] != lit_by[1] && lit_by[2] != lit_by[3]);
}

#[test]
fn a_forms_place_under_the_pointer_paints_its_faces() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_formed_plate();
    let mut h = window(&p);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.model.meshes.len() == 1
            && ["plate", "d", "l", "b"].iter().all(|f| {
                ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    common::expand_all(&mut h);
    for (form, place) in [("d", "p1"), ("b", "l1")] {
        h.get_by_label(&format!("{form} (form)")).click();
        frames(&mut h, |a| {
            let ws = &a.opened().ws;
            ws.forms.form.as_ref().is_some_and(|f| f.feature == form)
                && ws.model.made.as_ref().is_some_and(|m| m.feature.1 == form)
        });
        h.step();
        h.get_by_role_and_label(egui::accesskit::Role::Row, place)
            .hover();
        h.step();
        let ws = &h.state().opened().ws;
        let want = ws.model.made.as_ref().unwrap().place_faces(place);
        assert!(!want.is_empty(), "{form}: {place} paints nothing");
        let lit: Vec<&String> = ws.model.lit.iter().map(|(r, _)| r).collect();
        assert_eq!(lit, want.iter().collect::<Vec<_>>(), "{form}");
    }
    // Ten frames at rest work nothing out again and keep the same list.
    let built = h.state().opened().ws.hover.built;
    let list = std::sync::Arc::clone(&h.state().opened().ws.model.lit);
    for _ in 0..10 {
        h.step();
    }
    let ws = &h.state().opened().ws;
    assert_eq!(ws.hover.built, built);
    assert!(std::sync::Arc::ptr_eq(&ws.model.lit, &list));
    // Another tab over it: nothing stays lit, the pointer where it was.
    show_tab(&mut h, "parameters");
    h.run_steps(2);
    assert!(h.state().opened().ws.model.lit.is_empty());
    // Back, it lights again; off the row, it goes out.
    show_tab(&mut h, "properties");
    h.run_steps(3);
    assert_eq!(*h.state().opened().ws.model.lit, *list);
    let away = h.state().opened().view.rect.center();
    h.event(egui::Event::PointerMoved(away));
    h.run_steps(2);
    assert!(h.state().opened().ws.model.lit.is_empty());
}

#[test]
fn a_drafts_angle_and_a_moves_distance_are_edited_from_their_forms() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_tweaks();
    let mut h = window(&p);
    // One solid, so one mesh.
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.model.meshes.len() == 1
            && ["d", "m", "r"].iter().all(|f| {
                ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    let save = |h: &mut Harness<'static, App>| {
        h.get_by_label("Apply").click();
        frames(h, |a| {
            a.opened()
                .ws
                .forms
                .form
                .as_ref()
                .is_some_and(|f| !f.saving && !f.dirty())
        });
    };
    common::expand_all(&mut h);
    h.get_by_label("d (draft)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| f.tweak.is_some())
    });
    h.step();
    // The hinge is shown, not edited; the angle is.
    h.get_by_label("neutral xy");
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "angle")
        .set_text_value_accesskit("3 deg");
    h.step();
    save(&mut h);
    let shown = p.ok(&["feature", "show", "p", "d"]);
    assert_eq!(shown["angle"]["value"], "3 deg");
    h.get_by_label("m (move_face)").click();
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            matches!(
                f.tweak,
                Some(ryucad_app::core::edit::TweakForm::MoveFace(_))
            )
        })
    });
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "distance")
        .set_text_value_accesskit("2 mm");
    h.step();
    save(&mut h);
    let shown = p.ok(&["feature", "show", "p", "m"]);
    assert_eq!(shown["distance"]["value"], "2 mm");
}

#[test]
fn a_deletes_heal_and_a_resizes_radius_are_edited_from_their_forms() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_direct_edits();
    let mut h = window(&p);
    // One solid, so one mesh; every edit built.
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle()
            && ws.model.meshes.len() == 1
            && ["r", "db", "x"].iter().all(|f| {
                ws.model.parts["p"]
                    .feature(f)
                    .is_some_and(|f| f.hash.is_some())
            })
    });
    h.step();
    let save = |h: &mut Harness<'static, App>| {
        h.get_by_label("Apply").click();
        frames(h, |a| {
            a.opened()
                .ws
                .forms
                .form
                .as_ref()
                .is_some_and(|f| !f.saving && !f.dirty())
        });
    };
    common::expand_all(&mut h);
    h.get_by_label("x (delete_face)").click();
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            matches!(
                f.tweak,
                Some(ryucad_app::core::edit::TweakForm::DeleteFace(_))
            )
        })
    });
    h.step();
    // Its heal is a choice: cap, as the agent wrote it, then auto.
    h.get_by(|n| {
        n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some("heal")
    })
    .click();
    h.run_steps(2);
    h.get_all_by_label("auto").last().unwrap().click();
    h.run_steps(2);
    save(&mut h);
    let shown = p.ok(&["feature", "show", "p", "x"]);
    assert_eq!(shown["heal"], "auto");
    h.get_by_label("r (resize_blend)").click();
    frames(&mut h, |a| {
        a.opened().ws.forms.form.as_ref().is_some_and(|f| {
            matches!(
                f.tweak,
                Some(ryucad_app::core::edit::TweakForm::ResizeBlend(_))
            )
        })
    });
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "radius")
        .set_text_value_accesskit("2 mm");
    h.step();
    save(&mut h);
    let shown = p.ok(&["feature", "show", "p", "r"]);
    assert_eq!(shown["groups"][0]["radius"]["value"], "2 mm");
}

/// The sides split `sp`'s report gives, behind first.
fn split_sides(h: &Harness<'static, App>) -> Vec<String> {
    let ws = &h.state().opened().ws;
    ws.model.parts["p"]
        .feature("sp")
        .and_then(|f| f.body.as_ref())
        .map(|b| b.sides.iter().map(|s| s.side.clone()).collect())
        .unwrap_or_default()
}

/// Where the window draws datum `reference`, as its picker lays it out.
fn mark(h: &Harness<'static, App>, reference: &str) -> ryucad_app::core::datums::Mark {
    let model = &h.state().opened().ws.model;
    let bounds = ryucad_app::core::pick::Picker::new(model).bounds();
    ryucad_app::core::datums::marks(model, bounds)
        .into_iter()
        .find(|m| m.reference == reference)
        .unwrap()
}

#[test]
fn a_datum_planes_outline_is_picked_and_its_reference_copied() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = with_datum_plane();
    // The middle of its square's side at -x, clear of the box.
    let c = mark(&h, "p/d1").square.unwrap();
    let at = on_screen(&h, [0, 1, 2].map(|k| (c[0][k] + c[3][k]) / 2.0));
    h.event(egui::Event::PointerMoved(at));
    h.step();
    let hover = h.state().opened().view.hover.clone().unwrap();
    assert_eq!(
        (hover.entity.as_str(), hover.kind.as_str()),
        ("p/d1", "datum")
    );
    // Right-clicked, Copy reference copies it as an agent writes it.
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    context_item(&mut h, "Copy reference");
    let mut copied = false;
    for _ in 0..10 {
        h.step();
        copied |= h
            .output()
            .platform_output
            .commands
            .iter()
            .any(|c| matches!(c, egui::OutputCommand::CopyText(t) if t == "p/d1"));
        if copied {
            break;
        }
    }
    assert!(copied, "p/d1 copied");
    // A click selects it, as the daemon has it.
    click(&h, at);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .myself()
            .is_some_and(|m| m.selection == ["p/d1"])
            && a.opened().ws.idle()
    });
    assert_eq!(
        p.ok(&["selection"])["selection"],
        serde_json::json!(["p/d1"])
    );
}

#[test]
fn a_datums_row_hides_it_and_its_form_edits_its_distance() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = with_datum_plane();
    // Its row's Show box hides it, as `ryucad hide p/d1` would.
    h.get_by_label("Show p/d1").click();
    frames(&mut h, |a| a.opened().ws.model.hidden.contains("p/d1"));
    let model = &h.state().opened().ws.model;
    assert!(
        !ryucad_app::core::datums::marks(model, None)
            .iter()
            .any(|m| m.reference == "p/d1")
    );
    // Chosen, its form shows how it is built and edits its distance.
    h.get_by_label("d1 (plane)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    h.get_by_label("offset");
    let field = h.get_all_by_value("3 mm").next().unwrap();
    field.set_text_value_accesskit("4 mm");
    h.step();
    h.get_by_label("Apply").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    let shown = p.ok(&["feature", "show", "p", "d1"]);
    assert_eq!(shown["distance"]["value"], "4 mm");
}

/// #749: Tab reaches an annotation's row with the pointer over the
/// viewport, and the row is named for a screen reader.
#[test]
fn tab_reaches_an_annotations_row_with_the_pointer_over_the_viewport() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    p.ok(&["annotations", "add", &face, "--comment", "Round this"]);
    let mut h = viewing(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.annotations.all.len() == 1
    });
    show_tab(&mut h, "annotations");
    let e = h
        .state()
        .opened()
        .ws
        .annotations
        .all
        .values()
        .next()
        .unwrap()
        .clone();
    let row = e.spoken(Some(1));
    shown(&mut h, &row);
    let view = h.state().opened().view.rect;
    h.event(egui::Event::PointerMoved(view.center()));
    h.run_steps(2);
    for _ in 0..12 {
        if h.state().opened().focus.tile == Some("annotations") {
            break;
        }
        h.key_press(egui::Key::F6);
        h.step();
    }
    assert_eq!(h.state().opened().focus.tile, Some("annotations"));
    let mut reached = false;
    for _ in 0..12 {
        tab(&mut h, egui::Modifiers::NONE);
        h.run_steps(1);
        if h.get_by_label("Show #1").is_focused() {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reached Show #1");
    hooked(&mut h, egui::Key::Enter, egui::Modifiers::NONE);
    frames(&mut h, |a| {
        a.opened().ws.annotations.chosen_annotation.as_deref() == Some(e.id.as_str())
    });
}

/// #749: the Mate dialog takes the keyboard, Tab moves through it, and
/// Esc closes it with nothing selected.
#[test]
fn the_mate_dialog_takes_the_keyboard_and_esc_closes_it_with_nothing_selected() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, _, _) = common::plate_and_bolt();
    let mut h = window(&p);
    waited(&mut h, "the frame drawn", |a| {
        a.opened().ws.idle() && a.opened().ws.model.middles("frame").len() == 2
    });
    h.step();
    menu(&mut h, "Edit", "Mate…");
    shown(&mut h, "Mate");
    let view = h.state().opened().view.rect;
    h.event(egui::Event::PointerMoved(view.center()));
    h.run_steps(2);
    let form = |h: &Harness<'static, App>| {
        h.get_by(|n| {
            n.role() == egui::accesskit::Role::ComboBox && n.label().as_deref() == Some("Form")
        })
        .is_focused()
    };
    assert!(form(&h), "the dialog's Form has the keyboard");
    tab(&mut h, egui::Modifiers::NONE);
    h.run_steps(2);
    assert!(!form(&h), "Tab moved on through the dialog");
    assert!(
        hidden(h.state()).is_empty(),
        "Tab hid nothing under the pointer"
    );
    hooked(&mut h, egui::Key::Escape, egui::Modifiers::NONE);
    waited(&mut h, "closed", |a| {
        a.opened().ws.assembly.mating.is_none()
    });
}

/// #994: however long the people's names, the toolbar's buttons and the
/// people strip at its right never overlap at 1000 points: a long name
/// (Windows' runners' `runneradmin`) once pushed Follow work over Markup,
/// which then took no clicks.
#[test]
fn long_names_leave_the_toolbars_buttons_clear() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "--as",
        "an-agent-with-a-very-long-name-indeed-for-the-strip",
        "status",
        "reviewing every face of every part in the project",
    ]);
    let mut h = window(&p);
    h.set_size(egui::vec2(1000.0, 1000.0));
    frames(&mut h, loaded);
    h.run_steps(2);
    let bar = h.get_by_label("Markup").rect();
    let buttons: Vec<(String, egui::Rect)> = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.raw_bounds()
                    .is_some_and(|r| r.y0 < f64::from(bar.bottom()) && r.y1 > f64::from(bar.top()))
        })
        .map(|n| {
            let label = n.accesskit_node().label().unwrap_or_default();
            (label, n.rect())
        })
        .collect();
    assert!(
        buttons.iter().any(|(l, _)| l == "Follow work"),
        "{buttons:?}"
    );
    for (i, (a, ra)) in buttons.iter().enumerate() {
        assert!(ra.right() <= 1000.0, "{a} at {ra:?} past the window");
        for (b, rb) in &buttons[i + 1..] {
            assert!(
                !ra.intersects(rb.shrink(0.5)),
                "{a} at {ra:?} over {b} at {rb:?}"
            );
        }
    }
    h.get_by_label("Markup").click();
    waited(&mut h, "the bar", |a| {
        a.opened().ws.annotations.markup.is_some()
    });
}

/// #742: the Markup bar wraps inside a narrow viewport.
#[test]
fn the_markup_bar_fits_a_narrow_viewport() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    h.set_size(egui::vec2(1000.0, 1000.0));
    frames(&mut h, loaded);
    h.step();
    h.get_by_label("Markup").click();
    waited(&mut h, "the bar", |a| {
        a.opened().ws.annotations.markup.is_some()
    });
    shown(&mut h, "Pen on faces");
    h.run_steps(3);
    let view = h.state().opened().view.rect;
    assert!(view.width() < 720.0, "{view:?}");
    let mut labels: Vec<String> = ryucad_app::core::markup::Tool::ALL
        .iter()
        .map(|t| {
            ryucad_app::core::command::get(t.command())
                .unwrap()
                .title
                .to_owned()
        })
        .collect();
    labels.extend(["Undo mark", "Clear", "Comment", "Post", "Cancel"].map(String::from));
    for l in &labels {
        let over: Vec<egui::Rect> = h
            .query_all_by_label(l)
            .map(|n| n.rect())
            .filter(|r| r.intersects(view))
            .collect();
        assert!(!over.is_empty(), "{l} isn't over the viewport");
        for r in over {
            assert!(
                view.expand(1.0).contains_rect(r),
                "{l} at {r:?} past {view:?}"
            );
        }
    }
}

/// #737: going to a feature of a part that isn't shown shows its part.
#[test]
fn the_palette_shows_the_part_of_a_feature_it_goes_to() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    for (part, at) in [("near", "0,0,0"), ("far", "1000,0,0")] {
        p.ok(&["part", "create", part]);
        p.ok(&[
            "feature", "add", part, "box", "--id", "b", "--param", "x=10", "--param", "y=10",
            "--param", "z=10", "--origin", at,
        ]);
    }
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["focus", "far"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("far")
    });
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    shown(&mut h, "Search commands");
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.get_by_label("Search commands").type_text("@near/b");
    h.run_steps(2);
    h.get_by_label("near/b (box)");
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("near")
    });
    assert_eq!(
        h.state().opened().view.chosen,
        Some(("near".to_owned(), "b".to_owned()))
    );
}

/// #776: choosing an annotation made on a part that isn't shown shows
/// that part, then turns to the annotation's view (straight down here)
/// and draws its marks.
#[test]
fn choosing_an_annotation_on_another_part_shows_it_from_its_view() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&["part", "create", "q"]);
    p.ok(&[
        "feature", "add", "q", "box", "--id", "b", "--param", "x=5", "--param", "y=5", "--param",
        "z=5",
    ]);
    p.ok(&[
        "view",
        "save",
        "p",
        "above",
        "--eye",
        "10,5,1000",
        "--target",
        "10,5,2.5",
        "--up",
        "0,1,0",
        "--ortho",
        "30 mm",
    ]);
    let stroke = r#"{"part": "p", "list": [{"kind": "stroke", "in": "face", "on": "p/base",
        "points_m": [[0.012, 0.002, 0.005], [0.018, 0.006, 0.005]]}]}"#;
    p.ok(&[
        "annotations",
        "add",
        "--comment",
        "here",
        "--model",
        "p",
        "--of",
        "above",
        "--marks",
        stroke,
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.annotations.loaded
    });
    p.ok(&["focus", "q"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("q")
    });
    menu(&mut h, "Tools", "Annotations");
    h.run_steps(2);
    let e = h
        .state()
        .opened()
        .ws
        .annotations
        .all
        .values()
        .next()
        .unwrap()
        .clone();
    let row = e.spoken(Some(1));
    shown(&mut h, &row);
    h.get_by_label("Show #1").click();
    // Looking straight down: the saved view's direction.
    let from_above = |a: &App| {
        let c = &a.opened().view.nav.camera;
        let d = [0, 1, 2].map(|k| c.eye[k] - c.target[k]);
        d[2] > 0.0 && d[0].abs() < 1e-3 * d[2] && d[1].abs() < 1e-3 * d[2]
    };
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle()
            && o.ws.model.focus.as_deref() == Some("p")
            && o.ws.view_marks().is_some()
            && !o.view.nav.moving()
            && from_above(a)
    });
    // Nothing frames it again after.
    h.run_steps(10);
    assert!(
        from_above(h.state()),
        "re-framed: {:?}",
        h.state().opened().view.nav.camera
    );
}

/// #782: choosing a row from the palette scrolls the tree to it.
#[test]
fn the_palette_scrolls_the_tree_to_what_it_goes_to() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    for i in 0..50 {
        let (id, at) = (format!("q{i:02}"), format!("0mm,0mm,{i}mm"));
        p.ok(&[
            "feature",
            "add",
            "p",
            "point",
            "--id",
            &id,
            "--by",
            "coordinates",
            "--coordinates",
            &at,
        ]);
    }
    let mut h = sized(&p, 600.0);
    frames(&mut h, |a| {
        loaded(a)
            && a.opened().ws.model.parts["p"]
                .feature("q49")
                .is_some_and(|f| f.datum.is_some())
    });
    h.run_steps(2);
    let tree = h.state().opened().focus.rect("tree").unwrap();
    let inside = |h: &Harness<'static, App>| {
        h.query_by_label("q49 (point)")
            .is_some_and(|n| n.rect().top() >= tree.top() && n.rect().bottom() <= tree.bottom())
    };
    assert!(!inside(&h), "q49 is in view before the palette");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    shown(&mut h, "Search commands");
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.get_by_label("Search commands").type_text("@p/q49");
    h.run_steps(2);
    h.get_by_label("p/q49 (point)");
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened().view.chosen == Some(("p".to_owned(), "q49".to_owned()))
    });
    for _ in 0..10 {
        if inside(&h) {
            break;
        }
        h.step();
    }
    assert!(inside(&h), "the tree didn't scroll to q49's row");
}

/// #778: choosing a feature row of a part that isn't shown, in the tree,
/// shows its part, as the palette does (#737).
#[test]
fn the_tree_shows_the_part_of_a_feature_row_it_chooses() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    for (part, id, at) in [("near", "nb", "0,0,0"), ("far", "fb", "1000,0,0")] {
        p.ok(&["part", "create", part]);
        p.ok(&[
            "feature", "add", part, "box", "--id", id, "--param", "x=10", "--param", "y=10",
            "--param", "z=10", "--origin", at,
        ]);
    }
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["focus", "far"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("far")
    });
    h.step();
    common::expand_all(&mut h);
    h.get_by_label("nb (box)").click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("near")
    });
    assert_eq!(
        h.state().opened().view.chosen,
        Some(("near".to_owned(), "nb".to_owned()))
    );
    // A row of the part not shown again shows it again.
    h.get_by_label("fb (box)").click();
    frames(&mut h, |a| {
        a.opened().view.chosen == Some(("far".to_owned(), "fb".to_owned()))
    });
    frames(&mut h, |a| {
        a.opened().ws.model.focus.as_deref() == Some("far")
    });
}

/// #736: a search after scrolling the tree down shows its rows.
#[test]
fn a_search_after_scrolling_the_tree_shows_its_rows() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    for i in 0..50 {
        let (id, at) = (format!("q{i:02}"), format!("0mm,0mm,{i}mm"));
        p.ok(&[
            "feature",
            "add",
            "p",
            "point",
            "--id",
            &id,
            "--by",
            "coordinates",
            "--coordinates",
            &at,
        ]);
    }
    let mut h = sized(&p, 600.0);
    frames(&mut h, |a| {
        loaded(a)
            && a.opened().ws.model.parts["p"]
                .feature("q49")
                .is_some_and(|f| f.datum.is_some())
    });
    h.run_steps(2);
    let tree = h.state().opened().focus.rect("tree").unwrap();
    h.event(egui::Event::PointerMoved(tree.center()));
    for _ in 0..60 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, -1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.step();
    }
    h.run_steps(2);
    assert!(
        h.query_by_label("q00 (point)")
            .is_none_or(|n| n.rect().max.y <= tree.min.y),
        "the tree didn't scroll"
    );
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::F);
    h.step();
    h.get_by_label("Search tree").type_text("q01");
    h.run_steps(3);
    let row = h.get_by_label("q01 (point)").rect();
    // Inside the tree top to bottom: a search starts at its first row.
    assert!(
        row.top() >= tree.top() && row.bottom() <= tree.bottom(),
        "q01's row {row:?} outside the tree {tree:?}"
    );
}

/// #733: the Annotations tile's rows wrap inside it.
#[test]
fn the_annotations_tiles_rows_stay_inside_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use egui::accesskit::Role;
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    let made = p.ok(&["annotations", "add", &face, "--comment", "Round this"]);
    let id = made["annotation"]["id"].as_str().unwrap().to_owned();
    p.ok(&["annotations", "reply", &id, "Which edge?"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Annotations");
    frames(&mut h, |a| a.opened().ws.annotations.loaded);
    h.run_steps(3);
    let tiles = &h.state().opened().tiles;
    let tile = tiles
        .tiles
        .rect(shell::find(tiles, "annotations").unwrap())
        .unwrap();
    let reply = h.get_by_role_and_label(Role::Button, "Reply").rect();
    assert!(
        reply.right() <= tile.right() + 0.5,
        "Reply at {reply:?}, the tile {tile:?}"
    );
    let mine = h.get_by_label("Mine").rect();
    assert!(
        mine.right() <= tile.right() + 0.5,
        "Mine at {mine:?}, the tile {tile:?}"
    );
}

/// #775: each pin's Show is on its reference's row, before it, so it
/// can't read as the next reference's.
#[test]
fn each_pins_show_is_on_its_references_row() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use egui::accesskit::Role;
    use ryucad_app::ui::shell;
    let p = Project::new().with_part();
    let up = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    let down = format!("p/base/{}", common::face_up(&p, "p", "base", -1.0));
    p.ok(&["annotations", "add", &up, &down, "--comment", "Round these"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Annotations");
    frames(&mut h, |a| a.opened().ws.annotations.loaded);
    h.run_steps(3);
    let tiles = &h.state().opened().tiles;
    let tile = tiles
        .tiles
        .rect(shell::find(tiles, "annotations").unwrap())
        .unwrap();
    for r in [&up, &down] {
        let at = h.get_by_role_and_label(Role::Row, r).rect();
        let eye = format!("Show {r}");
        let eye = h.get_by_role_and_label(Role::Button, &eye).rect();
        assert!(at.contains_rect(eye), "{r} at {at:?}, its eye at {eye:?}");
        assert!(at.right() <= tile.right() + 0.5, "{r} runs out of the tile");
        // Pointed at, it is lit, and nothing else.
        h.hover_at(at.left_center() + egui::vec2(30.0, 0.0));
        h.run_steps(3);
        let lit = &h.state().opened().ws.model.lit;
        let lit: Vec<&String> = lit.iter().map(|(r, _)| r).collect();
        assert_eq!(lit, [r]);
    }
    h.get_by_label(&format!("Show {down}")).click();
    frames(&mut h, |a| {
        a.opened().ws.idle() && !a.opened().ws.myself().unwrap().selection.is_empty()
    });
    assert_eq!(h.state().opened().ws.myself().unwrap().selection, [down]);
}

/// Design 1835: View has Show, and nothing that writes; a reply half typed
/// is there again after it, and after a thousand entries scrolled by, of
/// which only those in view are drawn.
#[test]
fn a_half_typed_reply_survives_view_and_scrolling() {
    use egui::accesskit::Role;
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    p.ok(&["annotations", "add", &face, "--comment", "Round this"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Annotations");
    frames(&mut h, |a| a.opened().ws.annotations.loaded);
    h.run_steps(3);
    let typed = |h: &Harness<'static, App>| {
        let r = h.get_by_role_and_label(Role::TextInput, "Reply to #1");
        r.value()
    };
    let box_ = h.get_by_role_and_label(Role::TextInput, "Reply to #1");
    box_.set_text_value_accesskit("Which ed");
    h.run_steps(2);
    let mode = h.state().opened().ws.session.mode;
    h.state_mut().opened_mut().ws.set_mode(Mode::View);
    h.run_steps(3);
    // (Edit is the menu's too.)
    assert_eq!(h.query_all_by_label("Edit").count(), 1);
    for gone in ["Reply", "Delete", "Reply to #1"] {
        assert!(h.query_by_label(gone).is_none(), "{gone} in View");
    }
    h.get_by_label("Show #1");
    h.state_mut().opened_mut().ws.set_mode(mode);
    h.run_steps(3);
    assert_eq!(typed(&h).as_deref(), Some("Which ed"));
    // A thousand newer ones: the first is at the end, and not drawn. Its
    // own ID is drawn at random, so it is kept by name: one starting with
    // `n` went with the thousand.
    let first = {
        let a = &mut h.state_mut().opened_mut().ws.annotations;
        let e = a.all.values().next().unwrap().clone();
        for k in 0..1000 {
            let mut e = e.clone();
            e.id = format!("n{k:04}");
            e.at = "2999-01-01T00:00:00Z".to_owned();
            a.all.insert(e.id.clone(), e);
        }
        a.generation += 1;
        e.id
    };
    h.run_steps(5);
    let drawn = h.state().opened().kept.annotations.entries.drawn;
    assert!((1..20).contains(&drawn), "{drawn} drawn");
    assert!(h.query_by_label("Reply to #1").is_none());
    let a = &mut h.state_mut().opened_mut().ws.annotations;
    a.all.retain(|id, _| *id == first);
    a.generation += 1;
    h.run_steps(5);
    assert_eq!(typed(&h).as_deref(), Some("Which ed"));
}

#[test]
fn the_annotations_tile_lists_an_agents_reply() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    let made = p.ok(&["annotations", "add", &face, "--comment", "Round this"]);
    let id = made["annotation"]["id"].as_str().unwrap().to_owned();
    p.ok(&["annotations", "reply", &id, "Which edge?"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Annotations");
    frames(&mut h, |a| a.opened().ws.annotations.loaded);
    h.run_steps(2);
    h.get_by_label("Round this");
    h.get_by_label("Which edge?");
    h.get_by_label("Show #1").click();
    frames(&mut h, |a| {
        a.opened().ws.annotations.chosen_annotation.as_deref() == Some(id.as_str())
    });
}

/// #781: an open annotation's reply box is named for a screen reader.
#[test]
fn an_annotations_reply_box_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    use egui::accesskit::Role;
    let p = Project::new().with_part();
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    p.ok(&["annotations", "add", &face, "--comment", "Round this"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Annotations");
    frames(&mut h, |a| a.opened().ws.annotations.loaded);
    h.run_steps(2);
    let reply = h.get_by_role_and_label(Role::TextInput, "Reply to #1");
    reply.focus();
    h.run_steps(1);
    h.get_by_role_and_label(Role::TextInput, "Reply to #1")
        .type_text("Which edge?");
    h.run_steps(2);
    let id = h
        .state()
        .opened()
        .ws
        .annotations
        .all
        .keys()
        .next()
        .unwrap()
        .clone();
    assert_eq!(
        h.state()
            .opened()
            .ws
            .annotations
            .annotation_ui
            .replies
            .get(&id)
            .map(String::as_str),
        Some("Which edge?")
    );
}

#[test]
fn a_pins_marker_is_drawn_and_chooses_its_annotation() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    let made = p.ok(&[
        "annotations",
        "add",
        &face,
        "--comment",
        "Here",
        "--point",
        "8,0,5",
    ]);
    let id = made["annotation"]["id"].as_str().unwrap().to_owned();
    let mut h = window(&p);
    frames(&mut h, |a| loaded(a) && a.opened().ws.annotations.loaded);
    h.run_steps(3);
    h.get_by_label("#1").click();
    frames(&mut h, |a| {
        a.opened().ws.annotations.chosen_annotation.as_deref() == Some(id.as_str())
    });
    h.run_steps(3);
    let tags: Vec<egui::Rect> = h.query_all_by_label("#1").map(|n| n.rect()).collect();
    let marker = *tags.last().unwrap();
    assert!(
        marker.height() < 1.5 * tags[0].height().max(16.0),
        "the marker wraps: {marker:?}, the tile's tag {:?}",
        tags[0]
    );
    // Preferences turn them off; the tile the click opened still lists
    // it by its number.
    h.run_steps(2);
    let with = h.query_all_by_label("#1").count();
    p.ok(&["config", "set", "display.annotations", "false"]);
    frames(&mut h, |a| !a.opened().view.annotations);
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("#1").count(), with - 1);
    p.ok(&["config", "set", "display.annotations", "true"]);
}

#[test]
fn a_face_is_annotated_from_its_context_menu() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::Annotate);
    h.run_steps(2);
    // The block's top, away from the boss.
    let at = on_screen(&h, [0.015, 0.006, 0.005]);
    h.event(egui::Event::PointerMoved(at));
    h.run_steps(2);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        });
    }
    h.run_steps(2);
    h.get_by_label("Annotate…").click();
    h.run_steps(2);
    assert!(
        h.state().opened().view.composing.is_some(),
        "the comment box opens"
    );
    h.run_steps(2);
    h.get_by_label("What should change here?").focus();
    h.run_steps(1);
    h.get_by_label("What should change here?")
        .type_text("Move this hole 5 mm towards the edge");
    h.run_steps(1);
    // The box's button: the toolbar's mode button is named alike, so take
    // the one inside the box.
    let boxed = h.get_by_label("Comment for the agent").rect();
    h.get_all_by_label("Annotate")
        .find(|n| boxed.contains(n.rect().center()))
        .expect("the box's Annotate")
        .click();
    frames(&mut h, |a| a.opened().ws.annotations.all.len() == 1);
    let list = p.ok(&["annotations", "list"]);
    let a = &list["annotations"][0];
    assert_eq!(a["comment"], "Move this hole 5 mm towards the edge");
    let pin = &a["pins"][0];
    assert!(pin["ref"].as_str().unwrap().starts_with("p/base/"), "{pin}");
    assert!(
        (pin["point_m"][2].as_f64().unwrap() - 5.0e-3).abs() < 1e-4,
        "{pin}"
    );
    assert!(!a["view"].is_null(), "the camera is kept");
}

#[test]
fn view_shows_a_feature_with_nothing_to_edit() {
    use egui::accesskit::Role;
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.run_steps(2);
    let nothing = |h: &Harness<'static, App>| {
        for b in ["Apply", "Revert", "Reload", "Copy details"] {
            assert!(h.query_by_label(b).is_none(), "{b}");
        }
        assert!(
            (h.query_all_by_role(Role::TextInput)).all(|n| n.value().as_deref() != Some("5 mm"))
        );
        h.get_by_label("3 mm");
    };
    nothing(&h);
    assert!(h.query_by_label("Annotating:").is_none());
    assert!(h.query_by_label("Direct edit:").is_none());
    // What is typed, what someone else changed and why a save was refused
    // wait for the mode that can answer them.
    h.state_mut().opened_mut().ws.set_mode(Mode::Edit);
    frames(&mut h, |a| a.opened().ws.idle());
    h.run_steps(2);
    let form = h.state_mut().opened_mut().ws.forms.form.as_mut().unwrap();
    let radius = form.params.iter_mut().find(|f| f.name == "radius").unwrap();
    radius.text = "5 mm".to_owned();
    form.changed = vec![ryucad_app::core::edit::Changed {
        name: "height".to_owned(),
        theirs: "8 mm".to_owned(),
        yours: "9 mm".to_owned(),
        gone: false,
    }];
    form.error = Some(ryucad::error::Error::new(
        ryucad::error::Code::InvalidDocument,
        "a refusal no field holds",
    ));
    for m in [Mode::Edit, Mode::View, Mode::Edit] {
        h.state_mut().opened_mut().ws.set_mode(m);
        frames(&mut h, |a| a.opened().ws.idle());
        h.run_steps(2);
        if m == Mode::View {
            nothing(&h);
            continue;
        }
        h.get_by_label("Apply");
        h.get_by_label("Reload");
        h.get_by_label("Copy details");
        h.get_all_by_value("5 mm").next().unwrap();
    }
}

#[test]
fn annotate_shows_its_bar_and_the_form_suggests() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    h.get_all_by_label("Annotate").next().unwrap().click();
    frames(&mut h, |a| {
        a.opened().ws.session.mode == ryucad_app::core::modes::Mode::Annotate
    });
    h.run_steps(2);
    h.get_by_label("Annotating:");
    h.get_by_label("Stop annotating");
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    h.get_all_by_value("3 mm").next().unwrap().click();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.get_all_by_value("3 mm").next().unwrap().type_text("4 mm");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| a.opened().ws.annotations.all.len() == 1);
    assert_eq!(
        p.ok(&["feature", "show", "p", "boss"])["params"]["radius"]["value"],
        "3 mm"
    );
    frames(&mut h, |a| a.opened().ws.model_rev().is_some());
    h.run_steps(2);
    h.get_by_label("Show agent's model");
    h.get_by_label("Stop annotating").click();
    frames(&mut h, |a| {
        a.opened().ws.session.mode == ryucad_app::core::modes::Mode::View
    });
}

#[test]
fn direct_edit_shows_its_bar_and_writes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    h.get_by_label("Direct edit").click();
    frames(&mut h, |a| {
        a.opened().ws.session.mode == ryucad_app::core::modes::Mode::Edit
    });
    h.run_steps(2);
    h.get_by_label("Direct edit:");
    common::expand_all(&mut h);
    h.get_by_label("boss (cylinder)").click();
    frames(&mut h, |a| a.opened().ws.forms.form.is_some());
    h.step();
    h.get_all_by_value("3 mm").next().unwrap().click();
    h.step();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.get_all_by_value("3 mm").next().unwrap().type_text("4 mm");
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .forms
            .form
            .as_ref()
            .is_some_and(|f| !f.saving && !f.dirty())
    });
    assert_eq!(
        p.ok(&["feature", "show", "p", "boss"])["params"]["radius"]["value"],
        "4 mm"
    );
    h.get_by_label("Stop editing").click();
    frames(&mut h, |a| {
        a.opened().ws.session.mode == ryucad_app::core::modes::Mode::View
    });
}

/// Where sheet point `at` (mm) is on screen, as the Drawings tile draws.
fn on_sheet(h: &Harness<'static, App>, at: [f64; 2]) -> egui::Pos2 {
    let rect = h.get_by_label("Drawing sheet").rect();
    let cam = h.state().opened().ws.drawings.camera.unwrap();
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let q = cam.to_screen(at, px);
    rect.left_top() + egui::vec2(q[0] as f32, q[1] as f32)
}

/// Whether `id`'s tile is drawn: open and its group's active tab.
fn tile_in_front(h: &Harness<'static, App>, id: &str) -> bool {
    let tiles = &h.state().opened().tiles;
    let Some(t) = ryucad_app::ui::shell::find(tiles, id) else {
        return false;
    };
    tiles.active_tiles().contains(&t)
}

/// #867: Show in model in the Drawings tile selects the entity and brings
/// the viewport forward (Drawings opens in its tab group), so something
/// visibly happens.
#[test]
fn show_in_model_brings_the_viewport_forward() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_drawing();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    shown(&mut h, "d (drawing: Block)");
    h.get_by_label("d (drawing: Block)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .drawings
            .sheet
            .as_ref()
            .is_some_and(|s| !s.entities.is_empty())
    });
    h.run_steps(2);
    assert!(tile_in_front(&h, "drawings"));
    assert!(
        !tile_in_front(&h, "viewport"),
        "the viewport is in front already"
    );
    // A curve of the view, chosen as the tile's own click would.
    let entity = {
        let sheet = h.state().opened().ws.drawings.sheet.clone().unwrap();
        sheet.entities.values().next().unwrap().clone()
    };
    h.state_mut().opened_mut().ws.drawings.selected =
        Some(ryucad_app::core::drawings::Pick::Entity {
            entity: entity.clone(),
            view: "v1".into(),
        });
    h.run_steps(2);
    h.get_by_label("Show in model").click();
    h.run_steps(2);
    assert!(
        tile_in_front(&h, "viewport"),
        "the viewport is behind another tab"
    );
    assert!(
        h.state()
            .opened()
            .ws
            .myself()
            .unwrap()
            .selection
            .contains(&entity)
    );
}

#[test]
fn a_drawing_opens_from_its_row_its_dimension_is_edited_and_a_view_dragged() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_drawing();
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    // The drawing's row under its part opens the tile on its first sheet.
    shown(&mut h, "d (drawing: Block)");
    h.get_by_label("d (drawing: Block)").click();
    frames(&mut h, |a| {
        a.opened()
            .ws
            .drawings
            .sheet
            .as_ref()
            .is_some_and(|s| !s.notes.is_empty())
    });
    h.run_steps(2);
    let sheet = h.state().opened().ws.drawings.sheet.clone().unwrap();
    assert_eq!(sheet.views[0].view, "v1");
    // Each of the view's curves names the box's edges it draws.
    assert!(sheet.entities.values().all(|e| e.starts_with("p/b/")));
    // A click on the dimension's text chooses it and opens its form.
    let d1 = sheet.note("d1").unwrap();
    let b = sheet.bounds_of(d1.items.clone()).unwrap();
    let mid = [(b[0][0] + b[1][0]) / 2.0, b[1][1] - 0.5];
    click(&h, on_sheet(&h, mid));
    frames(&mut h, |a| a.opened().ws.drawings.form.is_some());
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Tolerance value")
        .set_text_value_accesskit("0.2 mm");
    h.step();
    h.get_by_label("Apply to dimension").click();
    frames(&mut h, |a| {
        let d = &a.opened().ws.drawings;
        !d.saving
            && d.sheet
                .as_ref()
                .and_then(|s| s.note("d1"))
                .is_some_and(|n| n.text.contains("0.20"))
    });
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p.root.join("parts/p/drawings/d.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        file["annotations"]["d1"]["tolerance"]["symmetric"],
        "0.2 mm"
    );
    // Just viewing, its form is plain text with no buttons.
    use ryucad_app::core::modes::Mode;
    let field = |h: &Harness<'static, App>| {
        h.query_by_role_and_label(egui::accesskit::Role::TextInput, "Tolerance value")
            .is_some()
    };
    assert!(field(&h) && h.query_by_label("Revert dimension").is_some());
    h.state_mut().opened_mut().ws.set_mode(Mode::View);
    waited(&mut h, "View", |a| {
        a.opened().ws.control("drawing.edit") != ryucad_app::core::modes::Gate::Send
    });
    h.run_steps(2);
    h.get_by_label_contains("0.2 mm");
    assert!(!field(&h) && h.query_by_label("Revert dimension").is_none());
    h.state_mut().opened_mut().ws.set_mode(Mode::Edit);
    waited(&mut h, "Direct edit", |a| {
        a.opened().ws.control("drawing.edit") == ryucad_app::core::modes::Gate::Send
    });
    h.run_steps(2);
    // A drag of the view, from inside it on no curve, moves it once.
    let v = h.state().opened().ws.drawings.sheet.clone().unwrap().views[0].clone();
    let start = on_sheet(&h, [v.at[0] + 3.0, v.at[1] + 2.0]);
    h.event(egui::Event::PointerMoved(start));
    h.event(egui::Event::PointerButton {
        pos: start,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    let end = on_sheet(&h, [v.at[0] + 13.0, v.at[1] + 2.0]);
    for i in 1..=8 {
        h.event(egui::Event::PointerMoved(
            start + (end - start) * (i as f32 / 8.0),
        ));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: end,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    frames(&mut h, |a| {
        a.opened()
            .ws
            .drawings
            .sheet
            .as_ref()
            .is_some_and(|s| (s.views[0].at[0] - v.at[0] - 10.0).abs() < 0.5)
    });
    // Written once, where it was let go.
    let file: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(p.root.join("parts/p/drawings/d.json")).unwrap(),
    )
    .unwrap();
    let x: f64 = file["views"]["v1"]["at"][0]
        .as_str()
        .unwrap()
        .trim_end_matches(" mm")
        .parse()
        .unwrap();
    assert!((x - 130.0).abs() < 0.5, "{file}");
}

/// #780: choosing `@part/drawing` in the palette shows its part as well
/// as opening the drawing, so File > Export… is about that part.
#[test]
fn the_palette_shows_the_part_of_a_drawing_it_opens() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_drawing();
    p.ok(&["part", "create", "q"]);
    p.ok(&[
        "feature", "add", "q", "box", "--id", "qb", "--param", "x=10", "--param", "y=10",
        "--param", "z=10", "--origin", "500,0,0",
    ]);
    let mut h = window(&p);
    frames(&mut h, |a| a.opened().ws.idle());
    p.ok(&["focus", "q"]);
    frames(&mut h, |a| {
        a.opened().ws.idle() && a.opened().ws.model.focus.as_deref() == Some("q")
    });
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    shown(&mut h, "Search commands");
    h.get_by_label("Search commands").click();
    h.run_steps(2);
    h.get_by_label("Search commands").type_text("@p/d");
    h.run_steps(2);
    h.get_by_label("p/d (drawing, Block)");
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.model.focus.as_deref() == Some("p") && ws.drawings.sheet.is_some()
    });
    assert_eq!(h.state().opened().ws.drawings.part.as_deref(), Some("p"));
}

#[test]
fn markup_draws_in_a_locked_view_its_keys_choose_tools_and_post_unlocks_it() {
    use ryucad_app::core::markup::Tool;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    h.get_by_label("Markup").click();
    waited(&mut h, "the bar", |a| {
        a.opened().ws.annotations.markup.is_some()
    });
    shown(&mut h, "Pen on faces");
    h.run_steps(2);
    let held = h.state().opened().view.nav.camera.clone();
    assert!(h.state().opened().view.nav.locked);
    let rect = h.state().opened().view.rect;
    // A left-drag draws an arrow: it neither orbits nor picks.
    let from = rect.center() + egui::vec2(-80.0, 60.0);
    drag(&mut h, from, from + egui::vec2(120.0, 40.0), 6);
    waited(&mut h, "an arrow", |a| {
        a.opened()
            .ws
            .annotations
            .markup
            .as_ref()
            .unwrap()
            .marks
            .len()
            == 1
    });
    // The wheel zooms nothing.
    h.event(egui::Event::PointerMoved(rect.center()));
    for _ in 0..4 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.step();
    }
    assert_eq!(h.state().opened().view.nav.camera, held);
    assert!(h.state().opened().ws.myself().unwrap().selection.is_empty());
    // E is Ellipse while the bar is open, and Mod+Z undoes a mark, not
    // the project.
    hooked(&mut h, egui::Key::E, egui::Modifiers::NONE);
    h.run_steps(2);
    assert_eq!(
        h.state()
            .opened()
            .ws
            .annotations
            .markup
            .as_ref()
            .unwrap()
            .tool,
        Tool::Ellipse
    );
    drag(&mut h, from, from + egui::vec2(60.0, 30.0), 4);
    waited(&mut h, "an ellipse", |a| {
        a.opened()
            .ws
            .annotations
            .markup
            .as_ref()
            .unwrap()
            .marks
            .len()
            == 2
    });
    // Ctrl on Linux and Windows is the platform's Mod, as winit sends it.
    let ctrl = egui::Modifiers {
        ctrl: !cfg!(target_os = "macos"),
        mac_cmd: cfg!(target_os = "macos"),
        command: true,
        ..egui::Modifiers::NONE
    };
    hooked(&mut h, egui::Key::Z, ctrl);
    h.run_steps(2);
    assert_eq!(
        h.state()
            .opened()
            .ws
            .annotations
            .markup
            .as_ref()
            .unwrap()
            .marks
            .len(),
        1
    );
    // The camera's own commands say why they are off.
    assert!(
        ryucad_app::core::command::enabled("view.fit", &h.state().opened().view.commands.state)
            .unwrap_err()
            .contains("locks the camera")
    );
    // Post, with what should change.
    h.get_by_label("Comment").focus();
    h.run_steps(2);
    h.get_by_label("Comment").type_text("Move it here");
    h.run_steps(2);
    h.get_by_label("Post").click();
    waited(&mut h, "posted", |a| {
        a.opened().ws.annotations.markup.is_none() && a.opened().ws.annotations.all.len() == 1
    });
    h.run_steps(2);
    assert!(!h.state().opened().view.nav.locked);
    let list = p.ok(&["annotations", "list"]);
    assert_eq!(list["annotations"][0]["comment"], "Move it here");
    assert_eq!(
        list["annotations"][0]["marks"]["kinds"],
        serde_json::json!(["arrow"])
    );
    // Chosen, its marks are drawn; unchosen, not.
    assert!(h.state().opened().ws.view_marks().is_some());
    h.state_mut().opened_mut().ws.choose_annotation(None);
    h.run_steps(2);
    assert!(h.state().opened().ws.view_marks().is_none());
}

#[test]
fn markup_waits_for_words_esc_leaves_the_mark_then_the_tool_and_view_cant_open_it() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    h.get_by_label("Markup").click();
    shown(&mut h, "Pen on faces");
    h.run_steps(2);
    // Post waits for a comment.
    assert!(h.get_by_label("Post").accesskit_node().is_disabled());
    // Esc leaves the mark under way, then the tool.
    let rect = h.state().opened().view.rect;
    let at = rect.center() + egui::vec2(-40.0, 60.0);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    press(&h, at, true);
    h.step();
    for i in 1..=4 {
        h.event(egui::Event::PointerMoved(
            at + egui::vec2(10.0 * i as f32, 0.0),
        ));
        h.step();
    }
    assert!(
        h.state()
            .opened()
            .ws
            .annotations
            .markup
            .as_ref()
            .unwrap()
            .drawing
            .is_some()
    );
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    press(&h, at + egui::vec2(40.0, 0.0), false);
    h.run_steps(2);
    let m = h.state().opened().ws.annotations.markup.clone().unwrap();
    assert!(m.drawing.is_none() && m.marks.is_empty());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.state().opened().ws.annotations.markup.is_none());
    assert!(!h.state().opened().view.nav.locked);
    // In View the tool is off, and says why.
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::View);
    h.run_steps(2);
    assert!(h.get_by_label("Markup").accesskit_node().is_disabled());
}

#[test]
fn the_part_section_shows_from_the_step_file() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    p.ok(&["pdm", "init"]);
    let vendor = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ryustep/tests/data/properties/vendor.stp"
    );
    p.ok(&["import", "--solid", vendor]);
    let mut h = sized(&p, 1200.0);
    frames(&mut h, |app| match &app.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.meshes.len() == 1,
        _ => false,
    });
    show_tab(&mut h, "part");
    frames(&mut h, |app| match &app.screen {
        ryucad_app::ui::app::Screen::Opened(o) => {
            o.ws.pdm.props.as_ref().is_some_and(|p| !p.file.is_empty())
        }
        _ => false,
    });
    h.step();
    shown(&mut h, "Supplier");
    h.get_by_label_contains("From the STEP file, ");
}

#[test]
fn file_switch_branch_lists_the_branches_in_the_palette() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part().committed();
    p.git(&["branch", "arm"]);
    p.git(&["branch", "leg"]);
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "File", "Switch branch…");
    frames(&mut h, |a| a.opened().ws.branches.branch_list.is_some());
    h.step();
    h.get_by_label("Search commands")
        .set_text_value_accesskit("branch:le");
    h.step();
    h.step();
    h.key_press(egui::Key::Enter);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .branches
            .checkout
            .as_ref()
            .is_some_and(|c| c.branch == "leg")
    });
    shown(&mut h, "Switch to leg");
}

#[test]
fn tools_appearance_says_a_colour_came_from_the_step_file() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new();
    let painted = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ryustep/tests/data/styles/painted.stp"
    );
    p.ok(&["import", "--solid", painted]);
    let mut h = window(&p);
    // The painted block is the project's one solid (`loaded` waits for
    // the two of `with_part`'s).
    frames(&mut h, |app| match &app.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.meshes.len() == 1,
        _ => false,
    });
    menu(&mut h, "Tools", "Appearance");
    shown(&mut h, "Colour what");
    shown(&mut h, "From the STEP file");
    assert!(h.state().opened().ws.view.appearance.from_file);
}

/// 35.D: an agent's shown measurement is drawn with a chip, and Open in
/// Measure makes it the window's own.
#[test]
fn an_agents_shown_measurement_opens_in_measure() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // An agent in the window's session shows a measurement.
    p.ok(&["measure", "@0,0,0", "@3,4,12", "--mode", "max", "--show"]);
    frames(&mut h, |a| {
        a.opened().ws.view.shown.values().any(|(_, r)| r.is_some())
    });
    h.run_steps(2);
    h.get_by_label_contains("Open in Measure").click();
    frames(&mut h, |a| {
        let m = &a.opened().ws.view.measure;
        m.on && m.options.mode.as_deref() == Some("max") && m.reading.is_some()
    });
    assert_eq!(h.state().opened().ws.view.measure.picks.len(), 2);
}

/// 35.D: three points measure as a chain, and Keep lists the result.
#[test]
fn picks_accumulate_and_the_window_keeps_results() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    menu(&mut h, "Tools", "Measure");
    frames(&mut h, |a| a.opened().ws.view.measure.on);
    let pts = [
        serde_json::json!({"point": [0, 0, 0]}),
        serde_json::json!({"point": ["3 mm", 0, 0]}),
        serde_json::json!({"point": ["3 mm", "4 mm", 0]}),
    ];
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        for q in &pts {
            o.ws.measure_pick(q.clone());
        }
    }
    frames(&mut h, |a| a.opened().ws.view.measure.reading.is_some());
    let o = h.state().opened();
    assert_eq!(o.ws.view.measure.answer.as_ref().unwrap()["rule"], "chain");
    shown(&mut h, "7 mm (exact)");
    h.get_by_label("Keep").click();
    frames(&mut h, |a| a.opened().ws.view.measure.results.len() == 1);
}

/// 35.E: an agent's saved measurement is listed in the Measures tile with
/// its badge, and a toast says when it starts failing its range.
#[test]
fn a_saved_measurement_is_listed_and_its_failing_is_said() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    // The base's top (5 mm) is 25 mm below the point: at least 24 passes.
    p.ok(&[
        "measures",
        "save",
        "p/base",
        "@15,5,30",
        "--name",
        "Clear above",
        "--min",
        "24",
    ]);
    show_tab(&mut h, "measures");
    frames(&mut h, |a| {
        let rows = &a.opened().ws.view.measures.rows;
        rows.iter()
            .any(|r| r.name == "Clear above" && r.status == "pass")
    });
    shown(&mut h, "Clear above, 25 mm, ✓ at least 24");
    // Pointed at, it lights the face it measures.
    h.get_by_label("Clear above, 25 mm, ✓ at least 24").hover();
    h.run_steps(3);
    assert_eq!(lit(&h), ["p/base"]);
    // The base grows to 8 mm: 22 mm is under the range, and a toast says so.
    p.ok(&["feature", "edit", "p", "base", "--param", "z=8"]);
    frames(&mut h, |a| {
        a.opened()
            .ws
            .view
            .measures
            .rows
            .iter()
            .any(|r| r.status == "fail")
    });
    shown(&mut h, "Clear above fails its range");
    shown(&mut h, "Clear above, 22 mm, × at least 24");
    // A range typed waits while another row is chosen (59.C).
    // The tile opens in the short row at the window's foot.
    h.set_size(egui::vec2(1600.0, 2000.0));
    let other = ["measures", "save", "p/base", "@15,5,40", "--name", "Other"];
    p.ok(&other);
    shown_soon(&mut h, "Other, 32 mm, none");
    h.get_by_label("Clear above, 22 mm, × at least 24").click();
    shown(&mut h, "at least");
    h.get_by_label("at least").click();
    h.run_steps(2);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.event(egui::Event::Text("21".into()));
    h.run_steps(2);
    let typed = |h: &Harness<'static, App>| h.get_by_label("at least").value();
    assert_eq!(typed(&h).as_deref(), Some("21"));
    h.get_by_label("Other, 32 mm, none").click();
    h.run_steps(3);
    assert_ne!(typed(&h).as_deref(), Some("21"));
    h.get_by_label("Clear above, 22 mm, × at least 24").click();
    h.run_steps(3);
    assert_eq!(typed(&h).as_deref(), Some("21"));
    h.get_by_label("Set range").click();
    shown_soon(&mut h, "Clear above, 22 mm, ✓ at least 21");
}

/// #1366: in View the Measure window's Save is disabled, and the Measures
/// tile's Delete, Set range and Add to drawing aren't drawn (59.C); in Annotate the saved measurement's own controls are
/// enabled (they annotate), and Add to drawing suggests.
#[test]
fn saved_measurements_are_gated_by_the_windows_mode() {
    use egui_kittest::kittest::NodeT;
    use ryucad_app::core::modes::Mode;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "measures",
        "save",
        "p/base",
        "@15,5,30",
        "--name",
        "Clear above",
    ]);
    let mut h = viewing(&p);
    frames(&mut h, loaded);
    assert_eq!(h.state().opened().ws.session.mode, Mode::View);
    // The Measure window's Save, with a reading to save.
    if let ryucad_app::ui::app::Screen::Opened(o) = &mut h.state_mut().screen {
        o.view.nav.camera = ryucad::view::frame(
            [-0.004, -0.004, 0.0],
            [0.021, 0.011, 0.013],
            ryucad::view::StandardView::Top,
            ryucad::view::DEFAULT_PROJECTION,
        );
    }
    h.run_steps(2);
    menu(&mut h, "Tools", "Measure");
    frames(&mut h, |a| a.opened().ws.view.measure.on);
    for at in [[0.015, 0.005, 0.005], [0.0, 0.0, 0.013]] {
        let at = on_screen(&h, at);
        h.event(egui::Event::PointerMoved(at));
        h.step();
        click(&h, at);
        h.step();
    }
    frames(&mut h, |a| a.opened().ws.view.measure.reading.is_some());
    h.run_steps(2);
    assert!(h.get_by_label("Save").accesskit_node().is_disabled());
    h.key_press(egui::Key::Escape);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| !a.opened().ws.view.measure.on);
    // The tile's controls.
    show_tab(&mut h, "measures");
    frames(&mut h, |a| {
        a.opened()
            .ws
            .view
            .measures
            .rows
            .iter()
            .any(|r| r.name == "Clear above")
    });
    const DELETE: &str = "Delete Clear above";
    shown(&mut h, "Show Clear above");
    let row = h.state().opened().ws.view.measures.rows[0].clone();
    h.get_by_label(&format!("Clear above, {}, none", row.short()))
        .click();
    shown(&mut h, "At least");
    for edit in [DELETE, "Set range", "Add to drawing"] {
        assert!(!named(&h, edit), "{edit} in View");
    }
    let disabled = |h: &Harness<'static, App>, label: &str| {
        h.get_by_label(label).accesskit_node().is_disabled()
    };
    h.state_mut().opened_mut().ws.set_mode(Mode::Annotate);
    frames(&mut h, |a| a.opened().ws.session.mode == Mode::Annotate);
    h.run_steps(2);
    assert!(!disabled(&h, DELETE));
    assert!(!disabled(&h, "Set range"));
    // Add to drawing's own rule: a drawing and a view named first.
    assert!(disabled(&h, "Add to drawing"));
}

/// 35.F: Show chooses a mark and frames its feature's body; in Annotate
/// the window claims it and confirms it with the words typed.
#[test]
fn a_mark_is_shown_claimed_and_confirmed_from_the_window() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let m = p.ok(&[
        "assume",
        "feature:p/base#/params/z",
        "--comment",
        "a 5 mm base",
        "--confirm",
        "the drawing",
    ]);
    let id = m["annotation"]["id"].as_str().unwrap().to_owned();
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.annotations.all.contains_key(&id)
    });
    {
        let o = h.state_mut().opened_mut();
        o.ws.set_mode(ryucad_app::core::modes::Mode::Annotate);
        o.view.show_assumption(&mut o.ws, &id);
    }
    frames(&mut h, |a| {
        a.opened().ws.annotations.chosen_assumption.as_deref() == Some(id.as_str())
            && a.opened().view.chosen.is_some()
    });
    h.state_mut().opened_mut().ws.claim_annotation(&id);
    frames(&mut h, |a| {
        a.opened().ws.annotations.all[&id].status == "in_progress"
    });
    h.state_mut()
        .opened_mut()
        .ws
        .resolve_assumption(&id, "confirmed", "the drawing, rev B");
    frames(&mut h, |a| {
        a.opened().ws.annotations.all[&id].status == "done"
    });
    let r = p.ok(&["annotations", "show", &id]);
    assert_eq!(
        r["annotation"]["resolution"]["evidence"],
        serde_json::json!({"text": "the drawing, rev B"})
    );
}

/// 35.F: an open mark is a "?" over the model; clicking it chooses the
/// mark; Preferences hide every mark and no note's pin.
#[test]
fn a_marks_marker_is_drawn_and_chooses_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let m = p.ok(&[
        "assume",
        "feature:p/base",
        "--comment",
        "a 20 mm base",
        "--confirm",
        "the drawing",
    ]);
    let id = m["annotation"]["id"].as_str().unwrap().to_owned();
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.annotations.all.contains_key(&id)
    });
    h.run_steps(3);
    h.get_by_label("?").click();
    frames(&mut h, |a| {
        a.opened().ws.annotations.chosen_assumption.as_deref() == Some(id.as_str())
    });
    p.ok(&["config", "set", "display.assumptions", "false"]);
    frames(&mut h, |a| !a.opened().view.assumptions);
    h.run_steps(2);
    assert!(h.query_by_label("?").is_none());
    p.ok(&["config", "set", "display.assumptions", "true"]);
}

/// 35.F: the Assumptions tile lists open marks by default, newest first,
/// each with what would confirm it and its trail; rejected ones under
/// their filter.
#[test]
fn the_assumptions_tile_lists_open_marks() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "assume",
        "feature:p/base",
        "--comment",
        "a 20 mm base",
        "--confirm",
        "the drawing",
    ]);
    let gone = p.ok(&[
        "assume",
        "feature:p/boss",
        "--comment",
        "an 8 mm boss",
        "--confirm",
        "the lid",
    ]);
    let gone = gone["annotation"]["id"].as_str().unwrap().to_owned();
    p.ok(&["annotations", "reject", &gone, "--reason", "it is 10 mm"]);
    let mut h = window(&p);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.annotations.all.len() == 2
    });
    show_tab(&mut h, "assumptions");
    shown(&mut h, "a 20 mm base");
    shown(&mut h, "the drawing");
    h.get_by_label("Would confirm");
    assert!(h.query_by_label("an 8 mm boss").is_none());
    h.state_mut().opened_mut().ws.annotations.assumption_show =
        ryucad_app::core::annotations::MarkShow::Rejected;
    shown(&mut h, "an 8 mm boss");
}

/// Design 1835: a mark's feature pointed at lights its body, Correct says
/// what it needs, and View has Show alone.
#[test]
fn a_mark_lights_its_feature_and_view_only_shows_it() {
    use egui_kittest::kittest::NodeT;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "assume",
        "feature:p/base",
        "--comment",
        "a 20 mm base",
        "--confirm",
        "the drawing",
    ]);
    // Tall: a table draws only the rows in view.
    let mut h = sized(&p, 1200.0);
    frames(&mut h, |a| {
        loaded(a) && a.opened().ws.annotations.all.len() == 1
    });
    show_tab(&mut h, "assumptions");
    shown(&mut h, "a 20 mm base");
    let row = h.get_by_label("feature p/base").rect().left_center();
    h.hover_at(row + egui::vec2(30.0, 0.0));
    h.run_steps(3);
    let lit = &h.state().opened().ws.model.lit;
    assert_eq!(lit.iter().map(|(r, _)| r).collect::<Vec<_>>(), ["p/base"]);
    // Nothing typed: none of the three can be pressed.
    let off =
        |h: &Harness<'static, App>, name: &str| h.get_by_label(name).accesskit_node().is_disabled();
    assert!(["Confirm", "Correct", "Reject"].iter().all(|b| off(&h, b)));
    h.get_by_label("Evidence for a 20 mm base")
        .set_text_value_accesskit("the drawing, revision B");
    h.run_steps(3);
    assert!(!off(&h, "Confirm") && !off(&h, "Reject") && off(&h, "Correct"));
    h.get_by_label("Correct").scroll_to_me();
    h.run_steps(10);
    let at = h.get_by_label("Correct").rect().center();
    h.hover_at(at);
    // A tooltip waits half a second.
    h.run_steps(60);
    h.get_by_label("Type what corrected it: activity:<n> or commit:<sha>");
    h.state_mut()
        .opened_mut()
        .ws
        .set_mode(ryucad_app::core::modes::Mode::View);
    h.run_steps(3);
    for gone in ["Claim", "Confirm", "Correct", "Reject"] {
        assert!(h.query_by_label(gone).is_none(), "{gone} in View");
    }
    h.get_by_label("Show a 20 mm base");
}

/// 35.F: the tile's Next walks the open marks, oldest first, each shown;
/// with two marks drawn, the preference hides both "?" and no note's pin.
#[test]
fn the_assumptions_tile_walks_open_marks_and_the_toggle_hides_them() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    p.ok(&[
        "assume",
        "feature:p/base",
        "--comment",
        "a 20 mm base",
        "--confirm",
        "the drawing",
    ]);
    p.ok(&[
        "assume",
        "feature:p/boss",
        "--comment",
        "an 8 mm boss",
        "--confirm",
        "the lid",
    ]);
    let face = format!("p/base/{}", common::face_up(&p, "p", "base", 1.0));
    p.ok(&[
        "annotations",
        "add",
        &face,
        "--comment",
        "Here",
        "--point",
        "8,0,5",
    ]);
    let mut h = window(&p);
    frames(&mut h, |x| {
        loaded(x) && x.opened().ws.annotations.all.len() == 3
    });
    show_tab(&mut h, "assumptions");
    shown(&mut h, "2 open");
    // Oldest first: by time, then ID (the two may share a second).
    let order: Vec<String> = h
        .state()
        .opened()
        .ws
        .annotations
        .open_assumptions()
        .iter()
        .map(|e| e.id.clone())
        .collect();
    let (first, second) = (order[0].clone(), order[1].clone());
    h.get_by_label("Next").click();
    frames(&mut h, |x| {
        x.opened().ws.annotations.chosen_assumption.as_deref() == Some(first.as_str())
    });
    h.run_steps(2);
    h.get_by_label("Next").click();
    frames(&mut h, |x| {
        x.opened().ws.annotations.chosen_assumption.as_deref() == Some(second.as_str())
    });
    h.run_steps(2);
    h.get_by_label("Next").click();
    frames(&mut h, |x| {
        x.opened().ws.annotations.chosen_assumption.as_deref() == Some(first.as_str())
    });
    // Two "?" over the model and the note's #1; the toggle takes the "?" only.
    // Show framed the base alone, which can leave the boss's middle out of
    // view: frame the whole model first.
    {
        let o = h.state_mut().opened_mut();
        o.view.fit(&mut o.ws, None);
    }
    h.run_steps(3);
    assert_eq!(h.query_all_by_label("?").count(), 2);
    let notes = h.query_all_by_label("#1").count();
    p.ok(&["config", "set", "display.assumptions", "false"]);
    frames(&mut h, |x| !x.opened().view.assumptions);
    h.run_steps(2);
    assert_eq!(h.query_all_by_label("?").count(), 0);
    assert_eq!(h.query_all_by_label("#1").count(), notes);
    p.ok(&["config", "set", "display.assumptions", "true"]);
}

#[test]
fn every_frame_is_timed_by_its_phases() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    h.step();
    let f = ryucad_app::core::clock::last();
    for phase in [
        "pump",
        "tick",
        "bars",
        "viewport",
        "tree",
        "properties",
        "activity",
    ] {
        assert!(f.own(phase) > Duration::ZERO, "{phase}: {f:?}");
    }
    assert!(f.total >= f.own("viewport"));
    // Inside the viewport: the part framed again as when it is first
    // shown, the pointer over the model picks, and every frame chooses
    // levels, uploads and renders.
    {
        let o = h.state_mut().opened_mut();
        o.view.picker = None;
        o.ws.view.refocused = true;
    }
    let r = h.state().opened().view.rect;
    h.hover_at(r.center());
    h.step();
    let f = ryucad_app::core::clock::last();
    for phase in ["picker", "framing", "hover", "levels", "uploads", "render"] {
        assert!(f.own(phase) > Duration::ZERO, "{phase}: {f:?}");
    }
    assert!(f.inclusive("viewport") >= f.own("hover") + f.own("render"));
}

#[test]
fn a_pointer_at_rest_picks_nothing() {
    // #1506: the hover is answered from its last pick while nothing it
    // read has moved.
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    let r = h.state().opened().view.rect;
    h.hover_at(r.center());
    h.step();
    assert!(
        h.state().opened().view.hover.is_some(),
        "the pointer is over the part"
    );
    let before = ryucad_app::core::pick::picks();
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(ryucad_app::core::pick::picks(), before, "at rest, no pick");
    // A pixel along: one pick, and the hover follows.
    h.hover_at(r.center() + egui::vec2(1.0, 0.0));
    h.step();
    assert_eq!(ryucad_app::core::pick::picks(), before + 1);
    assert!(h.state().opened().view.hover.is_some());
}

#[test]
fn a_slow_frame_leaves_a_line_naming_its_phases() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = Project::new().with_part();
    let mut h = window(&p);
    // The viewport is made slow on purpose (#1652): every frame's
    // viewport takes at least 5 ms, so the slow frame's line must name
    // it. Left to the adapter, the viewport was the largest phase on
    // lavapipe only while its queue was backed up.
    let _slow = ryucad_app::core::clock::delay_for_tests("viewport", Duration::from_millis(5));
    // The frame that first sees the part's meshes is the one that draws
    // them: they come in through the pump at its start and its viewport
    // uploads them. Every frame until then is slow past nothing, so that
    // frame writes its line, the slow first draw an open is.
    let t = Instant::now();
    loop {
        ryucad_app::ui::exits::set_slow_frame(Duration::ZERO);
        h.step();
        if let ryucad_app::ui::app::Screen::Opened(o) = &h.state().screen
            && o.ws.model.meshes.len() == 2
        {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "timed out");
        std::thread::sleep(Duration::from_millis(20));
    }
    ryucad_app::ui::exits::set_slow_frame(ryucad_app::core::clock::SLOW_FRAME);
    let line = ryucad_app::ui::exits::last_slow().expect("a slow-frame line");
    assert!(line.starts_with("slow frame: "), "{line}");
    // The viewport with the phases under it, at least the delay: a sleep
    // is never short.
    let viewport: u64 = line
        .split("viewport ")
        .nth(1)
        .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("no viewport figure: {line}"));
    assert!(viewport >= 5, "{line}");
}

/// The window's colour now over the middle of `frame`'s body `key`.
fn colour_over(h: &mut Harness<'static, App>, key: &str) -> [u8; 3] {
    let model = &h.state().opened().ws.model;
    let picker = ryucad_app::core::pick::Picker::new(model);
    let (lo, hi) = picker
        .body_bounds(&("frame".into(), key.into()))
        .expect("drawn");
    let at = on_screen(h, [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0));
    let ppp = h.ctx.pixels_per_point();
    let img = h.render().unwrap();
    let c = img.get_pixel((at.x * ppp) as u32, (at.y * ppp) as u32).0;
    [c[0], c[1], c[2]]
}

/// Ryucad 61.A: a tile lights any instances, each in its colour, over the
/// selection, until it takes them back (`Model::lit`).
#[test]
fn lit_instances_are_painted_in_their_colour() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let light = |h: &mut Harness<'static, App>, refs: &[(&str, [f32; 3])]| {
        let lit = refs.iter().map(|(r, c)| ((*r).to_owned(), *c)).collect();
        h.state_mut().opened_mut().ws.model.lit = std::sync::Arc::new(lit);
        h.run_steps(2);
    };
    let green = |c: [u8; 3]| c[1] > c[0].saturating_add(40) && c[1] > c[2].saturating_add(40);
    let red = |c: [u8; 3]| c[0] > c[1].saturating_add(40) && c[0] > c[2].saturating_add(40);
    let (g, r) = ([0.0, 0.8, 0.0], [0.8, 0.0, 0.0]);
    let plain = [
        colour_over(&mut h, "b1/shank"),
        colour_over(&mut h, "b2/shank"),
    ];
    assert!(!green(plain[0]) && !red(plain[0]), "{plain:?}");
    light(&mut h, &[("frame/b1", g)]);
    let c = colour_over(&mut h, "b1/shank");
    assert!(green(c), "b1 lit: {c:?}");
    assert_eq!(colour_over(&mut h, "b2/shank"), plain[1], "b2 isn't lit");
    // Each in its own, and over the selection.
    h.state_mut().opened_mut().ws.select(
        vec!["frame/b1".into(), "frame/b2".into()],
        ryucad::live::SelectMode::Replace,
    );
    light(&mut h, &[("frame/b1", g), ("frame/b2", r)]);
    let (a, b) = (
        colour_over(&mut h, "b1/shank"),
        colour_over(&mut h, "b2/shank"),
    );
    assert!(green(a) && red(b), "{a:?} {b:?}");
    // Taken back, the selection shows again, then nothing does.
    light(&mut h, &[]);
    let c = colour_over(&mut h, "b1/shank");
    assert!(!green(c) && c != plain[0], "selected: {c:?}");
    h.state_mut()
        .opened_mut()
        .ws
        .select(Vec::new(), ryucad::live::SelectMode::Replace);
    h.run_steps(2);
    assert_eq!(colour_over(&mut h, "b1/shank"), plain[0]);
}

/// #2428: a selected instance's bodies are found and uploaded once, not
/// every frame, however the pointer moves; again when the selection
/// changes.
#[test]
fn a_selection_is_found_and_painted_once() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    let select = |h: &mut Harness<'static, App>, refs: &[&str]| {
        h.state_mut().opened_mut().ws.select(
            refs.iter().map(|r| (*r).to_owned()).collect(),
            ryucad::live::SelectMode::Replace,
        );
        h.run_steps(3);
        // The daemon's answers are in, so nothing else moves the model.
        frames(h, |a| a.opened().ws.idle());
        h.run_steps(2);
    };
    let counts = |h: &Harness<'static, App>| h.state().opened().view.paint_counts();
    select(&mut h, &["frame/b1", "frame/b2"]);
    let was = counts(&h);
    assert!(was.0 > 0 && was.1 > 0, "{was:?}");
    h.run_steps(20);
    assert_eq!(counts(&h), was, "at rest");
    // The camera turning finds nothing again, nor does the pointer.
    let c = h.state().opened().view.nav.camera.clone();
    for i in 0..10 {
        let o = h.state_mut().opened_mut();
        o.view.nav.camera = ryucad::view::orbit(&c, c.target, 0.02 * f64::from(i), 0.0);
        h.step();
    }
    assert_eq!(counts(&h).0, was.0, "turning");
    let rect = h.state().opened().view.rect;
    for i in 0..10 {
        h.hover_at(rect.center() + egui::vec2(20.0 * i as f32 - 100.0, 0.0));
        h.step();
    }
    assert_eq!(counts(&h).0, was.0, "the pointer moving");
    // A tile's list handed back is as still.
    let lit = std::sync::Arc::new(vec![("frame/b1".to_owned(), [0.0, 0.8, 0.0])]);
    h.state_mut().opened_mut().ws.model.lit = lit.clone();
    h.run_steps(2);
    let was = counts(&h);
    for _ in 0..10 {
        h.state_mut().opened_mut().ws.model.lit = lit.clone();
        h.step();
    }
    assert_eq!(counts(&h), was, "the same list again");
    h.state_mut().opened_mut().ws.model.lit = Default::default();
    select(&mut h, &["frame/b1"]);
    assert!(counts(&h).0 > was.0, "another selection");
}

/// A 40 mm case round a 12 mm peg, as assembly `unit`, loaded.
fn case_and_peg() -> (Project, Harness<'static, App>) {
    let p = Project::named("case-and-peg");
    for (part, kind, params, origin) in [
        ("case", "box", &["x=40", "y=40", "z=40"][..], "-20,-20,-20"),
        ("peg", "cylinder", &["radius=6", "height=12"], "0,0,-6"),
    ] {
        p.ok(&["part", "create", part]);
        let mut args = vec!["feature", "add", part, kind, "--id", "body"];
        params.iter().for_each(|x| args.extend(["--param", x]));
        args.extend(["--origin", origin]);
        p.ok(&args);
    }
    p.ok(&["part", "create", "unit", "--assembly"]);
    for part in ["case", "peg"] {
        p.ok(&[
            "feature", "add", "unit", "instance", "--id", part, "--of", part,
        ]);
    }
    let mut h = window(&p);
    frames(&mut h, |a| match &a.screen {
        ryucad_app::ui::app::Screen::Opened(o) => o.ws.idle() && o.ws.model.drawn().count() == 2,
        _ => false,
    });
    h.step();
    (p, h)
}

/// The viewport's pixels, the pointer resting over its corner, where
/// nothing is, once the window is still.
fn viewport_pixels(h: &mut Harness<'static, App>) -> Vec<[u8; 4]> {
    let rect = h.state().opened().view.rect;
    h.event(egui::Event::PointerMoved(
        rect.left_bottom() + egui::vec2(8.0, -8.0),
    ));
    frames(h, |a| a.opened().ws.idle());
    h.run_steps(3);
    let ppp = h.ctx.pixels_per_point();
    let mid = egui::Rect::from_center_size(rect.center(), rect.size() * 0.5) * ppp;
    let img = h.render().unwrap();
    let mut out = Vec::new();
    for y in mid.min.y as u32..mid.max.y as u32 {
        for x in mid.min.x as u32..mid.max.x as u32 {
            out.push(img.get_pixel(x, y).0);
        }
    }
    out
}

/// Whether the status line says the window is in X-ray.
fn says_xray(h: &Harness<'static, App>) -> bool {
    use egui_kittest::kittest::NodeT;
    h.query_all_by_role(egui::accesskit::Role::Label)
        .any(|n| NodeT::accesskit_node(&n).value().as_deref() == Some("X-ray"))
}

/// Design 1838: X over the view shows the peg inside its case and says
/// so; X again puts back the picture that was there. The menu does it
/// too, and an agent.
#[test]
fn x_shows_the_inside() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = case_and_peg();
    let on = |h: &Harness<'static, App>| h.state().opened().ws.model.xray;
    let plain = viewport_pixels(&mut h);
    assert!(!says_xray(&h));
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert!(on(&h), "at once, before the daemon answers");
    let xray = viewport_pixels(&mut h);
    assert!(says_xray(&h));
    let changed = plain.iter().zip(&xray).filter(|(a, b)| a != b).count();
    assert!(changed > plain.len() / 20, "{changed} of {}", plain.len());
    // The peg is what a case with nothing in it wouldn't show.
    p.ok(&["hide", "unit/peg"]);
    frames(&mut h, |a| a.opened().ws.model.hidden.len() == 1);
    let empty = viewport_pixels(&mut h);
    let peg = empty.iter().zip(&xray).filter(|(a, b)| a != b).count();
    assert!(peg > 100, "{peg} pixels of the peg");
    p.ok(&["show", "--all"]);
    frames(&mut h, |a| a.opened().ws.model.hidden.is_empty());
    let me = h.state().opened().ws.me().to_owned();
    let told = |p: &Project| {
        let all = p.ok(&["participants"])["participants"].clone();
        (all.as_array().unwrap().iter())
            .find(|x| x["id"] == me.as_str())
            .unwrap()["xray"]
            .clone()
    };
    assert_eq!(told(&p), true);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert!(
        viewport_pixels(&mut h) == plain,
        "the picture that was there"
    );
    assert!(!says_xray(&h));
    assert_eq!(told(&p), false);
    menu(&mut h, "View", "X-ray");
    frames(&mut h, |a| a.opened().ws.model.xray && a.opened().ws.idle());
    p.ok(&["xray", "off"]);
    frames(&mut h, |a| !a.opened().ws.model.xray);
    p.ok(&["xray", "on"]);
    frames(&mut h, |a| a.opened().ws.model.xray);
}

/// X-ray lasts: Esc clears the selection, not X-ray, and another part
/// opens in it. X works in the Markup bar, two quick presses end where
/// they began, and an x typed in a field is an x.
#[test]
fn x_ray_stays_until_x_again() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = case_and_peg();
    let on = |h: &Harness<'static, App>| h.state().opened().ws.model.xray;
    viewport_pixels(&mut h);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert!(!on(&h));
    // Never on again, whatever comes back from the first.
    let t = Instant::now();
    while !h.state().opened().ws.idle() || t.elapsed() < Duration::from_millis(300) {
        h.step();
        assert!(!on(&h), "an older answer undid the last press");
        std::thread::sleep(Duration::from_millis(2));
    }
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    frames(&mut h, |a| a.opened().ws.idle());
    h.state_mut()
        .opened_mut()
        .ws
        .select(vec!["unit/peg".into()], ryucad::live::SelectMode::Replace);
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.myself().is_some_and(|m| m.selection.is_empty())
    });
    assert!(on(&h), "Esc left X-ray");
    p.ok(&["focus", "case"]);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.model.focus.as_deref() == Some("case") && ws.idle()
    });
    assert!(on(&h), "another part");
    // Typed in the tree's search, it is a letter.
    h.get_by_label("Search tree").focus();
    h.run_steps(2);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    h.event(egui::Event::Text("x".into()));
    h.run_steps(2);
    assert!(on(&h), "typing turned it off");
    assert_eq!(h.state().opened().view.tree.query, "x");
    // And while marking up, X looks inside as ever.
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.ctx.memory_mut(|m| {
        if let Some(f) = m.focused() {
            m.surrender_focus(f);
        }
    });
    h.get_by_label("Markup").click();
    waited(&mut h, "the bar", |a| {
        a.opened().ws.annotations.markup.is_some()
    });
    viewport_pixels(&mut h);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert!(!on(&h), "X in the Markup bar");
}

/// Issue #2518: in X-ray the part whose row is chosen in the tree is
/// solid, as a selected one is, until another row or nothing is chosen.
/// The row stays the window's own: nobody's selection changes, and with
/// X-ray off it draws nothing it didn't.
#[test]
fn in_x_ray_a_row_chosen_in_the_tree_is_solid() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = case_and_peg();
    // A sub-assembly's row covers all under it.
    p.ok(&["part", "create", "rig", "--assembly"]);
    for (id, of) in [("inner", "unit"), ("post", "peg")] {
        p.ok(&["feature", "add", "rig", "instance", "--id", id, "--of", of]);
    }
    p.ok(&["focus", "rig"]);
    frames(&mut h, |a| {
        let o = a.opened();
        o.ws.idle() && o.ws.model.focus.as_deref() == Some("rig") && o.ws.model.drawn().count() == 3
    });
    h.run_steps(3);
    let opening = h.state().opened().view.nav.camera.clone();
    let (case, peg, post) = ("inner/case/body", "inner/peg/body", "post/body");
    let glass = |h: &mut Harness<'static, App>| -> Vec<String> {
        let o = h.state_mut().opened_mut();
        let g = o.view.glass(&o.ws);
        let mut out: Vec<String> = (o.ws.model.drawn())
            .filter(|(k, ..)| g.is(k))
            .map(|(k, ..)| k.1.clone())
            .collect();
        out.sort();
        out
    };
    let row = |h: &mut Harness<'static, App>, id: &str| {
        h.get_by(|n| n.label().is_some_and(|l| l.starts_with(&format!("{id} ("))))
            .click();
        let want = Some(("rig".to_owned(), id.to_owned()));
        frames(h, |a| {
            a.opened().view.chosen == want && a.opened().ws.idle()
        });
        h.run_steps(2);
    };
    let x = |h: &mut Harness<'static, App>, on: bool| {
        viewport_pixels(h);
        hooked(h, egui::Key::X, egui::Modifiers::NONE);
        frames(h, |a| {
            a.opened().ws.model.xray == on && a.opened().ws.idle()
        });
    };

    // Chosen before X-ray comes on: solid at once. Nothing is glass, or
    // worked out for a row, before.
    row(&mut h, "inner");
    assert_eq!(glass(&mut h), [""; 0]);
    viewport_pixels(&mut h);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert_eq!(glass(&mut h), [post], "at once");
    frames(&mut h, |a| a.opened().ws.idle());

    // Kept, not worked out each frame.
    let kept = |h: &mut Harness<'static, App>| {
        let o = h.state_mut().opened_mut();
        o.view.glass(&o.ws)
    };
    let was = kept(&mut h);
    h.run_steps(5);
    assert!(std::sync::Arc::ptr_eq(&was, &kept(&mut h)));

    // Another row: the first is glass again. Nobody's selection changed.
    row(&mut h, "post");
    assert_eq!(glass(&mut h), [case, peg]);
    let all = p.ok(&["participants"])["participants"].clone();
    for who in all.as_array().unwrap() {
        let selected = who["selection"].as_array().map_or(0, Vec::len);
        assert_eq!(selected, 0, "{who}");
    }

    // A selection elsewhere: both are solid.
    let select = |h: &mut Harness<'static, App>, r: &str| {
        (h.state_mut().opened_mut().ws).select(vec![r.into()], ryucad::live::SelectMode::Replace);
        frames(h, |a| a.opened().ws.idle());
        h.run_steps(2);
    };
    select(&mut h, "rig/inner/peg");
    assert_eq!(glass(&mut h), [case]);
    // Esc lets go of both.
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| {
        let o = a.opened();
        o.view.chosen.is_none() && o.ws.idle() && o.ws.myself().unwrap().selection.is_empty()
    });
    assert_eq!(glass(&mut h), [case, peg, post]);
    // So does a click where nothing is, seen from where the whole rig is in
    // view: choosing a row framed it.
    row(&mut h, "post");
    h.state_mut().opened_mut().view.nav.camera = opening;
    h.run_steps(2);
    assert_eq!(glass(&mut h), [case, peg]);
    let space = h.state().opened().view.rect.left_bottom() + egui::vec2(8.0, -8.0);
    click(&h, space);
    frames(&mut h, |a| a.opened().view.chosen.is_none());
    assert_eq!(glass(&mut h), [case, peg, post]);

    // Drawn so: a solid part where a see-through one was. The camera is
    // held, since choosing a row frames it.
    let camera = h.state().opened().view.nav.camera.clone();
    let all_glass = viewport_pixels(&mut h);
    h.state_mut().opened_mut().view.chosen = Some(("rig".into(), "inner".into()));
    let solid = viewport_pixels(&mut h);
    assert_eq!(h.state().opened().view.nav.camera, camera);
    let changed = all_glass.iter().zip(&solid).filter(|(a, b)| a != b).count();
    assert!(changed > solid.len() / 20, "{changed} of {}", solid.len());

    // A hidden part's row doesn't show it.
    p.ok(&["hide", "rig/post"]);
    frames(&mut h, |a| a.opened().ws.model.hidden.len() == 1);
    row(&mut h, "post");
    assert_eq!(h.state().opened().ws.model.hidden.len(), 1);
    assert_eq!(h.state().opened().ws.model.drawn().count(), 2);
    assert_eq!(glass(&mut h), [case, peg]);

    // X-ray off, a chosen row makes nothing glass.
    x(&mut h, false);
    assert_eq!(glass(&mut h), [""; 0]);
}

/// The items of the menu opened by a right click at `at`, or on the
/// tree's `row`; the menu stays open.
fn menu_items(h: &mut Harness<'static, App>, on: Result<egui::Pos2, &str>) -> Vec<String> {
    use egui_kittest::kittest::NodeT;
    match on {
        Ok(pos) => {
            right_click(h, pos);
        }
        Err(row) => h.get_by_label(row).click_secondary(),
    }
    h.run_steps(5);
    let menu = (h.query_all_by_role(egui::accesskit::Role::Menu).last()).expect("a menu");
    (menu.query_all_by_role(egui::accesskit::Role::Button))
        .filter_map(|n| NodeT::accesskit_node(&n).label())
        .collect()
}

/// Design 1838: a part is made see-through, and solid again, from its row
/// and from the model; the menu lists the one that changes something, and
/// Make everything solid only while there is something to make so.
#[test]
fn a_part_is_made_see_through_and_solid_again() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    const THROUGH: &str = "Make see-through";
    const SOLID: &str = "Make solid";
    const ALL: &str = "Make everything solid";
    let (p, mut h) = case_and_peg();
    let has = |items: &[String], want: &str| items.iter().any(|i| i.starts_with(want));
    let through = |h: &mut Harness<'static, App>, want: &[&str]| {
        let t = Instant::now();
        while !h.state().opened().ws.idle()
            || !(h.state().opened().ws.model.see_through.iter()).eq(want)
        {
            assert!(t.elapsed() < Duration::from_secs(30), "never {want:?}");
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.run_steps(2);
    };
    let close = |h: &mut Harness<'static, App>| {
        h.key_press(egui::Key::Escape);
        h.run_steps(3);
    };
    // A corner of the view, where nothing is, and a face of the case away
    // from the peg behind it.
    let rect = h.state().opened().view.rect;
    let space = rect.left_bottom() + egui::vec2(8.0, -8.0);
    let plain = viewport_pixels(&mut h);
    let face = on_screen(&h, [0.017, -0.02, -0.017]);

    let items = menu_items(&mut h, Ok(space));
    assert!(
        has(&items, "Show everything") && !has(&items, ALL),
        "{items:?}"
    );
    close(&mut h);
    // From the model: the face clicked means its part.
    let items = menu_items(&mut h, Ok(face));
    assert!(has(&items, THROUGH) && !has(&items, SOLID), "{items:?}");
    context_item(&mut h, THROUGH);
    through(&mut h, &["unit/case"]);
    let glass = viewport_pixels(&mut h);
    let changed = plain.iter().zip(&glass).filter(|(a, b)| a != b).count();
    assert!(changed > plain.len() / 20, "{changed} of {}", plain.len());
    p.ok(&["hide", "unit/peg"]);
    frames(&mut h, |a| a.opened().ws.model.hidden.len() == 1);
    let empty = viewport_pixels(&mut h);
    let peg = empty.iter().zip(&glass).filter(|(a, b)| a != b).count();
    assert!(peg > 100, "{peg} pixels of the peg");
    p.ok(&["show", "--all"]);
    frames(&mut h, |a| a.opened().ws.model.hidden.is_empty());
    // Selected, it stays see-through, and turns the selection's colour.
    (h.state_mut().opened_mut().ws)
        .select(vec!["unit/case".into()], ryucad::live::SelectMode::Replace);
    let chosen = viewport_pixels(&mut h);
    let blue = |px: &[[u8; 4]]| {
        let sum = |k: usize| px.iter().map(|c| i64::from(c[k])).sum::<i64>();
        sum(2) - sum(0)
    };
    assert!(blue(&chosen) > blue(&glass), "tinted blue");
    let peg = chosen.iter().zip(&plain).filter(|(a, b)| a != b).count();
    assert!(peg > plain.len() / 20, "still see-through");
    (h.state_mut().opened_mut().ws).select(Vec::new(), ryucad::live::SelectMode::Replace);
    assert!(viewport_pixels(&mut h) == glass);
    // Again from the model, it is made solid.
    let items = menu_items(&mut h, Ok(face));
    assert!(!has(&items, THROUGH) && has(&items, SOLID), "{items:?}");
    context_item(&mut h, SOLID);
    through(&mut h, &[]);
    assert!(viewport_pixels(&mut h) == plain);

    // From the tree, a sub-assembly's row means all of it.
    p.ok(&["part", "create", "pair", "--assembly"]);
    for (id, x) in [("u1", "0,0,0"), ("u2", "60,0,0")] {
        p.ok(&[
            "feature", "add", "pair", "instance", "--id", id, "--of", "unit", "--origin", x,
        ]);
    }
    p.ok(&["focus", "pair"]);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.model.focus.as_deref() == Some("pair") && ws.idle() && ws.model.drawn().count() == 4
    });
    common::expand_all(&mut h);
    let row = "u1 (unit @ working)";
    let items = menu_items(&mut h, Err(row));
    assert!(has(&items, THROUGH) && !has(&items, SOLID), "{items:?}");
    context_item(&mut h, THROUGH);
    through(&mut h, &["pair/u1/case", "pair/u1/peg"]);
    let items = menu_items(&mut h, Err(row));
    assert!(!has(&items, THROUGH) && has(&items, SOLID), "{items:?}");
    close(&mut h);
    // One of its parts solid again: some of it is still to be made so.
    p.ok(&["see-through", "--solid", "pair/u1/peg"]);
    through(&mut h, &["pair/u1/case"]);
    let items = menu_items(&mut h, Err(row));
    assert!(has(&items, THROUGH) && !has(&items, SOLID), "{items:?}");
    close(&mut h);
    // Everything solid, from the space round the model and the View menu.
    let items = menu_items(&mut h, Ok(space));
    assert!(has(&items, ALL), "{items:?}");
    context_item(&mut h, ALL);
    through(&mut h, &[]);
    p.ok(&["see-through", "pair/u2"]);
    through(&mut h, &["pair/u2/case", "pair/u2/peg"]);
    menu(&mut h, "View", ALL);
    through(&mut h, &[]);

    // The only see-through part deleted: nothing to make solid.
    p.ok(&["focus", "unit"]);
    p.ok(&["see-through", "unit/case"]);
    through(&mut h, &["unit/case"]);
    p.ok(&["feature", "delete", "unit", "case"]);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.model.focus.as_deref() == Some("unit") && ws.idle() && ws.model.drawn().count() == 1
    });
    assert_eq!(h.state().opened().ws.model.see_through.len(), 1);
    let items = menu_items(&mut h, Ok(space));
    assert!(!has(&items, ALL), "{items:?}");
    close(&mut h);
    let left = viewport_pixels(&mut h);
    p.ok(&["see-through", "--all-solid"]);
    through(&mut h, &[]);
    assert!(viewport_pixels(&mut h) == left, "the ordinary picture");
}

/// Design 1838: with the case made see-through, the pointer finds the peg
/// inside it, a click selects it and Tab hides it; beside the peg, the
/// case. In X-ray it finds the peg too (#2527).
#[test]
fn a_click_goes_through_a_see_through_case() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = case_and_peg();
    let middle = h.state().opened().view.rect.center();
    let beside = on_screen(&h, [0.017, -0.02, -0.017]);
    let hovers = |h: &mut Harness<'static, App>, at: egui::Pos2| {
        h.event(egui::Event::PointerMoved(at));
        h.run_steps(2);
        let hover = h.state().opened().view.hover.clone();
        hover.map(|x| x.feature).unwrap_or_default()
    };
    assert_eq!(hovers(&mut h, middle), "case/body");
    // The pointer still: what is under it changes with the glass.
    p.ok(&["see-through", "unit/case"]);
    frames(&mut h, |a| {
        let o = a.opened();
        (o.view.hover.as_ref()).is_some_and(|x| x.feature == "peg/body")
    });
    assert_eq!(hovers(&mut h, beside), "case/body");
    assert_eq!(hovers(&mut h, middle), "peg/body");
    click(&h, middle);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        let me = ws.myself().map(|m| m.selection.clone()).unwrap_or_default();
        ws.idle() && me.len() == 1 && me[0].starts_with("unit/peg/body/")
    });
    // X-ray: the peg, being inside.
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert_eq!(hovers(&mut h, middle), "peg/body");
    assert_eq!(hovers(&mut h, beside), "case/body");
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    assert_eq!(hovers(&mut h, middle), "peg/body");
    hooked(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
    frames(&mut h, |a| {
        hidden(a) == ["unit/peg"] && a.opened().ws.idle()
    });
    assert_eq!(hovers(&mut h, middle), "case/body");
}

/// Issue #2527: in X-ray a click takes the peg inside its case; again in
/// the same place the case, and round. Moving the pointer, turning the
/// view or selecting something else begins anew, and with X-ray off a
/// click again takes what it took.
#[test]
fn in_x_ray_clicking_again_goes_on_to_the_next_part() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (_p, mut h) = case_and_peg();
    let middle = h.state().opened().view.rect.center();
    let took = |h: &mut Harness<'static, App>, at: egui::Pos2| -> String {
        click(h, at);
        h.run_steps(2);
        frames(h, |a| a.opened().ws.idle());
        let o = h.state().opened();
        let me = &o.ws.myself().unwrap().selection;
        assert_eq!(me.len(), 1, "{me:?}");
        // What lights up is what was taken, while the pointer rests.
        assert_eq!(o.view.hover.as_ref().unwrap().entity, me[0]);
        me[0].split('/').nth(1).unwrap().to_owned()
    };
    assert_eq!(
        [took(&mut h, middle), took(&mut h, middle)],
        ["case", "case"]
    );
    h.key_press(egui::Key::Escape);
    viewport_pixels(&mut h);
    hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
    frames(&mut h, |a| a.opened().ws.idle());
    let round = [0, 1, 2, 3].map(|_| took(&mut h, middle));
    assert_eq!(round, ["peg", "case", "peg", "case"]);
    // Esc, and it begins anew.
    h.key_press(egui::Key::Escape);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.myself().unwrap().selection.is_empty()
    });
    assert_eq!(took(&mut h, middle), "peg");
    // Moved a little over the peg: the peg again, not the next.
    assert_eq!(took(&mut h, middle + egui::vec2(8.0, 0.0)), "peg");
    // Back over the middle, the peg lights up.
    h.event(egui::Event::PointerMoved(middle));
    h.run_steps(2);
    let on = h.state().opened().view.hover.clone().unwrap();
    assert_eq!(on.feature, "peg/body");
    // Whole bodies picked, the rows go round too.
    h.state_mut().opened_mut().view.filter.bodies = true;
    h.key_press(egui::Key::Escape);
    h.run_steps(3);
    let mut row = || {
        click(&h, middle);
        h.run_steps(3);
        h.state().opened().view.chosen.clone().unwrap().1
    };
    assert_eq!([row(), row(), row()], ["peg", "case", "peg"]);
}

/// After a click, Tab hides what it took and the pointer, at rest, finds
/// the next part, which Tab hides in turn: in X-ray too, where the click
/// could be followed by another (#2527).
#[test]
fn after_a_click_tab_goes_on_through_the_parts() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    for xray in [false, true] {
        let (_p, mut h) = case_and_peg();
        let middle = h.state().opened().view.rect.center();
        h.event(egui::Event::PointerMoved(middle));
        viewport_pixels(&mut h);
        if xray {
            hooked(&mut h, egui::Key::X, egui::Modifiers::NONE);
        }
        h.run_steps(3);
        assert_eq!(h.state().opened().ws.model.xray, xray);
        click(&h, middle);
        h.run_steps(3);
        frames(&mut h, |a| a.opened().ws.idle());
        let order = if xray {
            ["peg", "case"]
        } else {
            ["case", "peg"]
        };
        let hovered = |h: &Harness<'static, App>| {
            let hover = h.state().opened().view.hover.as_ref();
            hover.map(|x| x.feature.trim_end_matches("/body").to_owned())
        };
        for next in [Some(order[0]), Some(order[1]), None] {
            assert_eq!(hovered(&h).as_deref(), next, "X-ray {xray}");
            hooked(&mut h, egui::Key::Tab, egui::Modifiers::NONE);
            h.run_steps(5);
            frames(&mut h, |a| a.opened().ws.idle());
            h.run_steps(5);
        }
    }
}

/// Design 1838: an exploded see-through part is glass where the explode
/// puts it, and the pointer finds it there.
#[test]
fn exploded_glass_is_drawn_where_it_moved() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let (p, mut h) = case_and_peg();
    p.ok(&[
        "explode",
        "save",
        "unit",
        "apart",
        "--steps",
        r#"[{"instances": ["case"], "translate": [0, 0, 60]}]"#,
    ]);
    p.ok(&["explode", "show", "apart", "--part", "unit"]);
    frames(&mut h, |a| {
        let ws = &a.opened().ws;
        ws.idle() && ws.assembly.explodes.shown.is_some()
    });
    {
        let o = h.state_mut().opened_mut();
        o.view.fit(&mut o.ws, None);
    }
    // The camera's turn ends.
    let mut last = h.state().opened().view.nav.camera.clone();
    let t = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        h.run_steps(3);
        let now = h.state().opened().view.nav.camera.clone();
        if now == last {
            break;
        }
        last = now;
        assert!(t.elapsed() < Duration::from_secs(30), "never still");
    }
    // The colour where the case went, and where the peg stayed: on their
    // front faces, clear of the explode's dashed trail between them.
    let look = |h: &mut Harness<'static, App>| {
        viewport_pixels(h);
        let ppp = h.ctx.pixels_per_point();
        let at = [[0.0, -0.02, 0.06], [0.0, -0.006, 0.0]].map(|q| on_screen(h, q) * ppp);
        let img = h.render().unwrap();
        at.map(|p| img.get_pixel(p.x as u32, p.y as u32).0)
    };
    let apart = |a: [u8; 4], b: [u8; 4]| (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap();
    let solid = look(&mut h);
    p.ok(&["see-through", "unit/case"]);
    frames(&mut h, |a| a.opened().ws.model.see_through.len() == 1);
    let glass = look(&mut h);
    let moved = on_screen(&h, [0.0, 0.0, 0.06]);
    h.event(egui::Event::PointerMoved(moved));
    h.run_steps(2);
    let hover = h.state().opened().view.hover.clone().map(|x| x.feature);
    assert_eq!(hover.as_deref(), Some("case/body"));
    p.ok(&["hide", "unit/case"]);
    frames(&mut h, |a| hidden(a).len() == 1);
    let gone = look(&mut h);
    assert!(apart(solid[0], glass[0]) > 10, "{solid:?} then {glass:?}");
    assert!(apart(gone[0], glass[0]) > 3, "{gone:?} then {glass:?}");
    assert!(apart(solid[1], glass[1]) < 3 && apart(gone[1], glass[1]) < 3);
}

/// Design 1838: what is see-through follows the session, and what is
/// selected or highlighted stays solid in X-ray; the pointer and what a
/// tile lights up change nothing.
#[test]
fn what_is_glass_follows_the_session() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    // Whether each bolt is glass now.
    let glass = |h: &mut Harness<'static, App>| {
        let o = h.state_mut().opened_mut();
        let g = o.view.glass(&o.ws);
        ["b1/shank", "b2/shank"].map(|b| g.is(&("frame".into(), b.into())))
    };
    let until = |h: &mut Harness<'static, App>, want: [bool; 2]| {
        let t = Instant::now();
        while glass(h) != want {
            assert!(t.elapsed() < Duration::from_secs(30), "never {want:?}");
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert_eq!(glass(&mut h), [false; 2]);
    let made = h.state().opened().ws.model.generation;
    p.ok(&["xray", "on"]);
    until(&mut h, [true; 2]);
    // The pointer over a bolt, and one lit by a tile: still glass.
    over_body(&mut h, "b2/shank");
    let lit = vec![("frame/b1".to_owned(), [0.0, 0.8, 0.0])];
    h.state_mut().opened_mut().ws.model.lit = std::sync::Arc::new(lit);
    h.run_steps(2);
    assert_eq!(glass(&mut h), [true; 2]);
    p.ok(&["highlight", "frame/b2"]);
    until(&mut h, [true, false]);
    p.ok(&["highlight", "--clear"]);
    until(&mut h, [true; 2]);
    h.state_mut()
        .opened_mut()
        .ws
        .select(vec!["frame/b1".into()], ryucad::live::SelectMode::Replace);
    until(&mut h, [false, true]);
    // See-through by hand: glass though it is selected, and out of X-ray.
    p.ok(&["see-through", "frame/b1"]);
    until(&mut h, [true; 2]);
    p.ok(&["xray", "off"]);
    until(&mut h, [true, false]);
    p.ok(&["see-through", "--all-solid"]);
    until(&mut h, [false; 2]);
    // The same meshes throughout: nothing was built or fetched again.
    assert_eq!(h.state().opened().ws.model.generation, made);
}

/// The last paint wins, whole instance or face.
#[test]
fn the_last_paint_wins_whole_or_face() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let p = two_bolts();
    let mut h = window(&p);
    both_bolts(&mut h);
    // The face of b1 in the middle of its picture.
    let face = {
        let o = h.state().opened();
        let mesh = o.ws.model.meshes[&("frame".to_owned(), "b1/shank".to_owned())]
            .mesh
            .as_ref()
            .unwrap();
        let picker = ryucad_app::core::pick::Picker::new(&o.ws.model);
        let (lo, hi) = picker
            .body_bounds(&("frame".into(), "b1/shank".into()))
            .unwrap();
        let mid = [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0);
        let rect = o.view.rect;
        let aspect = f64::from(rect.width() / rect.height());
        let pr = ryucad_app::core::nav::Projector::new(&o.view.nav.camera, aspect, mid, 0.05);
        let at = on_screen(&h, mid) - rect.min;
        let hit = picker
            .pick(
                &pr,
                [f64::from(rect.width()), f64::from(rect.height())],
                [f64::from(at.x), f64::from(at.y)],
            )
            .expect("b1 is there");
        let name = hit.entity.rsplit('/').next().unwrap().to_owned();
        assert!(
            (mesh.faces.iter()).any(|f| ryucad::mesh::name_hex(&f.name) == name),
            "a face: {}",
            hit.entity
        );
        hit.entity.clone()
    };
    let paint = |h: &mut Harness<'static, App>, refs: &[(&str, [f32; 3])]| {
        let lit = refs.iter().map(|(r, c)| ((*r).to_owned(), *c)).collect();
        h.state_mut().opened_mut().ws.model.lit = std::sync::Arc::new(lit);
        h.run_steps(2);
        colour_over(h, "b1/shank")
    };
    let green = |c: [u8; 3]| c[1] > c[0].saturating_add(40) && c[1] > c[2].saturating_add(40);
    let red = |c: [u8; 3]| c[0] > c[1].saturating_add(40) && c[0] > c[2].saturating_add(40);
    let (g, r) = ([0.0, 0.8, 0.0], [0.8, 0.0, 0.0]);
    let c = paint(&mut h, &[(&face, g)]);
    assert!(green(c), "the face alone: {c:?}");
    let c = paint(&mut h, &[(&face, g), ("frame/b1", r)]);
    assert!(red(c), "then the whole bolt: {c:?}");
    let c = paint(&mut h, &[("frame/b1", r), (&face, g)]);
    assert!(green(c), "the bolt, then the face: {c:?}");
    let c = paint(&mut h, &[("frame/b1", r), ("frame/b1", g)]);
    assert!(green(c), "the bolt twice: {c:?}");
    // A selected face under a lit bolt, and over a chosen feature's.
    h.state_mut()
        .opened_mut()
        .ws
        .select(vec![face.clone()], ryucad::live::SelectMode::Replace);
    let c = paint(&mut h, &[("frame/b1", r)]);
    assert!(red(c), "lit over the selection: {c:?}");
}

/// The person closes the window: whether it went, or was held.
fn close(h: &mut Harness<'static, App>) -> bool {
    let root = h.input_mut().viewports.entry(egui::ViewportId::ROOT);
    root.or_default().events.push(egui::ViewportEvent::Close);
    h.step();
    let root = &h.output().viewport_output[&egui::ViewportId::ROOT];
    !root.commands.contains(&egui::ViewportCommand::CancelClose)
}

/// Steps frames until the window closes itself, 30 s at most.
#[track_caller]
fn closes_itself(h: &mut Harness<'static, App>) {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        let root = &h.output().viewport_output[&egui::ViewportId::ROOT];
        if root.commands.contains(&egui::ViewportCommand::Close) {
            assert!(close(h));
            return;
        }
        assert!(Instant::now() < end, "never closed");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Steps frames until the person is asked about the unanswered write.
#[track_caller]
fn asked(h: &mut Harness<'static, App>) {
    let end = Instant::now() + Duration::from_secs(30);
    while h.query_by_label(ryu_app::closing::TITLE).is_none() {
        assert!(Instant::now() < end, "never asked");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.step();
}

/// A window whose undo of an agent's edit (radius 5 mm) is unanswered,
/// another process having the project's lock.
fn unanswered() -> (Project, Harness<'static, App>, ryu_session::lock::Held) {
    let p = Project::new().with_part();
    let mut h = window(&p);
    frames(&mut h, loaded);
    p.ok(&["feature", "edit", "p", "boss", "--param", "radius=5"]);
    let edit = |a: &App| {
        let entries = &a.opened().ws.activity.entries;
        let e = entries.iter().find(|e| e["method"] == "feature.edit");
        e.and_then(|e| e["seq"].as_u64())
    };
    frames(&mut h, |a| edit(a).is_some());
    let held = ryu_session::lock::try_take::<ryucad::Cad>(&p.root, "import").unwrap();
    let held = held.expect("nobody else has it");
    let seq = edit(h.state());
    h.state_mut().opened_mut().ws.undo(seq);
    (p, h, held)
}

/// #2628: an undo sent just before the window closes or leaves its project,
/// while another process has the project's lock: it says it isn't saved,
/// and goes once it is, or at once if the person says so.
#[test]
fn a_window_waits_for_an_edit_sent_just_before_it_closes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let radius =
        |p: &Project| p.ok(&["feature", "show", "p", "boss"])["params"]["radius"]["value"].clone();
    // It waits, and closes by itself.
    let (p, mut h, held) = unanswered();
    assert!(!close(&mut h), "held for the undo");
    asked(&mut h);
    drop(held);
    closes_itself(&mut h);
    assert_eq!(radius(&p), "3 mm");
    // Told to close anyway.
    let (p, mut h, held) = unanswered();
    assert!(!close(&mut h));
    asked(&mut h);
    h.get_by_label(&ryu_app::closing::leave(1)).click();
    closes_itself(&mut h);
    assert_eq!(radius(&p), "5 mm", "the lock is still held");
    drop(held);
    // Told to stay: it does, and the undo is made.
    let (p, mut h, held) = unanswered();
    assert!(!close(&mut h));
    asked(&mut h);
    h.get_by_label(ryu_app::closing::STAY).click();
    h.step();
    drop(held);
    frames(&mut h, |a| {
        let undo = |e: &serde_json::Value| e["kind"] == "undo";
        a.opened().ws.activity.entries.iter().any(undo)
    });
    assert!(h.query_by_label(ryu_app::closing::TITLE).is_none());
    assert_eq!(radius(&p), "3 mm");
    // Another project in the same window waits the same.
    let (p, mut h, held) = unanswered();
    let other = Project::named("other");
    h.state_mut().go(&other.root);
    asked(&mut h);
    assert_eq!(h.state().opened().ws.root, p.root);
    drop(held);
    frames(&mut h, |a| a.opened().ws.root == other.root);
    assert_eq!(radius(&p), "3 mm");
}
