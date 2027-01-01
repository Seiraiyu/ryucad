//! The Rules and Stackup tiles against real daemons (ryueda 19.D): a
//! rule edited with its dry run shown, applied and undone; a class
//! member added; a stackup template taken; and Change preset on a
//! four-layer jlc-2l board to jlc-4l through 3p2's board edit --preset
//! (#1487's reproduction, at the app level).

mod common;

use common::buck_board::BOARD;
use common::{agent, breakout, buck_board, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use ryueda_app::core::rules::Node;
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

/// Steps frames until `done` holds, 60 s at most, saying where it was
/// going when it times out.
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

fn texts(a: &App) -> Vec<String> {
    a.opened()
        .map(|w| w.toasts.shown().iter().map(|t| t.text.clone()).collect())
        .unwrap_or_default()
}

/// The buck's board opened and drawn.
fn opened(root: &Path) -> Harness<'static, App> {
    let mut h = window(root);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.step();
    h.get_by_label("Board: buck").click();
    frames_to(&mut h, "the board", |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some() && b.camera.is_some())
    });
    for _ in 0..4 {
        h.step();
    }
    h
}

fn written(a: &App) -> Option<i64> {
    a.opened()
        .and_then(|w| w.rules.page(&Node::Board).first().and_then(|r| r.written))
}

#[test]
fn a_rule_is_edited_previewed_applied_and_undone() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("rules-edit");
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_rules();
    frames_to(&mut h, "the rules", |a| {
        a.opened()
            .is_some_and(|w| w.rules.show.is_some() && !w.rules.labels.is_empty())
    });
    h.step();
    h.get_by_label("Board defaults").click();
    h.step();
    // The field starts from what the board writes: emptied, then typed.
    h.state_mut()
        .opened_mut()
        .unwrap()
        .rules
        .edits
        .insert("clearance".into(), String::new());
    h.step();
    let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Clearance between nets");
    field.click();
    field.type_text("0.3mm");
    frames_to(&mut h, "a preview", |a| {
        a.opened().is_some_and(|w| w.rules.preview.is_some())
    });
    h.get_by_label("Apply").click();
    frames_to(&mut h, "the rule written", |a| written(a) == Some(300_000));
    let shown = agent(&root, "board.rules.show", json!({"board": BOARD}));
    assert_eq!(shown["file"]["defaults"]["clearance_nm"], json!(300_000));
    // The window wrote it, so the window undoes it: undo is a
    // participant's own (the agent's would answer nothing_to_undo).
    h.state_mut().opened_mut().unwrap().undo();
    frames_to(&mut h, "the rule undone", |a| written(a) != Some(300_000));
}

/// #2152: a value typed a key at a time, as a person types, its first
/// keys under the preset's floor: the field keeps the keyboard, the rows
/// stay where they are, what is wrong is said on the tile, and the whole
/// value is previewed.
#[test]
fn a_clearance_is_typed_key_by_key() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("rules-keys");
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_rules();
    frames_to(&mut h, "the rules", |a| {
        a.opened()
            .is_some_and(|w| w.rules.show.is_some() && !w.rules.labels.is_empty())
    });
    h.step();
    h.get_by_label("Board defaults").click();
    for _ in 0..3 {
        h.step();
    }
    let role = egui::accesskit::Role::TextInput;
    let place =
        |h: &Harness<'static, App>, label: &str| h.get_by_role_and_label(role, label).rect();
    // Emptied first, through the model: the buck writes a clearance.
    h.state_mut()
        .opened_mut()
        .unwrap()
        .rules
        .edits
        .insert("clearance".into(), String::new());
    for _ in 0..3 {
        h.step();
    }
    let (first, next) = ("Clearance between nets", "Track width");
    let was = (place(&h, first), place(&h, next));
    h.get_by_role_and_label(role, first).click();
    h.step();
    let mut typed = String::new();
    for key in "0.3mm".chars() {
        h.event(egui::Event::Text(key.to_string()));
        typed.push(key);
        for _ in 0..3 {
            h.step();
        }
        let w = h.state().opened().unwrap();
        assert_eq!(
            w.rules.edits.get("clearance"),
            Some(&typed),
            "after {key:?}"
        );
        assert!(
            h.get_by_role_and_label(role, first).is_focused(),
            "the field lost the keyboard after {key:?}"
        );
        let now = (place(&h, first), place(&h, next));
        assert_eq!(
            now.1.top() - now.0.top(),
            was.1.top() - was.0.top(),
            "the row grew after {key:?}"
        );
        // A dry run's findings are listed above the rows when it answers.
        if h.state().opened().unwrap().rules.preview.is_none() {
            assert_eq!(now, was, "the rows moved after {key:?}");
        }
        if typed == "0" {
            assert!(
                h.query_by_label_contains("under the preset's floor")
                    .is_some(),
                "what is wrong isn't said"
            );
            assert!(h.query_by_label_contains("Checking").is_none());
        }
    }
    frames_to(&mut h, "a preview", |a| {
        a.opened().is_some_and(|w| w.rules.preview.is_some())
    });
    h.get_by_label("Apply").click();
    frames_to(&mut h, "the rule written", |a| written(a) == Some(300_000));
}

