//! The window against real daemons (design 519, Testing approach): a
//! sheet opened from the navigator, a pick read by the agent, an agent's
//! show followed, a finding's Show, and Undo, over the sensor breakout.

mod common;

use common::{agent, breakout, cli, daemon, gpu, one_at_a_time, shared};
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

/// Steps frames until `done` holds, 30 s at most.
#[track_caller]
fn frames(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !done(h.state()) {
        assert!(Instant::now() < end, "the window never got there");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn shown(a: &App) -> Option<(String, String)> {
    let s = a.opened()?.scene.as_ref()?;
    Some((s.block.clone(), s.sheet.clone()))
}

/// The screen point of an owner's box's middle on the canvas.
fn on_sheet(h: &Harness<'static, App>, reference: &str) -> egui::Pos2 {
    let rect = h.get_by_label("Schematic sheet").rect();
    let w = h.state().opened().unwrap();
    let sc = w.scene.as_ref().unwrap();
    let b = sc.owners[sc.owner(reference).unwrap()].boxed.unwrap();
    let cam = w.camera.unwrap();
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let q = cam.to_screen([(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0], px);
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

/// The band says what is open, at the window's right (ryucad 59.A).
#[test]
fn the_band_names_what_is_open() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("band");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    h.step();
    let name = root.file_name().unwrap().to_string_lossy();
    h.get_by_label(&name);
    assert_eq!(h.state().title(), format!("{name} — ryueda"));
}

#[test]
fn a_sheet_opens_from_the_navigator() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("navigator");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some_and(|(b, _)| b == "breakout"));
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.nav.wanted_blocks().is_empty() && w.nav.design_ids().count() == 1)
    });
    h.step();
    h.get_by_label("s1 (sensor)").click();
    frames(&mut h, |a| shown(a).is_some_and(|(b, _)| b == "sensor"));
    assert_eq!(
        h.state().opened().unwrap().shown.layer.as_deref(),
        Some("s1")
    );
}

#[test]
fn a_pick_is_read_by_the_agent() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("pick");
    let mut h = window(&root);
    frames(&mut h, |a| {
        shown(a).is_some_and(|(b, _)| b == "breakout")
            && a.opened().is_some_and(|w| w.camera.is_some())
    });
    // The resistor's body is on the root block's sheet.
    let at = on_sheet(&h, "breakout/r1");
    click_at(&mut h, at);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.selection == ["breakout/r1"])
    });
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        h.step();
        let got = agent(&root, "selection.get", json!({}));
        if got["selection"] == json!(["breakout/r1"]) {
            break;
        }
        assert!(Instant::now() < end, "the agent never saw the pick: {got}");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Properties read the component.
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.props.as_ref())
            .is_some_and(|p| p.rows.iter().any(|(k, _)| k == "Designator"))
    });
}

#[test]
fn the_same_go_to_again_selects_after_another_pick() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("again");
    let mut h = window(&root);
    frames(&mut h, |a| {
        shown(a).is_some_and(|(b, _)| b == "breakout")
            && a.opened().is_some_and(|w| w.camera.is_some())
    });
    let props_of = |a: &App, r: &str| {
        a.opened().is_some_and(|w| {
            w.selection == [r]
                && w.props.as_ref().is_some_and(|p| {
                    p.reference == r && p.rows.iter().any(|(k, _)| k == "Designator")
                })
        })
    };
    h.state_mut().opened_mut().unwrap().go_to("breakout/r1");
    frames(&mut h, |a| props_of(a, "breakout/r1"));
    // Something else picked (the canvas's call; framed on R1, C2 may be
    // off it), the view left where it is.
    h.state_mut()
        .opened_mut()
        .unwrap()
        .pick(Some("breakout/c2".into()), false);
    frames(&mut h, |a| props_of(a, "breakout/c2"));
    let end = Instant::now() + Duration::from_secs(5);
    while agent(&root, "selection.get", json!({}))["selection"] != json!(["breakout/c2"]) {
        assert!(Instant::now() < end, "the pick never reached the session");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // The same Go to again: nothing moves, but R1 is selected again.
    h.state_mut().opened_mut().unwrap().go_to("breakout/r1");
    frames(&mut h, |a| props_of(a, "breakout/r1"));
}

