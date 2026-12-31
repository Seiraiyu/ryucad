//! The compare view against real daemons (design 688): an agent's
//! compare followed, History's Compare, B, a removed component's Show,
//! a reconnect, over the breakout committed and edited.

mod common;

use common::{agent, breakout_in_git, buck_board_in_git, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::core::compare::Side;
use ryueda_app::core::scene::Diff;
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

fn comparing(a: &App) -> bool {
    a.opened()
        .and_then(|w| w.scene.as_ref())
        .is_some_and(|s| s.against.is_some() && s.block == "breakout")
}

#[test]
fn an_agents_compare_colours_the_window() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("cmp-agent");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, comparing);
    let w = h.state().opened().unwrap();
    assert_eq!(w.blink.of.as_deref(), Some("HEAD"));
    let sc = w.scene.as_ref().unwrap();
    assert_eq!(
        sc.owners[sc.owner("breakout/r1").unwrap()].mark,
        Some(Diff::Changed)
    );
    assert!(sc.ghosts.iter().any(|g| g.reference == "breakout/c3"));
    let c = sc.counts.unwrap();
    h.step();
    assert!(h.query_by_label_contains("Against HEAD").is_some());
    assert!(
        h.query_by_label(&format!("{} changed", c.changed))
            .is_some()
    );
    agent(&root, "compare.set", json!({"off": true}));
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.blink.of.is_none() && w.scene.as_ref().is_some_and(|s| s.against.is_none())
        })
    });
}

#[test]
fn compare_from_history() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("cmp-history");
    let mut h = window(&root);
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.history.as_ref().is_some_and(|x| !x.commits.is_empty()))
    });
    let id = h
        .state()
        .opened()
        .unwrap()
        .history
        .as_ref()
        .unwrap()
        .commits[0]
        .id
        .clone();
    h.state_mut()
        .opened_mut()
        .unwrap()
        .set_compare(Some(id.clone()));
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.blink.of.as_deref() == Some(id.as_str()))
            && comparing(a)
    });
}

#[test]
fn b_flips_to_the_revision_and_back() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("cmp-blink");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, comparing);
    // #1106: the bar names the commit on every side.
    let short: String = h
        .state()
        .opened()
        .unwrap()
        .scene
        .as_ref()
        .unwrap()
        .against
        .as_ref()
        .unwrap()
        .commit
        .chars()
        .take(7)
        .collect();
    assert_eq!(short.chars().count(), 7);
    let bar = format!("Against HEAD ({short})");
    h.step();
    assert!(h.query_by_label(&bar).is_some(), "Both: {bar}");
    let canvas = h.get_by_label("Schematic sheet").rect().center();
    h.event(egui::Event::PointerMoved(canvas));
    h.key_press(egui::Key::B);
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.scene.as_ref())
            .is_some_and(|s| s.read_only() && s.owner("breakout/c3").is_some())
    });
    assert_eq!(h.state().opened().unwrap().blink.side, Side::Rev);
    h.step();
    assert!(
        h.query_by_label(&bar).is_some(),
        "the revision's side: {bar}"
    );
    h.key_press(egui::Key::B);
    frames(&mut h, |a| {
        a.opened().and_then(|w| w.scene.as_ref()).is_some_and(|s| {
            !s.read_only() && s.against.is_none() && s.owner("breakout/c3").is_none()
        })
    });
    h.step();
    assert!(h.query_by_label(&bar).is_some(), "the working side: {bar}");
}

#[test]
fn a_removed_components_change_frames_its_ghost() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("cmp-ghost");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.changes.as_ref().is_some_and(|c| c.loaded()))
    });
    let row = {
        let c = h
            .state()
            .opened()
            .unwrap()
            .changes
            .as_ref()
            .unwrap()
            .clone();
        c.blocks
            .iter()
            .flat_map(|(_, r)| r)
            .find(|r| r.reference == "breakout/c3")
            .cloned()
            .expect("c3's row")
    };
    assert_eq!(row.verb, "removed");
    let show = ryueda_app::core::changes::Changes::show(&row);
    h.state_mut().opened_mut().unwrap().frame = None;
    h.state_mut().opened_mut().unwrap().show_change(&show);
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.frame.is_some() || w.camera.is_some())
            && comparing(a)
    });
    let w = h.state().opened().unwrap();
    let g = w
        .scene
        .as_ref()
        .unwrap()
        .ghosts
        .iter()
        .find(|g| g.reference == "breakout/c3")
        .unwrap();
    assert!(g.boxed.is_some());
}