fn wheel(h: &mut Harness<'static, App>, delta: egui::Vec2) {
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        modifiers: egui::Modifiers::NONE,
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
    });
    h.step();
}

/// Types `text` into the Board defaults' field labelled `label` (its
/// key `key`), waits for the dry run, applies it and checks the file
/// holds `want` at `pointer`; then undoes it (ryueda 23.F).
fn edits_through_the_dry_run(
    name: &str,
    key: &str,
    label: &str,
    text: &str,
    pointer: &str,
    want: Value,
) {
    let root = buck_board(name);
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_rules();
    frames_to(&mut h, "the rules", |a| {
        a.opened()
            .is_some_and(|w| w.rules.show.is_some() && !w.rules.kinds.is_empty())
    });
    h.step();
    h.get_by_label("Board defaults").click();
    h.step();
    // The forms come last on the page (#2089), under its fold, and only
    // the rows in view are drawn: scrolled as a person would until the
    // field is there, then into view.
    let over = h.get_by_label("Apply").rect().center() + egui::vec2(60.0, 200.0);
    h.hover_at(over);
    let there = |h: &Harness<'static, App>| {
        let mut all = h.query_all_by_role_and_label(egui::accesskit::Role::TextInput, label);
        all.next().is_some()
    };
    for _ in 0..100 {
        if there(&h) {
            break;
        }
        wheel(&mut h, egui::vec2(0.0, -60.0));
    }
    h.get_by_role_and_label(egui::accesskit::Role::TextInput, label)
        .scroll_to_me();
    for _ in 0..30 {
        h.step();
    }
    let field = h.get_by_role_and_label(egui::accesskit::Role::TextInput, label);
    field.click();
    field.type_text(text);
    frames_to(&mut h, "a preview", |a| {
        a.opened().is_some_and(|w| w.rules.preview.is_some())
    });
    h.get_by_label("Apply").click();
    let shown_now = |a: &App| -> String {
        a.opened()
            .and_then(|w| {
                w.rules
                    .page(&Node::Board)
                    .into_iter()
                    .find(|r| r.key == key)
                    .map(|r| r.shown)
            })
            .unwrap_or_default()
    };
    frames_to(&mut h, "the rule written", |a| !shown_now(a).is_empty());
    let shown = agent(&root, "board.rules.show", json!({"board": BOARD}));
    assert_eq!(
        shown["file"]["defaults"].pointer(pointer),
        Some(&want),
        "{shown}"
    );
    h.state_mut().opened_mut().unwrap().undo();
    frames_to(&mut h, "the rule undone", |a| shown_now(a).is_empty());
}

/// 16.B's silk rules are rows from the catalogue (ryueda 23.F, #1776).
#[test]
fn a_silk_length_row_edits_through_the_dry_run() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    edits_through_the_dry_run(
        "rules-silk",
        "silk_to_silk",
        "Silk to silk",
        "0.2mm",
        "/silk_to_silk_nm",
        json!(200_000),
    );
}

/// A structured rule's field edits through its form (ryueda 23.F).
#[test]
fn the_paste_form_edits_its_ratio() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    edits_through_the_dry_run(
        "rules-paste",
        "paste.ratio",
        "Paste ratio",
        "-10%",
        "/paste/ratio_ppm",
        json!(-100_000),
    );
}

