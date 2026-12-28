//! Comments in the window against real daemons (ryueda 19.A), over the
//! buck's four-layer board: an agent's request listed and pinned on the
//! board; a person's comment on a selected part posted from the tile and
//! read by the agent; the agent's reply and resolve toasted for its
//! author; an area dragged out on the board; and an assumption shown in
//! Properties.

mod common;

use common::buck_board::BOARD;
use common::{agent, buck_board, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::core::comments::Type;
use ryueda_app::ui::app::App;
use serde_json::{Value, json};
use std::path::Path;
use std::time::{Duration, Instant};

fn window(root: &Path) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

/// Steps frames until `done` holds, 60 s at most.
fn frames(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    frames_to(h, "there", done);
}

/// [`frames`], saying where it was going when it times out.
fn frames_to(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(h.state()) {
        assert!(
            Instant::now() < end,
            "the window never got {what}: toasts {:?}",
            texts(h.state())
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The buck's board opened and drawn.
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

/// The agent's listing of the comments.
fn listed(root: &Path) -> Vec<Value> {
    agent(root, "comment.list", json!({}))["comments"]
        .as_array()
        .unwrap()
        .clone()
}

fn texts(a: &App) -> Vec<String> {
    a.opened()
        .unwrap()
        .toasts
        .shown()
        .iter()
        .map(|t| format!("{} {}", t.who.clone().unwrap_or_default(), t.text))
        .collect()
}

#[test]
fn comments_go_both_ways_between_a_person_and_the_agent() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("comments-both-ways");
    let mut h = opened(&root);
    // The agent's request, pinned to U1: listed, numbered and drawn on
    // the board.
    agent(
        &root,
        "comment.add",
        json!({"type": "request", "text": "is U1's thermal pad stitched enough?",
               "pins": [{"ref": "buck:U1"}], "id": "q1"}),
    );
    frames(&mut h, |a| !a.opened().unwrap().comments.list.is_empty());
    let w = h.state().opened().unwrap();
    assert_eq!(w.comments.get("q1").unwrap().number, Some(1));
    assert_eq!(w.comments.open, 1);
    let on = w.comments.on_board(BOARD);
    assert_eq!((on.len(), on[0].number, on[0].assumption), (1, 1, false));
    // The person selects C7 and comments on it from the tile.
    let c7 = format!("{BOARD}:C7");
    h.state_mut().opened_mut().unwrap().selection = vec![c7.clone()];
    h.state_mut()
        .opened_mut()
        .unwrap()
        .comment_on_selection(Type::Request);
    for _ in 0..3 {
        h.step();
    }
    h.get_by_label("Comments").click();
    h.step();
    h.state_mut()
        .opened_mut()
        .unwrap()
        .comments
        .draft
        .as_mut()
        .unwrap()
        .text = "move C7 nearer U1's VIN".into();
    h.step();
    h.get_by_label("Post").click();
    frames_to(&mut h, "the posted comment", |a| {
        a.opened().unwrap().comments.list.len() == 2
    });
    let me = h.state().opened().unwrap().my_name();
    let theirs = listed(&root);
    let mine = theirs.iter().find(|c| c["comment"] != "q1").unwrap();
    assert_eq!(mine["type"], "request");
    assert_eq!(mine["by"], json!({"participant": me, "kind": "human"}));
    assert_eq!(mine["pins"][0]["ref"], c7.as_str());
    assert_eq!(mine["view"]["board"]["id"], BOARD);
    let id = mine["comment"].as_str().unwrap().to_owned();
    assert!(h.state().opened().unwrap().comments.draft.is_none());
    // Both made in the same second: their numbers follow their IDs.
    let n = h
        .state()
        .opened()
        .unwrap()
        .comments
        .get(&id)
        .unwrap()
        .number
        .unwrap();
    let (replied, resolved) = (
        format!("agent replied on #{n}"),
        format!("agent resolved #{n}"),
    );
    // The agent replies, then resolves it: each toasts for its author.
    agent(
        &root,
        "comment.reply",
        json!({"comment": id, "text": "moving it"}),
    );
    frames_to(&mut h, "the reply's toast", |a| texts(a).contains(&replied));
    agent(
        &root,
        "comment.resolve",
        json!({"comment": id, "note": "C7 moved 0.5 mm", "activity": 3}),
    );
    frames_to(&mut h, "the resolve's toast", |a| {
        texts(a).contains(&resolved)
    });
    // The person settles the agent's request from the tile.
    h.state_mut().opened_mut().unwrap().comment_write(
        "comment.resolve",
        json!({"comment": "q1", "note": "eight vias is plenty"}),
        "Resolve",
    );
    frames(&mut h, |_| {
        listed(&root)
            .iter()
            .any(|c| c["comment"] == "q1" && c["state"]["status"] == "resolved")
    });
    // An area dragged out on the board, posted.
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.comment_on_area();
        let d = w.comments.draft.as_mut().unwrap();
        assert!(d.arming);
        d.board_area(BOARD, [1_000_000, 1_000_000], [5_000_000, 4_000_000]);
        d.text = "keep this corner clear".into();
        w.post_comment();
    }
    frames_to(&mut h, "the area's comment", |_| listed(&root).len() == 3);
    let area = listed(&root)
        .into_iter()
        .find(|c| c["text"] == "keep this corner clear")
        .unwrap();
    assert_eq!(
        area["pins"][0]["area"],
        json!({"board": BOARD, "box": [[1000000, 1000000], [5000000, 4000000]]})
    );
}

#[test]
fn an_assumption_is_shown_in_properties() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("comments-assumption");
    let mut h = opened(&root);
    agent(
        &root,
        "comment.add",
        json!({"type": "assumption", "text": "rotation per JLC's viewer", "confirm": "JLC's CPL preview",
               "pins": [{"ref": "buck:U1", "field": "rotation"}], "id": "a1"}),
    );
    frames(&mut h, |a| !a.opened().unwrap().comments.list.is_empty());
    let u1 = format!("{BOARD}:U1");
    let w = h.state().opened().unwrap();
    assert_eq!(
        w.comments.assumed(&u1),
        [(
            "rotation per JLC's viewer".to_owned(),
            "JLC's CPL preview".to_owned(),
            Some("rotation".to_owned())
        )]
    );
    assert!(w.comments.on_board(BOARD)[0].assumption);
    h.state_mut()
        .opened_mut()
        .unwrap()
        .board_click(Some(u1), false);
    for _ in 0..10 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        h.query_by_label_contains("rotation per JLC's viewer (unconfirmed)")
            .is_some(),
        "Properties marks U1's rotation unconfirmed"
    );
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

/// Comment on area: the next left-drag on the board is the draft's
/// area, in board nanometres, and the drag pans nothing.
#[test]
fn an_area_is_dragged_out_on_the_board() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("comments-area-drag");
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().comment_on_area();
    for _ in 0..3 {
        h.step();
    }
    let camera = h.state().opened().unwrap().board.as_ref().unwrap().camera;
    let rect = tile(&h).expect("the Board tile");
    let (a, b) = (
        rect.center() + egui::vec2(-60.0, -40.0),
        rect.center() + egui::vec2(60.0, 40.0),
    );
    drag(&mut h, a, b);
    let w = h.state().opened().unwrap();
    let d = w.comments.draft.as_ref().expect("the draft");
    assert!(!d.arming, "the drag made the area");
    let area = &d.pins[0]["area"];
    assert_eq!(area["board"], BOARD);
    let [[x0, y0], [x1, y1]]: [[i64; 2]; 2] = serde_json::from_value(area["box"].clone()).unwrap();
    assert!(x1 > x0 && y1 > y0, "{area}");
    // 120 by 80 points at the camera's zoom.
    let zoom = camera.unwrap().zoom;
    let mm = |nm: i64| nm as f64 / 1e6;
    assert!(
        ((mm(x1 - x0) * zoom) - 120.0).abs() < 2.0,
        "{area}, zoom {zoom}"
    );
    assert!(
        ((mm(y1 - y0) * zoom) - 80.0).abs() < 2.0,
        "{area}, zoom {zoom}"
    );
    assert_eq!(
        w.board.as_ref().unwrap().camera,
        camera,
        "the drag didn't move the camera"
    );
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

/// A right click on a part on the board picks it, and its menu's
/// Comment on this… begins a comment pinned to it (the owner's feedback
/// loop: a click on the via, a note).
#[test]
fn a_right_click_comments_on_what_is_under_it() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("comments-context-menu");
    let mut h = opened(&root);
    let c7 = format!("{BOARD}:C7");
    let at = on_board(&h, &c7);
    h.event(egui::Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    for _ in 0..3 {
        h.step();
    }
    // A pad is in front of its part on the board.
    let picked = h.state().opened().unwrap().selection.clone();
    assert!(
        picked.len() == 1 && picked[0].starts_with(&c7),
        "the right click picked C7: {picked:?}"
    );
    h.get_by_label("Comment on this…").click();
    for _ in 0..3 {
        h.step();
    }
    let d = h
        .state()
        .opened()
        .unwrap()
        .comments
        .draft
        .clone()
        .expect("a draft");
    assert_eq!(d.pins, [json!({"ref": picked[0]})]);
    assert_eq!(d.kind, Some(Type::Comment));
    // Typed at once: its box has the keyboard (#2161).
    h.event(egui::Event::Text("too close".into()));
    h.run_steps(2);
    let text = &h
        .state()
        .opened()
        .unwrap()
        .comments
        .draft
        .as_ref()
        .unwrap()
        .text;
    assert_eq!(text, "too close");
}

/// #2161: in a new window's default layout every button under a comment
/// and an assumption, and the draft's, is whole within the window.
#[test]
fn the_buttons_wrap_to_the_tiles_default_width() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("comments-width");
    let mut h = opened(&root);
    h.set_size(egui::vec2(1280.0, 832.0));
    for (id, kind) in [("q1", "request"), ("a1", "assumption")] {
        agent(
            &root,
            "comment.add",
            json!({"type": kind, "text": "is U1's thermal pad stitched enough?",
                   "confirm": if kind == "assumption" { json!("a thermal test") } else { Value::Null },
                   "pins": [{"ref": "buck:U1"}], "id": id}),
        );
    }
    frames(&mut h, |a| a.opened().unwrap().comments.list.len() == 2);
    h.state_mut()
        .opened_mut()
        .unwrap()
        .comment_on(Type::Comment, &["buck:C7".to_owned()]);
    h.run_steps(6);
    for label in [
        "Claim",
        "Resolve",
        "Confirm",
        "Corrected",
        "Reject",
        "Reply",
        "Post",
        "Add area",
        "Cancel",
    ] {
        let all: Vec<egui::Rect> = h
            .query_all_by_role_and_label(egui::accesskit::Role::Button, label)
            .map(|n| n.rect())
            .collect();
        assert!(!all.is_empty(), "{label} isn't there");
        for r in all {
            assert!(r.right() <= 1280.0, "{label} is cut off: {r:?}");
        }
    }
}