#[test]
fn a_new_session_is_told_the_compare_again() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("cmp-reconnect");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    h.state_mut()
        .opened_mut()
        .unwrap()
        .set_compare(Some("HEAD".into()));
    frames(&mut h, comparing);
    agent(&root, "daemon.shutdown", json!({}));
    frames(&mut h, |a| a.opened().is_some_and(|w| w.lost));
    frames(&mut h, |a| a.opened().is_some_and(|w| !w.lost));
    // The new session has the compare once it names it on the window's
    // own participant (the scene drawn before the loss still compares).
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| {
            w.people
                .get(w.me())
                .is_some_and(|p| p.view.compare.as_deref() == Some("HEAD"))
        })
    });
    frames(&mut h, comparing);
    let v = agent(&root, "compare.get", json!({}));
    assert_eq!(v["compare"]["rev"], "HEAD", "{v}");
}

#[test]
fn a_selected_change_lists_its_lines() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("cmp-props");
    let mut h = window(&root);
    frames(&mut h, |a| shown(a).is_some());
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.changes.as_ref().is_some_and(|c| c.loaded()))
    });
    h.state_mut().opened_mut().unwrap().go_to("breakout/r1");
    frames(&mut h, |a| {
        a.opened().is_some_and(|w| w.selection == ["breakout/r1"])
    });
    h.step();
    // The breakout's r1 had no value at HEAD.
    assert!(h.query_by_label("Changes since HEAD").is_some());
    assert!(h.query_by_label("value: none → 10k").is_some());
}

/// The buck's board, as the window holds it.
fn board_scene(a: &App) -> Option<&ryueda_app::core::board::Board> {
    a.opened()?.board.as_ref()?.scene.as_ref()
}

/// The buck's board opened through the navigator and drawn.
fn board_opened(root: &Path) -> Harness<'static, App> {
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

fn board_compared(a: &App) -> bool {
    board_scene(a).is_some_and(|s| s.compare.is_some())
}

/// The buck's board compared with HEAD from an agent's `compare.set`
/// (plan 14.B): the board's marks, ghosts and leader, and the compare bar
/// over the board with its counts; stopped, plain again.
#[test]
fn an_agents_compare_colours_the_board_and_its_bar() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board_in_git("cmp-board");
    let mut h = board_opened(&root);
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, board_compared);
    for _ in 0..4 {
        h.step();
    }
    let c = board_scene(h.state()).unwrap().compare.clone().unwrap();
    assert_eq!(c.marks["mi637mewmf:TP3"], Diff::Moved);
    assert_eq!(c.marks["mi637mewmf:track/bjp6knfuuh"], Diff::Changed);
    assert!(
        c.ghosts
            .iter()
            .any(|g| g.reference == "mi637mewmf:via/i3qp7lu3n5")
    );
    assert_eq!(c.leaders.len(), 1);
    assert!(h.query_by_label_contains("Against HEAD").is_some());
    h.get_by_label("1 moved");
    h.get_by_label("1 removed");
    agent(&root, "compare.set", json!({"off": true}));
    frames(&mut h, |a| {
        board_scene(a).is_some_and(|s| s.compare.is_none())
    });
}

/// The bar's revision side draws the revision's board, read only, and
/// Working the plain one (plan 14.B).
#[test]
fn the_board_follows_the_bars_sides() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board_in_git("cmp-board-sides");
    let mut h = board_opened(&root);
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, board_compared);
    h.step();
    h.get_by_label("HEAD").click();
    frames(&mut h, |a| {
        board_scene(a).is_some_and(|s| s.compare.is_none() && s.commit.is_some())
    });
    let s = board_scene(h.state()).unwrap();
    // The revision still has the enable via and not the new one.
    assert!(s.owners.contains_key("mi637mewmf:via/i3qp7lu3n5"));
    assert_eq!(h.state().opened().unwrap().blink.side, Side::Rev);
    h.get_by_label("Working").click();
    frames(&mut h, |a| {
        board_scene(a).is_some_and(|s| s.compare.is_none() && s.commit.is_none())
    });
    assert!(
        !board_scene(h.state())
            .unwrap()
            .owners
            .contains_key("mi637mewmf:via/i3qp7lu3n5")
    );
}

