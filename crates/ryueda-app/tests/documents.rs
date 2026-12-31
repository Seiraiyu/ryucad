//! The Documents tile against a real daemon (ryueda 20.F, design 1357
//! phase 10): the buck's fabrication document opened from its board's
//! row, its drill table dragged, a note's text edited, and the document
//! exported, each read back from the file the daemon wrote.

mod common;

use common::buck_board::BOARD;
use common::{buck_board, cli, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::ui::app::App;
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

fn window(root: &Path) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

fn frames(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(h.state()) {
        assert!(
            Instant::now() < end,
            "the window never got there: {what}; its toasts: {:?}",
            h.state().opened().map(|w| w
                .toasts
                .shown()
                .iter()
                .map(|t| (t.text.clone(), t.detail.clone()))
                .collect::<Vec<_>>())
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The document's file as the daemon wrote it.
fn file(root: &Path) -> Value {
    let p = root.join(format!("boards/{BOARD}/documents/fab.json"));
    serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap()
}

/// The sheet's tile, once drawn.
fn tile(h: &Harness<'static, App>) -> egui::Rect {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Document sheet")
    })
    .next()
    .expect("the Documents tile shows its sheet")
    .rect()
}

/// The screen point of sheet point `p` (mm) in the tile.
fn on_sheet(h: &Harness<'static, App>, p: [f64; 2]) -> egui::Pos2 {
    let rect = tile(h);
    let cam = h.state().opened().unwrap().documents.camera.unwrap();
    let q = cam.to_screen(p, [f64::from(rect.width()), f64::from(rect.height())]);
    rect.left_top() + egui::vec2(q[0] as f32, q[1] as f32)
}

fn press(h: &mut Harness<'static, App>, at: egui::Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
}

#[test]
fn the_bucks_fab_document_opens_from_its_row_and_is_dragged_edited_and_exported() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("documents-window");
    cli(
        &root,
        &[
            "board",
            "document",
            "create",
            BOARD,
            "--type",
            "fabrication",
        ],
    );
    let mut h = window(&root);
    frames(&mut h, "the navigator lists the board", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.step();
    // The row's Documents opens the tile on the board's one document.
    h.get_by_label("Documents").click();
    frames(&mut h, "the document's sheet and camera", |a| {
        a.opened()
            .is_some_and(|w| w.documents.sheet.is_some() && w.documents.camera.is_some())
    });
    h.step();
    let sheet = h.state().opened().unwrap().documents.sheet.clone().unwrap();
    assert_eq!(sheet.document, "fab");
    // The drill table, dragged 10 mm right and 5 mm down, is written
    // once, where it was let go.
    let drill = file(&root)["annotations"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, a)| a["type"] == "table" && a["table"] == "drill")
        .map(|(k, a)| (k.clone(), a["at"].clone()))
        .expect("the fab document has a drill table");
    let b = sheet.bounds(&drill.0).unwrap();
    let from = [(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0];
    let start = on_sheet(&h, from);
    let end = on_sheet(&h, [from[0] + 10.0, from[1] - 5.0]);
    h.event(egui::Event::PointerMoved(start));
    press(&mut h, start, true);
    for t in 1..=8 {
        let p = start + (end - start) * (t as f32 / 8.0);
        h.event(egui::Event::PointerMoved(p));
        h.step();
    }
    press(&mut h, end, false);
    frames(&mut h, "the drag is written", |_| {
        file(&root)["annotations"][&drill.0]["at"] != drill.1
    });
    let at = &file(&root)["annotations"][&drill.0]["at"];
    let mm = |v: &Value, i: usize| v[i].as_i64().unwrap() as f64 / 1e6;
    assert!((mm(at, 0) - mm(&drill.1, 0) - 10.0).abs() < 0.5, "{at}");
    assert!((mm(at, 1) - mm(&drill.1, 1) + 5.0).abs() < 0.5, "{at}");
    // The drag's answer read again, so the forms start from the file.
    frames(&mut h, "the window settles", |a| {
        a.opened().is_some_and(|w| w.idle() && !w.documents.saving)
    });
    // A note picked, its text written through its form.
    let note = file(&root)["annotations"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(_, a)| a["type"] == "note")
        .map(|(k, _)| k.clone())
        .expect("the fab document has notes");
    h.state_mut()
        .opened_mut()
        .unwrap()
        .documents
        .choose(Some(note.clone()));
    h.step();
    // The form's field is there; its text is set as typing would.
    h.get_by_label("Note text");
    // A template's note shows the template's own text, and says so.
    h.get_by_label("From the fab-notes template. Your first edit makes this text the note's own.");
    h.state_mut()
        .opened_mut()
        .unwrap()
        .documents
        .note
        .as_mut()
        .unwrap()
        .text = "1. BUILD TO IPC-6012 CLASS 2".into();
    h.step();
    h.get_by_label("Apply to note").click();
    frames(&mut h, "the note is written", |_| {
        file(&root)["annotations"][&note]["text"] == "1. BUILD TO IPC-6012 CLASS 2"
    });
    // Exported as PDF to the file the row names.
    let out = root.join("fab-out.pdf");
    h.state_mut().opened_mut().unwrap().documents.export_path = out.display().to_string();
    h.step();
    h.get_by_role_and_label(egui::accesskit::Role::Button, "Export")
        .click();
    // Every toast seen on the way: a note's lasts seconds, not the wait.
    let mut seen = std::collections::BTreeSet::new();
    let started = Instant::now();
    let mut busy = false;
    while !out.exists() {
        if let Some(w) = h.state().opened() {
            seen.extend(w.toasts.shown().iter().map(|t| t.text.clone()));
            busy |= !w.idle();
        }
        assert!(
            started.elapsed() < Duration::from_secs(240),
            "never exported; toasts {seen:?}; ever waiting on the daemon: {busy}"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    eprintln!("exported in {:?}", started.elapsed());
    std::thread::sleep(Duration::from_millis(200));
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF"));
}