/// A value set and another cleared go as one write (#1752's review: as
/// two, the second was refused for the revision the first moved), and
/// the dry run's delta is the whole edit's.
#[test]
fn a_set_and_an_unset_are_applied_together() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("rules-set-unset");
    agent(
        &root,
        "board.rules.set",
        json!({"board": BOARD, "set": ["track_width=0.1mm"]}),
    );
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_rules();
    frames_to(&mut h, "the rules", |a| {
        a.opened()
            .is_some_and(|w| w.rules.show.is_some() && !w.rules.labels.is_empty())
    });
    h.step();
    h.get_by_label("Board defaults").click();
    h.step();
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.rules.edits.insert("clearance".into(), "0.3mm".into());
        w.rules.edits.insert("track_width".into(), String::new());
        w.rules_edited(Instant::now());
    }
    frames_to(&mut h, "a preview", |a| {
        a.opened().is_some_and(|w| w.rules.preview.is_some())
    });
    let p = h.state().opened().unwrap().rules.preview.clone().unwrap().1;
    assert!(p.is_object(), "the batch's delta, read: {p}");
    h.get_by_label("Apply").click();
    frames_to(&mut h, "the rules written", |a| written(a) == Some(300_000));
    let shown = agent(&root, "board.rules.show", json!({"board": BOARD}));
    let d = &shown["file"]["defaults"];
    assert_eq!(d["clearance_nm"], json!(300_000), "{d:#}");
    assert!(
        d.get("track_width_nm").is_none(),
        "the unset landed too: {d:#}"
    );
}

#[test]
fn a_class_member_is_added() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("rules-class");
    // Every routed net of the buck is narrower than Power's 1 mm, so the
    // guard refuses putting one in Power: the member added is a new
    // net with no tracks.
    agent(
        &root,
        "net.add",
        json!({"block": "buck", "name": "SENSE", "id": "sense"}),
    );
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_rules();
    frames_to(&mut h, "the classes", |a| {
        a.opened().is_some_and(|w| !w.rules.classes.is_empty())
    });
    h.step();
    h.get_by_label("Class Power").click();
    h.step();
    let add = h.get_by_role_and_label(egui::accesskit::Role::TextInput, "Add member");
    add.click();
    add.type_text("buck/sense");
    h.step();
    h.get_by_label("Add").click();
    frames_to(&mut h, "buck/fb in Power", |a| {
        a.opened().is_some_and(|w| {
            w.rules
                .class_of("buck/sense")
                .is_some_and(|c| c.id == "power")
        })
    });
}

/// A thickness typed a key at a time, as a person types: `0`, the first
/// key of `0.9mm`, is a proposal the daemon refuses. The tile says so and
/// stays editable, the field keeps the keyboard, and nothing moves.
#[test]
fn a_thickness_is_typed_key_by_key() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("stackup-keys");
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_stackup();
    frames_to(&mut h, "the stackup", |a| {
        a.opened()
            .is_some_and(|w| w.idle() && w.stackup.answer.is_some())
    });
    for _ in 0..3 {
        h.step();
    }
    // The rows go copper, dielectric, copper, …: the second is the core.
    fn field<'a>(h: &'a Harness<'static, App>) -> egui_kittest::Node<'a> {
        h.get_all_by_role_and_label(egui::accesskit::Role::TextInput, "Thickness")
            .nth(1)
            .unwrap()
    }
    // Emptied first, through the model.
    h.state_mut().opened_mut().unwrap().stackup.edit()[1]
        .thickness
        .clear();
    for _ in 0..3 {
        h.step();
    }
    let was = field(&h).rect();
    field(&h).click();
    h.step();
    let mut typed = String::new();
    for key in "0.9mm".chars() {
        h.event(egui::Event::Text(key.to_string()));
        typed.push(key);
        h.step();
        if typed == "0" {
            frames_to(&mut h, "the refusal", |a| {
                a.opened().is_some_and(|w| w.stackup.fault.is_some())
            });
            for _ in 0..3 {
                h.step();
            }
            assert!(
                h.query_by_label_contains("positive thicknesses").is_some(),
                "what is wrong isn't said"
            );
            assert!(
                !h.get_by_label("Revert").accesskit_node().is_disabled(),
                "Revert is locked"
            );
            assert!(h.get_by_label("Apply").accesskit_node().is_disabled());
        }
        assert_eq!(
            h.state().opened().unwrap().stackup.layers()[1].thickness,
            typed
        );
        assert!(
            field(&h).is_focused(),
            "the field lost the keyboard after {key:?}"
        );
        assert_eq!(field(&h).rect(), was, "the rows moved after {key:?}");
    }
    frames_to(&mut h, "the proposal's answer", |a| {
        a.opened().is_some_and(|w| {
            w.idle()
                && w.stackup.fault.is_none()
                && w.stackup.answer.as_ref().unwrap()["layers"][1]["thickness_nm"] == 900_000
        })
    });
    h.step();
    assert!(!h.get_by_label("Apply").accesskit_node().is_disabled());
    // Refused again, Revert gives the board's own back.
    h.event(egui::Event::Text("x".into()));
    h.step();
    frames_to(&mut h, "the second refusal", |a| {
        a.opened().is_some_and(|w| w.stackup.fault.is_some())
    });
    h.step();
    h.get_by_label("Revert").click();
    frames_to(&mut h, "the board's own stackup", |a| {
        a.opened().is_some_and(|w| {
            w.idle() && !w.stackup.dirty() && w.stackup.answer.as_ref().unwrap()["proposed"] != true
        })
    });
    assert!(h.state().opened().unwrap().stackup.fault.is_none());
}