#[test]
fn an_agent_shows_the_person_what_it_means() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("show");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    agent(&root, "view.show", json!({"ref": "sensor/c1"}));
    frames(&mut h, |a| {
        shown(a).is_some_and(|(b, _)| b == "sensor")
            && a.opened().is_some_and(|w| w.selection == ["sensor/c1"])
    });
    // ui.follow_shows off: the next show is left.
    h.state_mut().opened_mut().unwrap().follow_shows = false;
    agent(&root, "view.show", json!({"ref": "breakout/r1"}));
    for _ in 0..25 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(shown(h.state()).unwrap().0, "sensor");
}

#[test]
fn a_finding_s_show_frames_its_part() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("finding");
    // A resistor on no net: ERC finds its pins unconnected.
    agent(
        &root,
        "component.add",
        json!({"block": "breakout", "of": "r_4k7", "id": "r9"}),
    );
    let mut h = window(&root);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.findings.all().iter().any(|f| {
                f.refs
                    .iter()
                    .any(|r| w.nav.local(r).starts_with("breakout/r9"))
            })
        })
    });
    h.step();
    let w = h.state().opened().unwrap();
    let message = w
        .findings
        .all()
        .into_iter()
        .find(|f| {
            f.refs
                .iter()
                .any(|r| w.nav.local(r).starts_with("breakout/r9"))
        })
        .unwrap()
        .message;
    // The tile lays out only the rows in sight (#2594): scrolled as a
    // person would until the row's words are there, then into view.
    let over = h.get_by_label("Run check").rect().center() + egui::vec2(0.0, 40.0);
    h.hover_at(over);
    for _ in 0..200 {
        if h.query_all_by_label(&message).next().is_some() {
            break;
        }
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -40.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.step();
    }
    h.get_all_by_label(&message).next().unwrap().scroll_to_me();
    for _ in 0..10 {
        h.step();
    }
    let row = h.get_all_by_label(&message).next().unwrap().rect();
    h.get_all_by_label("Show")
        .find(|b| {
            (b.rect().center().y - row.center().y).abs() < 3.0 && b.rect().right() <= row.left()
        })
        .expect("the row's Show")
        .click();
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.selection.iter().any(|r| r.starts_with("breakout/r9")))
    });
}

#[test]
fn undo_goes_through_the_daemon() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("undo");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    let before = h
        .state()
        .opened()
        .unwrap()
        .scene
        .as_ref()
        .unwrap()
        .revision
        .clone();
    agent(
        &root,
        "component.edit",
        json!({"component": "breakout/r1", "value": "47k"}),
    );
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.scene.as_ref())
            .is_some_and(|s| s.revision != before)
    });
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.activity.first().is_some_and(|e| e.undo))
    });
    h.get_by_label("Undo").click();
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.scene.as_ref())
            .is_some_and(|s| s.revision == before)
    });
}