/// The Board tile, once drawn.
fn board_tile(h: &Harness<'static, App>) -> egui::Rect {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Board")
    })
    .next()
    .expect("the Board tile")
    .rect()
}

/// The screen point of a board owner's box's middle in the Board tile.
fn on_board(h: &Harness<'static, App>, reference: &str) -> egui::Pos2 {
    let rect = board_tile(h);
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

/// While comparing, B over the board still flips the board's side; on
/// the bar's revision side the board is read only: a click describes
/// what it hits and selects nothing (plan 14.B, Task 21).
#[test]
fn b_flips_the_board_to_the_revision_and_back() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board_in_git("cmp-board-b");
    let mut h = board_opened(&root);
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, board_compared);
    h.step();
    let board_side = |a: &App| a.opened().unwrap().board.as_ref().unwrap().side;
    let top = board_side(h.state());
    h.event(egui::Event::PointerMoved(board_tile(&h).center()));
    h.step();
    h.key_press(egui::Key::B);
    h.step();
    assert_ne!(board_side(h.state()), top, "B over the board flips it");
    assert_eq!(h.state().opened().unwrap().blink.side, Side::Both);
    h.key_press(egui::Key::B);
    h.step();
    assert_eq!(board_side(h.state()), top, "and back");
    // The revision's side: a click on the via only the revision has.
    h.get_by_label("HEAD").click();
    frames(&mut h, |a| {
        board_scene(a).is_some_and(|s| s.compare.is_none() && s.commit.is_some())
    });
    for _ in 0..4 {
        h.step();
    }
    let via = "mi637mewmf:via/i3qp7lu3n5";
    let at = on_board(&h, via);
    h.event(egui::Event::PointerMoved(at));
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    for _ in 0..4 {
        h.step();
    }
    let w = h.state().opened().unwrap();
    assert!(w.board_read_only());
    assert!(w.selection.is_empty(), "{:?}", w.selection);
    assert_eq!(w.described.as_deref(), Some(via));
    let got = agent(&root, "selection.get", json!({}));
    assert_eq!(got["selection"], json!([]), "{got}");
}

/// A board's removed via in the Changes tab: its Show opens the board
/// compared and frames the via's ghost (plan 14.B).
#[test]
fn a_removed_vias_change_frames_its_ghost_on_the_board() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board_in_git("cmp-board-ghost");
    let mut h = board_opened(&root);
    let fitted = h
        .state()
        .opened()
        .unwrap()
        .board
        .as_ref()
        .unwrap()
        .camera
        .unwrap()
        .zoom;
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    frames(&mut h, |a| {
        a.opened()
            .is_some_and(|w| w.changes.as_ref().is_some_and(|c| c.loaded()))
    });
    let row = {
        let c = h
            .state()
            .opened()
            .unwrap()
            .changes
            .as_ref()
            .unwrap()
            .clone();
        assert_eq!(c.boards.len(), 1, "{:?}", c.boards);
        c.boards[0]
            .1
            .iter()
            .find(|r| r.reference == "mi637mewmf:via/i3qp7lu3n5")
            .cloned()
            .expect("the via's row")
    };
    assert_eq!(row.verb, "removed");
    let show = ryueda_app::core::changes::Changes::show(&row);
    h.state_mut().opened_mut().unwrap().show_change(&show);
    frames(&mut h, |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.frame_ref.is_none() && b.frame.is_none())
            && board_compared(a)
    });
    for _ in 0..4 {
        h.step();
    }
    let zoom = h
        .state()
        .opened()
        .unwrap()
        .board
        .as_ref()
        .unwrap()
        .camera
        .unwrap()
        .zoom;
    assert!(
        zoom > fitted * 2.0,
        "framed on the via's ghost: {zoom} against {fitted}"
    );
}