/// Tiles the saved layout opens show what they are for in the next
/// window, with nothing chosen from its View menu.
#[test]
fn a_restored_tile_is_read_in_the_next_window() {
    use ryueda_app::core::prefs;
    use ryueda_app::core::window::Window;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("tiles-restored");
    type Open = fn(&mut Window);
    type Read = fn(&Window) -> bool;
    let tiles: [(&str, Open, Read); 3] = [
        ("the rules", Window::open_rules, |w| {
            w.rules.show.is_some() && !w.rules.kinds.is_empty()
        }),
        ("the stackup", Window::open_stackup, |w| {
            w.stackup.answer.is_some()
        }),
        ("the library", Window::open_library, |w| {
            !w.library.libs.is_empty()
        }),
    ];
    for (what, open, read) in tiles {
        let before = prefs::get("ui.layout");
        let mut h = opened(&root);
        open(h.state_mut().opened_mut().unwrap());
        frames_to(&mut h, what, |a| a.opened().is_some_and(read));
        h.step();
        h.state().save_prefs();
        drop(h);
        let mut h = window(&root);
        let _ = prefs::set("ui.layout", before);
        frames_to(&mut h, what, |a| a.opened().is_some_and(read));
    }
}

/// The Stackup tile at its own width reads whole (#2250): the section
/// says every layer's thickness, and a thickness field holds what the
/// board has. Narrower, its table scrolls sideways and its last field is
/// reached. A thickness typed after a build is chosen isn't lost.
#[test]
fn a_stackup_reads_whole_and_a_narrow_one_scrolls_sideways() {
    use egui::accesskit::Role;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("stackup-narrow");
    agent(
        &root,
        "board.edit",
        json!({"board": BOARD, "layers": 4, "allow_errors": true}),
    );
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_stackup();
    frames_to(&mut h, "the stackup", |a| {
        a.opened()
            .is_some_and(|w| w.idle() && w.stackup.answer.is_some())
    });
    h.run_steps(5);
    let bands = h.state().opened().unwrap().stackup.section(400.0, 14.0);
    let top = h.get_by_label_contains("Section, ").rect();
    let said: Vec<egui::Rect> = (h.query_all_by(|n| {
        n.role() == Role::Label && n.value().is_some_and(|l| l.ends_with(" µm"))
    }))
    .map(|n| n.rect())
    .collect();
    assert_eq!(said.len(), bands.len(), "a label a layer");
    let mut under = top.bottom();
    for r in &said {
        assert!(r.top() >= under - 0.5 && r.height() >= 13.0, "{said:?}");
        assert!(r.right() <= top.right(), "{r:?} past {top:?}");
        under = r.bottom();
    }
    let field = |h: &Harness<'static, App>, name: &str| {
        let mut all = h.query_all_by_role_and_label(Role::TextInput, name);
        all.next().map(|n| n.rect())
    };
    assert!(field(&h, "Thickness").unwrap().width() > 80.0);
    let words = |t: &str| {
        let mut all = h.query_all_by(|n| n.value().is_some_and(|v| v == t));
        all.next().map(|n| n.rect())
    };
    let (said, of) = (words("Tolerance %"), field(&h, "Thickness tolerance"));
    let (said, of) = (said.unwrap(), of.unwrap());
    assert!(
        said.width() > 40.0 && said.right() <= of.left(),
        "{said:?} {of:?}"
    );
    // A build chosen, then a thickness typed over what it gives.
    let w = h.state_mut().opened_mut().unwrap();
    w.stackup.take_template("jlc04161h-7628");
    w.stackup_edited(Instant::now());
    frames_to(&mut h, "the build's layers", |a| {
        a.opened()
            .is_some_and(|w| w.idle() && w.stackup.answer.as_ref().unwrap()["proposed"] == true)
    });
    h.run_steps(3);
    let first = h
        .get_all_by_role_and_label(Role::TextInput, "Thickness")
        .next()
        .unwrap();
    first.click();
    first.type_text("7");
    h.run_steps(2);
    let now = h.state().opened().unwrap().stackup.layers()[0]
        .thickness
        .clone();
    assert!(now.contains('7'), "what was typed is lost: {now}");
    // A narrow window.
    h.set_size(egui::vec2(900.0, 900.0));
    h.run_steps(5);
    let (was, loss) = (field(&h, "Thickness").unwrap(), field(&h, "Loss tangent"));
    let tile = h.get_by_label_contains("Stackup, ").rect();
    assert!(
        loss.is_none_or(|r| r.right() > tile.right()),
        "the table isn't narrow: {loss:?} in {tile:?}"
    );
    h.hover_at(was.center());
    h.step();
    for _ in 0..20 {
        wheel(&mut h, egui::vec2(-60.0, 0.0));
    }
    h.run_steps(5);
    let loss = field(&h, "Loss tangent").unwrap();
    assert!(loss.right() <= tile.right(), "{loss:?} in {tile:?}");
    assert!(field(&h, "Thickness").is_none_or(|r| r.left() < was.left() - 20.0));
}