/// #2154: a toast's Undo undoes the change the toast names, though a newer
/// one could be undone, and goes with its toast: pressed again, it can't
/// take an older change nobody named.
#[test]
fn a_toasts_undo_takes_only_the_changes_it_names() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("undo-toast");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    let edit = |part: &str, value: &str| {
        agent(
            &root,
            "component.edit",
            json!({"component": part, "value": value}),
        );
    };
    let value = |part: &str| {
        agent(&root, "component.show", json!({"component": part}))["component"]["value"].clone()
    };
    let (r1, c2) = (value("breakout/r1"), value("breakout/c2"));
    let toasts = |a: &App| a.opened().map_or(0, |w| w.toasts.shown().len());
    // The entries undone, from the log's undos.
    let undone = || -> Vec<u64> {
        agent(&root, "activity.log", json!({}))["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == "undo")
            .map(|e| e["target"].as_u64().unwrap())
            .collect()
    };
    // An older change, whose toast is closed: never to be touched.
    edit("breakout/r1", "11k");
    frames(&mut h, |a| toasts(a) == 1);
    let id = h.state().opened().unwrap().toasts.shown()[0].id;
    h.state_mut().opened_mut().unwrap().toasts.close(id);
    // Two changes more than a batch (a second) apart, two toasts: the older
    // one's Undo first.
    std::thread::sleep(Duration::from_millis(1100));
    edit("breakout/r1", "12k");
    frames(&mut h, |a| toasts(a) == 1);
    std::thread::sleep(Duration::from_millis(1100));
    edit("breakout/c2", "13n");
    frames(&mut h, |a| {
        toasts(a) == 2
            && a.opened()
                .is_some_and(|w| w.activity.iter().filter(|e| e.undo).count() >= 3)
    });
    h.step();
    let all: Vec<egui::Rect> = h.get_all_by_label("Undo").map(|n| n.rect()).collect();
    assert_eq!(all.len(), 2, "one Undo a toast");
    let top = all
        .iter()
        .min_by(|a, b| a.top().total_cmp(&b.top()))
        .unwrap()
        .center();
    click_at(&mut h, top);
    frames(&mut h, |a| toasts(a) == 1);
    frames(&mut h, |_| undone().len() == 1);
    assert_eq!(value("breakout/r1"), json!("11k"), "the change it names");
    assert_eq!(value("breakout/c2"), json!("13n"), "not the newest");
    // The last toast's Undo pressed twice: it goes with its toast, and the
    // older change stays.
    for _ in 0..3 {
        h.step(); // the toasts' area settles at its new size
    }
    let last = h.get_by_label("Undo").rect().center();
    click_at(&mut h, last);
    click_at(&mut h, last);
    frames(&mut h, |a| toasts(a) == 0);
    frames(&mut h, |_| undone().len() == 2);
    for _ in 0..10 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(undone().len(), 2);
    assert_eq!(value("breakout/c2"), c2);
    assert_eq!(value("breakout/r1"), json!("11k"));
    assert_ne!(r1, json!("11k"));
    // A change undone elsewhere: its toast stays, without an Undo.
    edit("breakout/r2", "9k");
    frames(&mut h, |a| {
        toasts(a) == 1
            && a.opened()
                .is_some_and(|w| w.activity.iter().filter(|e| e.undo).count() == 2)
    });
    h.state_mut().opened_mut().unwrap().undo();
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.activity.iter().filter(|e| e.undo).count() == 1)
    });
    h.step();
    assert_eq!(toasts(h.state()), 1);
    assert_eq!(h.query_all_by_label("Undo").count(), 0);
}

/// `--smoke` on a project fresh from `ryueda init` draws its empty state at
/// once, `sheet` null (#1099), not a minute's wait reported as a fault.
#[test]
fn smoke_draws_a_project_with_no_design_at_once() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = shared().join("smoke-no-design");
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    cli(&root, &["init"]);
    let root = std::fs::canonicalize(root).unwrap();
    let start = Instant::now();
    let v = ryueda_app::ui::smoke::run_with(&root, daemon()).unwrap();
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "{:?}",
        start.elapsed()
    );
    assert_eq!(v["sheet"], serde_json::Value::Null);
    assert!(v["frame"]["drawn_pixels"].as_u64().unwrap() > 0, "{v}");
}

/// `--smoke` on a project of two designs draws the first (#1440), as
/// the window opens on it, not "the project has 2 designs: name one".
#[test]
fn smoke_draws_a_project_with_two_designs() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    // The breakout (design `board`) and a second design on its sensor
    // block, as an envelope board brings one (the e2e's `d` and `dp`).
    let root = breakout("smoke-two-designs");
    cli(
        &root,
        &[
            "design", "create", "Sensor", "--root", "sensor", "--id", "z2",
        ],
    );
    let v = ryueda_app::ui::smoke::run_with(&root, daemon()).unwrap();
    assert!(v["sheet"].is_string(), "{v}");
    assert!(v["frame"]["drawn_pixels"].as_u64().unwrap() > 0, "{v}");
}

/// Help › About ryueda names the build, the project and the adapter, and
/// the status line names the daemon's version (#1578).
#[test]
fn help_about_names_the_build() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("about");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    h.get_by_label("Help").click();
    h.run_steps(3);
    h.get_by_label_contains("About ryueda").click();
    for _ in 0..3 {
        h.step();
    }
    assert!(h.state().help.about);
    let v = ryueda::proto::VersionInfo::current();
    for want in ["Commit", "Protocol", "Project", "Adapter", "Copy"] {
        h.get_by_label(want);
    }
    h.get_by_label(v.commit.as_str());
    h.get_by_label(&format!("Release notes for {}", v.ryueda));
    // The menu's other two windows.
    h.get_by_label("Help").click();
    h.run_steps(3);
    h.get_by_label_contains("Keyboard shortcuts").click();
    h.run_steps(3);
    assert!(h.state().help.shortcuts);
    h.get_by_label("Help").click();
    h.run_steps(3);
    h.get_by_label_contains("Driving ryueda from an agent")
        .click();
    h.run_steps(3);
    assert!(h.state().help.agents);
    assert!(
        h.get_all_by_label_contains("ryueda comments --open")
            .count()
            >= 2
    );
}

/// ryueda 25.D: a part dragged in the whole app (its tiles, focus and
/// shortcuts about it) is written where it was dropped, level with its
/// neighbour's pin, and Mod+Z puts it back.
#[test]
fn a_part_dragged_in_the_window_is_moved_and_undone() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("dragged");
    let file = root.join("blocks/breakout/layout.json");
    let before = std::fs::read(&file).unwrap();
    let mut h = window(&root);
    frames(&mut h, |a| {
        shown(a).is_some() && a.opened().is_some_and(|w| w.idle())
    });
    h.state_mut().opened_mut().unwrap().camera = Some(ryu_app::canvas::Camera {
        centre: [120.0, 95.0],
        zoom: 8.0,
    });
    h.run_steps(3);
    let y = |a: &App, pin: &str| {
        let sc = a.opened().unwrap().scene.as_ref().unwrap();
        sc.pins.iter().find(|p| p.reference == pin).unwrap().at[1]
    };
    assert_ne!(y(h.state(), "breakout/c2/1"), y(h.state(), "breakout/u2/1"));
    // Two steps up, less a pixel or two: the pin draws it in.
    // Pressed on its symbol, between its pins: its box's middle is empty
    // sheet, the box holding its text too.
    let from = {
        let w = h.state().opened().unwrap();
        let sc = w.scene.as_ref().unwrap();
        let o = sc.owner("breakout/c2").unwrap();
        let b = sc.owners[o].boxed.unwrap();
        let middle = f64::midpoint(b[0][0], b[1][0]);
        let pin = sc.pins.iter().find(|p| p.reference == "breakout/c2/1");
        let left = (middle - pin.unwrap().at[0]) * w.camera.unwrap().zoom;
        on_sheet(&h, "breakout/c2") - egui::vec2(left as f32, 0.0)
    };
    let to = from - egui::vec2(0.0, 2.0 * 1.27 * 8.0 - 2.0);
    h.event(egui::Event::PointerMoved(from));
    h.step();
    let button = |h: &mut Harness<'static, App>, pos, pressed| {
        h.event(egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    };
    button(&mut h, from, true);
    for k in 1..=10 {
        h.event(egui::Event::PointerMoved(
            from + (to - from) * (k as f32 / 10.0),
        ));
        h.step();
    }
    assert!(h.state().opened().unwrap().dragging());
    button(&mut h, to, false);
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.drag.is_none() && w.idle())
    });
    assert_eq!(y(h.state(), "breakout/c2/1"), y(h.state(), "breakout/u2/1"));
    assert_ne!(std::fs::read(&file).unwrap(), before);
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.activity.first().is_some_and(|e| e.undo))
    });
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    frames(&mut h, |_| std::fs::read(&file).unwrap() == before);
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
        let w = h.state().opened().unwrap();
        assert!(Instant::now() < end, "never closed: {:?}", w.writes());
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

/// #2628: an undo sent just before the window closes, while another process
/// has the project's lock: the window says it isn't saved, and closes once
/// it is, or at once if the person says so.
#[test]
fn a_window_waits_for_an_edit_sent_just_before_it_closes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    for anyway in [false, true] {
        let root = breakout(if anyway { "closing-anyway" } else { "closing" });
        let mut h = window(&root);
        frames(&mut h, |a| shown(a).is_some());
        let value = || {
            let v = agent(&root, "component.show", json!({"component": "breakout/r1"}));
            v["component"]["value"].clone()
        };
        let was = value();
        agent(
            &root,
            "component.edit",
            json!({"component": "breakout/r1", "value": "47k"}),
        );
        assert_ne!(value(), was);
        frames(&mut h, |a| {
            a.opened()
                .is_some_and(|w| w.activity.first().is_some_and(|e| e.undo))
        });
        let held = ryu_session::lock::try_take::<ryueda::Eda>(&root, "import.design").unwrap();
        assert!(held.is_some());
        h.state_mut().opened_mut().unwrap().undo();
        assert!(!close(&mut h), "held for the undo");
        asked(&mut h);
        if anyway {
            h.get_by_label(&ryu_app::closing::leave(1)).click();
            closes_itself(&mut h);
            assert_ne!(value(), was, "the lock is still held");
        } else {
            drop(held);
            closes_itself(&mut h);
            assert_eq!(value(), was);
        }
    }
}