#[test]
fn a_stackup_template_is_taken() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("stackup-template");
    agent(
        &root,
        "board.edit",
        json!({"board": BOARD, "layers": 4, "allow_errors": true}),
    );
    let t = agent(&root, "board.stackup", json!({"board": BOARD}));
    assert_eq!(t["template"], Value::Null, "even layers aren't JLC's build");
    let mut h = opened(&root);
    h.state_mut().opened_mut().unwrap().open_stackup();
    frames_to(&mut h, "the stackup", |a| {
        a.opened().is_some_and(|w| w.stackup.answer.is_some())
    });
    h.state_mut()
        .opened_mut()
        .unwrap()
        .stackup
        .take_template("jlc04161h-7628");
    h.step();
    h.get_by_label("Apply").click();
    frames_to(&mut h, "the build taken", |_| {
        agent(&root, "board.stackup", json!({"board": BOARD}))["template"]
            == json!("jlc04161h-7628")
    });
}

/// #1487 at the app level: a four-layer board on jlc-2l moved to jlc-4l
/// through Change preset, its dry run's delta shown first.
#[test]
fn change_preset_moves_a_four_layer_jlc_2l_board_to_jlc_4l() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("stackup-preset");
    // The app's breakout is its design alone: a board for it, on the
    // project's default preset, jlc-2l.
    let b = agent(
        &root,
        "board.create",
        json!({"name": "breakout", "design": "board", "rect": ["20", "15"]}),
    )["reference"]
        .as_str()
        .unwrap()
        .trim_start_matches("board/")
        .to_owned();
    agent(
        &root,
        "board.edit",
        json!({"board": b, "layers": 4, "allow_errors": true}),
    );
    assert_eq!(
        agent(&root, "board.stackup", json!({"board": b}))["preset"],
        json!("jlc-2l")
    );
    let mut h = window(&root);
    frames_to(&mut h, "the boards", |a| {
        a.opened().is_some_and(|w| !w.nav.boards.is_empty())
    });
    h.state_mut().opened_mut().unwrap().open_stackup();
    frames_to(&mut h, "the stackup", |a| {
        a.opened().is_some_and(|w| w.stackup.answer.is_some())
    });
    h.step();
    h.get_by_label("Change preset…").click();
    h.step();
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.stackup.preset_to = Some("jlc-4l".into());
        w.preview_preset();
    }
    frames_to(&mut h, "the dry run", |a| {
        a.opened()
            .is_some_and(|w| w.stackup.preset_preview.is_some())
    });
    h.step();
    h.get_by_label("Apply preset").click();
    frames_to(&mut h, "jlc-4l", |_| {
        agent(&root, "board.stackup", json!({"board": b}))["preset"] == json!("jlc-4l")
    });
}

/// Ryueda 16.I: a board rule another participant writes is listed in the
/// Lint rules tile with its findings, the Findings tile says them in its
/// words, and its switch turns it off in the project's `lint.json`.
#[test]
fn a_board_rule_is_listed_found_and_switched_off() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("rules-lint");
    let mut h = opened(&root);
    agent(
        &root,
        "lint.rule.add",
        json!({"layer": "project", "rule": {
            "id": "passives", "what": "Passives lie along the board",
            "why": "One pass of the placer", "fix": "Turn it a quarter turn",
            "select": {"all": [{"kind": "part"}, {"category": "capacitor"}]},
            "require": {"rotation": [45]}}}),
    );
    let full = "project:passives";
    let row = |a: &App| -> Option<(bool, String, u64)> {
        let r = a.opened()?.lint_rules.get(full)?;
        Some((r.board, r.severity.clone(), r.findings))
    };
    // Whether the board's lint, once read, has the rule's findings.
    let found = |a: &App| {
        let w = a.opened()?;
        let l = w.board.as_ref()?.scene.as_ref()?.lint.as_ref()?;
        Some(l.findings.iter().any(|f| f.rule == Some(json!(full))))
    };
    frames_to(&mut h, "the rule's findings", |a| {
        row(a).is_some_and(|r| r.0 && r.2 > 0) && found(a) == Some(true)
    });
    let ask = h.state().opened().unwrap().lint_rules.toggle(full).unwrap();
    h.state_mut().opened_mut().unwrap().lint_rule_write(ask);
    // Off, the list still counts what it would find; the board doesn't.
    frames_to(&mut h, "the rule off", |a| {
        row(a).is_some_and(|r| r.1 == "off" && r.2 > 0) && found(a) == Some(false)
    });
    let list = agent(&root, "lint.rule.list", json!({}));
    let project = (list["layers"].as_array().unwrap().iter())
        .find(|l| l["layer"] == "project")
        .unwrap();
    assert_eq!(project["rules"][0]["state"], "off");
}

/// #2737: a weight typed in the Lint rules tile is in the project's
/// `lint.json` once Enter is pressed, and not before; a digit typed and
/// deleted again isn't.
#[test]
fn a_weight_typed_in_the_tile_is_saved() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("rules-weight");
    let mut h = opened(&root);
    agent(
        &root,
        "lint.rule.add",
        json!({"layer": "project", "rule": {
            "id": "passives", "what": "Passives lie along the board",
            "select": {"kind": "part"}, "require": {"rotation": [0]}}}),
    );
    let full = "project:passives";
    frames_to(&mut h, "the rule", |a| {
        a.opened().is_some_and(|w| w.lint_rules.get(full).is_some())
    });
    let finding = ryueda_app::core::board::Finding {
        id: "l1".into(),
        code: "lint_rule".into(),
        severity: "warning".into(),
        message: String::new(),
        refs: Vec::new(),
        at: None,
        waived: false,
        rule: Some(json!(full)),
    };
    let w = h.state_mut().opened_mut().unwrap();
    w.show_rule_of(&finding);
    for _ in 0..4 {
        h.step();
    }
    let saved = || {
        let list = agent(&root, "lint.rule.list", json!({}));
        let layers = list["layers"].as_array().unwrap();
        let project = layers.iter().find(|l| l["layer"] == "project").unwrap();
        project["rules"][0]["weight"].as_i64().unwrap()
    };
    let before = saved();
    assert_ne!(before, 12);
    h.get_by_label(&format!("Weight of {full}")).click();
    h.step();
    h.step();
    for c in ["1", "2"] {
        h.event(egui::Event::Text(c.into()));
        h.step();
        h.step();
    }
    assert_eq!(saved(), before, "nothing is saved while it is typed");
    h.key_press(egui::Key::Enter);
    frames_to(&mut h, "the weight", |a| {
        let r = a.opened().and_then(|w| w.lint_rules.get(full));
        r.is_some_and(|r| r.weight == 12)
    });
    assert_eq!(saved(), 12);
    let file = std::fs::read_to_string(root.join("lint.json")).unwrap();
    let file: Value = serde_json::from_str(&file).unwrap();
    assert_eq!(file["weights"][full], json!(12), "{file}");
    h.get_by_label(&format!("Weight of {full}")).click();
    h.run_steps(2);
    h.event(egui::Event::Text("5".into()));
    h.run_steps(2);
    h.key_press(egui::Key::Backspace);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(saved(), 12, "the deleted digit was saved");
}
