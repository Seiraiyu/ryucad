//! The canvas as lavapipe draws it, in both themes, within a tolerance
//! (design 519, Testing approach), and every control named for
//! accesskit (ryucad 11.E's rule).

mod common;

use common::{
    agent, breakout, breakout_in_git, buck_board, buck_board_in_git, daemon, differs, gpu,
    looks_as_it_did, one_at_a_time,
};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryu_app::testing::drawn_afresh;
use ryueda_app::ui::app::App;
use serde_json::json;
use std::path::Path;
use std::time::{Duration, Instant};

const W: f32 = 1200.0;
const H: f32 = 800.0;
fn loaded(root: &Path, dark: bool) -> Harness<'static, App> {
    loaded_block(root, dark, "breakout")
}

fn loaded_block(root: &Path, dark: bool, block: &str) -> Harness<'static, App> {
    let root = root.to_owned();
    let mut h = Harness::builder()
        .with_size(egui::vec2(W, H))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
    h.ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let want = if dark { "dark" } else { "light" };
    let end = Instant::now() + Duration::from_secs(30);
    while !h
        .state()
        .opened()
        .and_then(|w| w.scene.as_ref())
        .is_some_and(|s| s.theme == want && s.block == block)
        || !h.state().opened().is_some_and(|w| w.idle())
    {
        assert!(Instant::now() < end, "the sheet never drew");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // Flashes off: a picture mustn't catch a fade.
    h.state_mut().opened_mut().unwrap().flash_on = false;
    h.state_mut().opened_mut().unwrap().flash.clear();
    for _ in 0..4 {
        h.step();
    }
    h
}

#[test]
fn the_canvas_looks_as_it_did_in_both_themes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("snapshot");
    for (dark, name) in [(false, "canvas-light"), (true, "canvas-dark")] {
        let mut h = loaded(&root, dark);
        let img = drawn_afresh(&mut h);
        looks_as_it_did(&img, name);
    }
}

/// ryueda 25.D: R2 dragged two steps up and two left, the button still
/// down: faded where it was, drawn where it would land, a guide from its
/// pin along the row to J1's and up the column to U2's.
#[test]
fn a_dragged_part_and_its_guides_look_as_they_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("snapshot-drag");
    for (dark, name) in [(false, "drag-guide-light"), (true, "drag-guide-dark")] {
        let mut h = loaded(&root, dark);
        let cam = ryu_app::canvas::Camera {
            centre: [125.0, 85.0],
            zoom: 8.0,
        };
        h.state_mut().opened_mut().unwrap().camera = Some(cam);
        h.run_steps(3);
        let rect = h.get_by_label("Schematic sheet").rect();
        let px = [f64::from(rect.width()), f64::from(rect.height())];
        let on = |p: [f64; 2]| {
            let q = cam.to_screen(p, px);
            rect.left_top() + egui::vec2(q[0] as f32, q[1] as f32)
        };
        let at = {
            let sc = h.state().opened().unwrap().scene.as_ref().unwrap();
            let b = sc.owners[sc.owner("breakout/r2").unwrap()].boxed.unwrap();
            [b[0][0] + 1.1, (b[0][1] + b[1][1]) / 2.0]
        };
        let (from, to) = (on(at), on([at[0] - 2.4, at[1] + 2.4]));
        h.event(egui::Event::PointerMoved(from));
        h.step();
        h.event(egui::Event::PointerButton {
            pos: from,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
        for k in 1..=10 {
            h.event(egui::Event::PointerMoved(
                from + (to - from) * (k as f32 / 10.0),
            ));
            h.step();
        }
        // The part's properties are asked for as the press selects it: the
        // picture waits for them.
        let end = Instant::now() + Duration::from_secs(30);
        while !h.state().opened().is_some_and(|w| w.idle()) {
            assert!(Instant::now() < end, "the properties never came");
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        h.run_steps(2);
        let held = h.state().opened().unwrap().drag.clone().expect("a drag");
        assert_eq!(held.drag.parts, ["breakout/r2"]);
        let o = held
            .drag
            .offset([at[0] - 2.4, at[1] + 2.4], cam.zoom, false);
        assert_eq!((o.steps, o.guides.len()), ([-2, 2], 2));
        let img = drawn_afresh(&mut h);
        looks_as_it_did(&img, name);
    }
}

/// The buck's board in the Board tile: seen from the top, every layer,
/// flashes off, fitted.
fn board_loaded(root: &Path, dark: bool) -> Harness<'static, App> {
    board_loaded_in(root, dark, ("supply", "Board: buck"), egui::vec2(W, H))
}

/// `design`'s board named by its navigator `label`, as [`board_loaded`]
/// draws the buck's, in a window `size` big.
fn board_loaded_in(
    root: &Path,
    dark: bool,
    (design, label): (&str, &str),
    size: egui::Vec2,
) -> Harness<'static, App> {
    let root = root.to_owned();
    let mut h = Harness::builder()
        .with_size(size)
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
    h.ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let end = Instant::now() + Duration::from_secs(60);
    while !h
        .state()
        .opened()
        .is_some_and(|w| w.idle() && w.nav.boards_of(design).next().is_some())
    {
        assert!(Instant::now() < end, "the navigator never listed the board");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.step();
    h.get_by_label(label).click();
    while !h.state().opened().is_some_and(|w| {
        w.idle()
            && w.board
                .as_ref()
                .is_some_and(|b| b.scene.is_some() && b.camera.is_some())
    }) {
        assert!(Instant::now() < end, "the board never drew");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    let w = h.state_mut().opened_mut().unwrap();
    w.flash_on = false;
    w.flash.clear();
    let b = w.board.as_mut().unwrap();
    b.side = ryueda_app::core::board::Side::Top;
    b.layers.choose(ryueda_app::core::board::Preset::All);
    // Fitted afresh at the next frame.
    b.camera = None;
    for _ in 0..4 {
        h.step();
    }
    h
}

#[test]
fn board_looks_as_it_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-board-light");
    let mut h = board_loaded(&root, false);
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "board-light");
}

#[test]
fn board_looks_as_it_did_dark() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-board-dark");
    let mut h = board_loaded(&root, true);
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "board-dark");
}

/// The buck's fabrication document in the Documents tile (ryueda 20.F):
/// the sheet painted by ryu-app's sheet painter, its drill table chosen
/// (in the accent), the forms, findings and export row under it, every
/// one of their controls named.
#[test]
fn documents_look_as_they_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-documents");
    common::cli(
        &root,
        &[
            "board",
            "document",
            "create",
            common::buck_board::BOARD,
            "--type",
            "fabrication",
        ],
    );
    let mut h = board_loaded(&root, false);
    h.get_by_label("Documents").click();
    let end = Instant::now() + Duration::from_secs(60);
    while !h
        .state()
        .opened()
        .is_some_and(|w| w.idle() && w.documents.sheet.is_some() && w.documents.camera.is_some())
    {
        assert!(Instant::now() < end, "the document never drew");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    let w = h.state_mut().opened_mut().unwrap();
    let drill = w
        .documents
        .sheet
        .as_ref()
        .unwrap()
        .annotations
        .iter()
        .find(|f| f.kind == "table")
        .map(|f| f.key.clone());
    w.documents.choose(drill);
    for _ in 0..4 {
        h.step();
    }
    for label in [
        "Document sheet",
        "Document",
        "Fit sheet",
        "Add note",
        "Export as",
        "Export",
        "Browse",
    ] {
        assert!(h.query_by_label(label).is_some(), "nothing named {label}");
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons");
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "documents");
}

/// The buck's board with in1 current and the other layers dimmed
/// (ryueda 19.B, #1582): the ground plane on top, its vias' holes cut and
/// their edges ringed, the layer bar over the tile.
#[test]
fn board_single_layer_looks_as_it_did_dark() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-board-single");
    let mut h = board_loaded(&root, true);
    let b = h.state_mut().opened_mut().unwrap().board.as_mut().unwrap();
    b.layers.current = Some("copper.in1".into());
    b.layers.single = ryueda_app::core::board::Single::Dim;
    for _ in 0..4 {
        h.step();
    }
    h.get_by_label("Others dimmed");
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "board-single-layer-dark");
}

/// The buck's board compared with HEAD (plan 14.B): marks in the diff
/// colours, ghosts and the leader dashed, the compare bar over the tile
/// with its controls named.
#[test]
fn board_compare_looks_as_it_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board_in_git("snapshot-board-compare");
    let mut h = board_loaded(&root, false);
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    let end = Instant::now() + Duration::from_secs(60);
    while !h.state().opened().is_some_and(|w| {
        w.idle()
            && w.board
                .as_ref()
                .and_then(|b| b.scene.as_ref())
                .is_some_and(|s| s.compare.is_some())
    }) {
        assert!(Instant::now() < end, "the board's compare never drew");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
    for label in ["Both", "Working", "HEAD", "Stop"] {
        assert!(h.query_by_label(label).is_some(), "nothing named {label}");
    }
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "board-compare-light");
}

/// Find over the buck's board (ryueda 19.C): the query, its parsed text
/// and count by kind, its controls named, and the selection filter's
/// menu in the tab bar.
#[test]
fn board_find_looks_as_it_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-board-find");
    let mut h = board_loaded(&root, false);
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.find.open();
        w.find.typed("kind=via net=rail:gnd");
    }
    let end = Instant::now() + Duration::from_secs(30);
    while h.state().opened().unwrap().find.shown().is_none() {
        assert!(Instant::now() < end, "Find never answered");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
    for label in ["Find", "Recent", "Select", "Close", "Select: all"] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "board-find-light");
}

/// The Board tile's controls are named too (plan 14.A).
#[test]
fn every_board_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("names-board");
    let h = board_loaded(&root, false);
    for label in [
        "Board",
        "Top",
        "Bottom",
        "All",
        "Copper",
        "Side",
        "Layers",
        // The layer bar (ryueda 19.B).
        "top",
        "in1",
        "in2",
        "bottom",
        "All layers",
        "More",
        "copper.in1 colour",
        // The selection filter (ryueda 19.C).
        "Select: all",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons");
}

#[test]
fn every_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("names");
    let h = loaded(&root, false);
    for label in [
        "Schematic sheet",
        "Navigator",
        "Sheet",
        "Properties",
        "Findings",
        "Instructions",
        "Activity",
        "Edit",
        "View",
        "Tools",
        "Run check",
        "Breakout (breakout)",
        "Changes",
        "History",
        "Select: all",
    ] {
        assert!(h.query_by_label(label).is_some(), "nothing named {label}");
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons");
}

/// The compare bar's controls are named too (plan 13.A).
#[test]
fn every_compare_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("names-compare");
    let mut h = loaded(&root, false);
    agent(&root, "compare.set", json!({"rev": "HEAD"}));
    let end = Instant::now() + Duration::from_secs(30);
    while !h
        .state()
        .opened()
        .and_then(|w| w.scene.as_ref())
        .is_some_and(|s| s.against.is_some())
    {
        assert!(Instant::now() < end, "the compare never drew");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.step();
    for label in ["Both", "Working", "HEAD", "Stop"] {
        assert!(h.query_by_label(label).is_some(), "nothing named {label}");
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons");
}

#[test]
fn a_compare_looks_as_it_did_in_both_themes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout_in_git("snapshot-compare");
    // Both themes compared before either fails, so a change draws both
    // anew (`.new.png`, uploaded by CI) in one run.
    let mut failed = Vec::new();
    for (dark, name) in [(false, "compare-light"), (true, "compare-dark")] {
        let mut h = loaded(&root, dark);
        agent(&root, "compare.set", json!({"rev": "HEAD"}));
        let end = Instant::now() + Duration::from_secs(30);
        while !h
            .state()
            .opened()
            .is_some_and(|w| w.idle() && w.scene.as_ref().is_some_and(|s| s.against.is_some()))
        {
            assert!(Instant::now() < end, "the compare never drew");
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        h.state_mut().opened_mut().unwrap().flash.clear();
        for _ in 0..4 {
            h.step();
        }
        let img = drawn_afresh(&mut h);
        failed.extend(differs(&img, name));
        agent(&root, "compare.set", json!({"off": true}));
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

#[test]
fn a_halo_reads_on_white_paper() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = breakout("snapshot-halo");
    let mut h = loaded(&root, false);
    let w = h.state_mut().opened_mut().unwrap();
    w.flash
        .start("breakout/r1", Instant::now() + Duration::from_secs(3600));
    for _ in 0..4 {
        h.step();
    }
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "halo-light");
}

/// A merge in progress with its Conflicts tile, settled.
fn merge_shown(name: &str, dark: bool, size: egui::Vec2) -> Harness<'static, App> {
    let (_top, board) = common::merging(name, common::OURS, common::THEIRS);
    let root = board.clone();
    let mut h = Harness::builder()
        .with_size(size)
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
    h.ctx.set_theme(match dark {
        true => egui::Theme::Dark,
        false => egui::Theme::Light,
    });
    let end = Instant::now() + Duration::from_secs(60);
    while !h.state().opened().is_some_and(|w| {
        w.idle()
            && w.merge
                .as_ref()
                .is_some_and(|m| m.conflicts().iter().any(|c| c["kind"] == "refdes_clash"))
    }) {
        assert!(Instant::now() < end, "the merge never showed");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.state_mut().opened_mut().unwrap().flash_on = false;
    h.state_mut().opened_mut().unwrap().flash.clear();
    for _ in 0..4 {
        h.step();
    }
    h
}

/// The window made tall enough to show a tile's whole list, for a check of
/// its names: only what is in view is drawn (#2610).
fn tall(h: &mut Harness<'static, App>) {
    h.set_size(egui::vec2(W, 5.0 * H));
    for _ in 0..4 {
        h.step();
    }
}

/// The breakout's merge in the window: the Conflicts tile open, light.
#[test]
fn the_conflict_panel_looks_as_it_did_and_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let mut h = merge_shown("snapshot-conflicts", false, egui::vec2(W, H));
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "conflicts-light");
    tall(&mut h);
    for label in ["Conflicts", "Renumber (recommended)"] {
        assert!(h.query_by_label(label).is_some(), "nothing named {label}");
    }
    for label in ["Show", "Show ours", "Show theirs", "Copy"] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons");
}

/// Design 688's visual review: the breakout's and the RP2040's compare
/// against HEAD and the breakout's merge, light and dark, as one contact
/// sheet (`review-13b.png` in `RYUEDA_REVIEW_DIR`), for `cox visual`.
#[test]
#[ignore = "RYUEDA_REVIEW_DIR=<dir> cargo test -p ryueda-app --test snapshot review_pictures -- --ignored --test-threads=1"]
fn review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let wait = |h: &mut Harness<'static, App>, done: &dyn Fn(&App) -> bool| {
        let end = Instant::now() + Duration::from_secs(120);
        while !done(h.state()) {
            assert!(Instant::now() < end, "never drew");
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        h.state_mut().opened_mut().unwrap().flash.clear();
        for _ in 0..4 {
            h.step();
        }
    };
    let mut shots = Vec::new();
    for (root, block) in [
        (breakout_in_git("review-breakout"), "breakout"),
        (common::rp2040_in_git("review-rp2040"), "mitayi"),
    ] {
        for dark in [false, true] {
            let mut h = loaded_block(&root, dark, block);
            agent(&root, "compare.set", json!({"rev": "HEAD"}));
            wait(&mut h, &|a: &App| {
                a.opened().is_some_and(|w| {
                    w.idle() && w.scene.as_ref().is_some_and(|s| s.against.is_some())
                })
            });
            shots.push(drawn_afresh(&mut h));
            agent(&root, "compare.set", json!({"off": true}));
        }
    }
    let (_top, board) = common::merging("review-merge", common::OURS, common::THEIRS);
    for dark in [false, true] {
        let root = board.clone();
        let mut h = Harness::builder()
            .with_size(egui::vec2(W, H))
            .wgpu()
            .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
        h.ctx.set_theme(if dark {
            egui::Theme::Dark
        } else {
            egui::Theme::Light
        });
        wait(&mut h, &|a: &App| {
            a.opened().is_some_and(|w| {
                w.idle()
                    && w.merge
                        .as_ref()
                        .is_some_and(|m| m.conflicts().iter().any(|c| c["kind"] == "refdes_clash"))
            })
        });
        shots.push(drawn_afresh(&mut h));
    }
    // Light on the left, dark on the right; a row each.
    let (w, h) = shots[0].dimensions();
    let mut sheet = image::RgbaImage::new(w * 2, h * 3);
    for (i, img) in shots.iter().enumerate() {
        let (x, y) = (w * (i as u32 % 2), h * (i as u32 / 2));
        image::imageops::overlay(&mut sheet, img, i64::from(x), i64::from(y));
    }
    sheet.save(dir.join("review-13b.png")).unwrap();
}

/// The buck's board with an agent's request on U1, an assumption on C7
/// and a person's area, and the Comments tile open beside it (ryueda
/// 19.A): numbered pins in their authors' colours and amber, the area
/// dashed, the tile's rows and their controls named.
fn comments_loaded(root: &Path) -> Harness<'static, App> {
    let mut h = board_loaded(root, false);
    agent(
        root,
        "comment.add",
        json!({"type": "request", "text": "is U1's thermal pad stitched enough?",
               "pins": [{"ref": "buck:U1"}], "id": "q1"}),
    );
    agent(
        root,
        "comment.add",
        json!({"type": "assumption", "text": "C7 is 0.1 uF per the reference design",
               "confirm": "the TPS54331 datasheet", "pins": [{"ref": "buck:C7", "field": "value"}],
               "id": "a1"}),
    );
    agent(
        root,
        "comment.add",
        json!({"text": "keep this corner clear",
               "pins": [{"area": {"board": "buck", "box": [[0, 0], [6000000, 5000000]]}}],
               "id": "c1"}),
    );
    h.state_mut().opened_mut().unwrap().open_comments();
    let end = Instant::now() + Duration::from_secs(30);
    while !h
        .state()
        .opened()
        .is_some_and(|w| w.idle() && w.comments.list.len() == 3)
    {
        assert!(Instant::now() < end, "the comments never came");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
    h
}

#[test]
fn comments_look_as_they_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-comments");
    let mut h = comments_loaded(&root);
    let img = drawn_afresh(&mut h);
    looks_as_it_did(&img, "comments-light");
}

/// The Comments tile's controls are named (ryueda 19.A).
#[test]
fn every_comment_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("names-comments");
    let h = comments_loaded(&root);
    for label in [
        "Comments",
        "Comment on selection",
        "Request",
        "Assume",
        "Comment on area",
        "Settled too",
        "Mine",
        "Claim",
        "Resolve",
        "Confirm",
        "Corrected",
        "Reject",
        "Reply",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons");
}

/// The buck's board with the Rules tile open at its defaults (ryueda
/// 19.D): the tree, each rule's row with its source and floor.
fn rules_loaded(root: &Path) -> Harness<'static, App> {
    rules_shown(board_loaded(root, false))
}

/// The Rules tile opened at the board's defaults in `h`'s window.
fn rules_shown(mut h: Harness<'static, App>) -> Harness<'static, App> {
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.open_rules();
        w.rules.choose(ryueda_app::core::rules::Node::Board);
    }
    let end = Instant::now() + Duration::from_secs(30);
    while !h.state().opened().is_some_and(|w| {
        w.idle()
            && w.rules.show.is_some()
            && !w.rules.classes.is_empty()
            && !w.rules.labels.is_empty()
    }) {
        assert!(Instant::now() < end, "the rules never came");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
    h
}

/// The buck's board with a GND plane on In1 and ENIG, the Stackup tile
/// open (ryueda 19.D): the cross-section and the table. The buck pours
/// GND on In1 already, so no empty-plane warning shows here; the
/// RP2040's review picture is the one that has it.
fn stackup_loaded(root: &Path) -> Harness<'static, App> {
    stackup_planed(root, "buck", &[2]);
    stackup_shown(board_loaded(root, false))
}

/// `board`'s copper layers at `planes` (indices into the stackup's
/// layers: 2 is In1, 4 is In2) made GND planes and its finish ENIG, by
/// the agent.
fn stackup_planed(root: &Path, board: &str, planes: &[usize]) {
    let t = agent(root, "board.stackup", json!({"board": board}));
    let mut s = json!({"layers": t["layers"]});
    for l in s["layers"].as_array_mut().unwrap() {
        l.as_object_mut()
            .unwrap()
            .retain(|k, _| !["layer", "weight_oz", "role", "nets"].contains(&k.as_str()));
    }
    for &i in planes {
        s["layers"][i]["role"] = json!("plane");
        s["layers"][i]["nets"] = json!(["rail:gnd"]);
    }
    s["finish"] = json!("enig");
    agent(
        root,
        "board.edit",
        json!({"board": board, "stackup": s, "allow_errors": true}),
    );
}

/// The Stackup tile opened in `h`'s window.
fn stackup_shown(mut h: Harness<'static, App>) -> Harness<'static, App> {
    h.state_mut().opened_mut().unwrap().open_stackup();
    let end = Instant::now() + Duration::from_secs(30);
    while !h
        .state()
        .opened()
        .is_some_and(|w| w.idle() && w.stackup.answer.is_some())
    {
        assert!(Instant::now() < end, "the stackup never came");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
    h
}

#[test]
fn rules_look_as_they_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-rules");
    let mut h = rules_loaded(&root);
    looks_as_it_did(&drawn_afresh(&mut h), "rules-light");
}

/// The Rules tile wide enough for its tree beside its page (ryucad 59.F);
/// in the pictures' usual window the tree is above it.
#[test]
fn rules_in_a_wide_window_look_as_they_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-rules-wide");
    let size = egui::vec2(1800.0, H);
    let buck = ("supply", "Board: buck");
    let mut h = rules_shown(board_loaded_in(&root, false, buck, size));
    looks_as_it_did(&drawn_afresh(&mut h), "rules-wide-light");
}

/// Clicks the row of a finding that lint explains: What, Why and Fix.
fn pick_a_finding(h: &mut Harness<'static, App>) {
    let mut rows = h.query_all_by_label_contains("pcb_crowded");
    let row = rows.next().expect("a crowded cell").rect();
    let at = row.left_center() + egui::vec2(60.0, 0.0);
    drop(rows);
    h.hover_at(at);
    h.drag_at(at);
    h.drop_at(at);
    h.run_steps(4);
}

/// The Findings tab with its first finding picked and explained (ryucad
/// 59.F).
fn findings_loaded(root: &Path, dark: bool) -> Harness<'static, App> {
    let mut h = board_loaded(root, dark);
    h.get_all_by_label("Findings").next().unwrap().click();
    h.run_steps(4);
    pick_a_finding(&mut h);
    h
}

#[test]
fn findings_look_as_they_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-findings");
    let mut h = findings_loaded(&root, false);
    looks_as_it_did(&drawn_afresh(&mut h), "findings-light");
}

#[test]
fn stackup_looks_as_it_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-stackup");
    let mut h = stackup_loaded(&root);
    looks_as_it_did(&drawn_afresh(&mut h), "stackup-light");
}

/// The Rules and Stackup tiles' controls are named (ryueda 19.D).
#[test]
fn every_rules_and_stackup_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let unnamed = |h: &Harness<'static, App>| {
        h.query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count()
    };
    let root = buck_board("names-rules");
    let mut h = rules_loaded(&root);
    tall(&mut h);
    for label in [
        "Rules",
        "Board defaults",
        "Clearance between nets",
        "Apply",
        "Revert",
        "ERC",
        "Lint",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    assert_eq!(unnamed(&h), 0, "unnamed buttons in the Rules tile");
    drop(h);
    let root = buck_board("names-stackup");
    let h = stackup_loaded(&root);
    for label in [
        "Stackup",
        "Build",
        "Thickness",
        "Plane nets",
        "Finish",
        "Mask",
        "Silk",
        "Change preset…",
        "Add a layer pair",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    assert_eq!(unnamed(&h), 0, "unnamed buttons in the Stackup tile");
}

/// Task 25's review pictures (ryueda 19.D): the Rules and Stackup tiles
/// on the RP2040's board, light on the left and dark on the right, a row
/// each, as `review-19d.png` in `RYUEDA_REVIEW_DIR`. The window is wider
/// than the snapshots' so the table's εr and Loss columns and the
/// Tolerance field show. In1 and In2 are made GND planes, so the
/// impedance rows drop both; the RP2040 pours GND on In1 but only V3V3
/// on In2, so In2's empty-plane warning shows (In1 alone, as the plan's
/// e2e has it, gives none: the board already pours GND there). The
/// board's script takes minutes in a debug build:
/// `RYUEDA_REVIEW_DIR=… cargo test -p ryueda-app --release --test
/// snapshot -- --ignored rules_and_stackup_review_pictures`.
#[test]
#[ignore = "review pictures: RYUEDA_REVIEW_DIR=<dir>"]
fn rules_and_stackup_review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let size = egui::vec2(1800.0, 1000.0);
    let pico = ("pico", "Board: pico");
    let root = common::rp2040_board("review-19d");
    let mut shots = Vec::new();
    for dark in [false, true] {
        let mut h = rules_shown(board_loaded_in(&root, dark, pico, size));
        shots.push(drawn_afresh(&mut h));
    }
    stackup_planed(&root, "pico", &[2, 4]);
    for dark in [false, true] {
        let mut h = stackup_shown(board_loaded_in(&root, dark, pico, size));
        let warned = h
            .state()
            .opened()
            .unwrap()
            .stackup
            .answer
            .as_ref()
            .is_some_and(|a| {
                a["warnings"]
                    .as_array()
                    .is_some_and(|w| w.iter().any(|w| w["code"] == "stackup_plane_empty"))
            });
        assert!(
            warned,
            "the RP2040's In2 GND plane has no empty-plane warning"
        );
        shots.push(drawn_afresh(&mut h));
    }
    let (w, h) = shots[0].dimensions();
    let mut sheet = image::RgbaImage::new(w * 2, h * 2);
    for (i, img) in shots.iter().enumerate() {
        let (x, y) = (w * (i as u32 % 2), h * (i as u32 / 2));
        image::imageops::overlay(&mut sheet, img, i64::from(x), i64::from(y));
    }
    sheet.save(dir.join("review-19d.png")).unwrap();
}

/// The buck's board with the Library tile open beside the Navigator
/// (ryueda 19.E) on the TPS54331: its symbol and footprint previews,
/// fields and where-used, both datasheets given.
fn library_shown(mut h: Harness<'static, App>) -> Harness<'static, App> {
    use ryueda_app::core::library::Kind;
    let reference = "lib/self/libcomp/tps54331_tps54331";
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.open_library();
        w.library_choose(Kind::Libcomp, reference);
    }
    let end = Instant::now() + Duration::from_secs(30);
    while !h.state().opened().is_some_and(|w| {
        let p = &w.library.page;
        w.idle()
            && w.library
                .libs
                .first()
                .is_some_and(|l| Kind::ALL.iter().all(|k| l.rows.contains_key(k)))
            && p.show.is_some()
            && p.symbol.is_some()
            && p.footprint.is_some()
    }) {
        assert!(Instant::now() < end, "the library never came");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    for _ in 0..4 {
        h.step();
    }
    h
}

fn library_loaded(root: &Path) -> Harness<'static, App> {
    agent(
        root,
        "libcomp.edit",
        json!({"libcomp": "tps54331_tps54331",
               "maker_datasheet": "https://www.ti.com/lit/ds/symlink/tps54331.pdf",
               "datasheet": "https://dist.example/tps54331.pdf"}),
    );
    library_shown(board_loaded(root, false))
}

#[test]
fn library_looks_as_it_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("snapshot-library");
    let mut h = library_loaded(&root);
    looks_as_it_did(&drawn_afresh(&mut h), "library-light");
}

/// The Library tile's controls are named (ryueda 19.E).
#[test]
fn every_library_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("names-library");
    let h = library_loaded(&root);
    for label in [
        "Library",
        "Library search",
        "Category",
        "Maker",
        "Used in this design",
        "Copy reference",
        "Request…",
        "Symbol preview",
        "Footprint preview",
        "Maker's datasheet",
        "Distributor's datasheet",
        "Show U1",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons in the Library tile");
}

/// Task 21's review pictures (ryueda 19.E): the Library tile on the
/// buck's TPS54331, light on the left and dark on the right, as
/// `review-19e.png` in `RYUEDA_REVIEW_DIR`.
#[test]
#[ignore = "review pictures: RYUEDA_REVIEW_DIR=<dir>"]
fn library_review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let root = buck_board("review-19e");
    agent(
        &root,
        "libcomp.edit",
        json!({"libcomp": "tps54331_tps54331",
               "maker_datasheet": "https://www.ti.com/lit/ds/symlink/tps54331.pdf"}),
    );
    let mut shots = Vec::new();
    for dark in [false, true] {
        let mut h = library_shown(board_loaded(&root, dark));
        shots.push(drawn_afresh(&mut h));
    }
    let (w, h) = shots[0].dimensions();
    let mut sheet = image::RgbaImage::new(w * 2, h);
    for (i, img) in shots.iter().enumerate() {
        image::imageops::overlay(&mut sheet, img, i64::from(w * i as u32), 0);
    }
    sheet.save(dir.join("review-19e.png")).unwrap();
}

/// ryucad 59.A's visual review: the breakout's sheet in every look, light
/// and dark, and in high contrast, each as `look-<look>-<theme>.png` in
/// `RYUEDA_REVIEW_DIR`.
#[test]
#[ignore = "review pictures: RYUEDA_REVIEW_DIR=<dir>"]
fn looks_review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let root = breakout("review-looks");
    let set = |key: &str, value: &str| ryueda_app::core::prefs::set(key, value.into()).unwrap();
    for (look, contrast, name) in [
        ("drafting", "normal", "drafting"),
        ("graphite", "normal", "graphite"),
        ("studio", "normal", "studio"),
        ("drafting", "high", "high"),
    ] {
        set("ui.style", look);
        set("ui.contrast", contrast);
        for (dark, theme) in [(false, "light"), (true, "dark")] {
            let mut h = loaded(&root, dark);
            let img = drawn_afresh(&mut h);
            img.save(dir.join(format!("look-{name}-{theme}.png")))
                .unwrap();
        }
    }
    set("ui.style", "drafting");
    set("ui.contrast", "normal");
}

/// The Lint rules tile, as a lint finding's rule opens it.
fn open_lint_rules(w: &mut ryueda_app::core::window::Window) {
    w.show_rule_of(&ryueda_app::core::board::Finding {
        id: "l1".into(),
        code: "lint_rule".into(),
        severity: "warning".into(),
        message: String::new(),
        refs: Vec::new(),
        at: None,
        waived: false,
        rule: Some("project:passives".into()),
    });
}

/// ryucad 59.F's visual: ryueda's panels on the buck, light, dark and in
/// high contrast, each window as `<look>-<panel>.png` in
/// `RYUEDA_REVIEW_DIR`, and in `strips.txt` where its headings are.
#[test]
#[ignore = "review pictures: RYUEDA_REVIEW_DIR=<dir>"]
fn panels_review_pictures() {
    use ryueda_app::core::rules::Node;
    use ryueda_app::core::window::Window;
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let root = buck_board_in_git("review-59f");
    let fab = [
        "board",
        "document",
        "create",
        common::buck_board::BOARD,
        "--type",
        "fabrication",
    ];
    common::cli(&root, &fab);
    stackup_planed(&root, "buck", &[2]);
    drop(comments_loaded(&root));
    let set = |key: &str, value: &str| ryueda_app::core::prefs::set(key, value.into()).unwrap();
    let mut strips = String::new();
    for (name, contrast, dark) in [
        ("light", "normal", false),
        ("dark", "normal", true),
        ("high-light", "high", false),
        ("high-dark", "high", true),
    ] {
        set("ui.contrast", contrast);
        let size = egui::vec2(1500.0, 1400.0);
        let buck = ("supply", "Board: buck");
        let mut h = board_loaded_in(&root, dark, buck, size);
        let mut shot = |h: &mut Harness<'static, App>, panel: &str| {
            let end = Instant::now() + Duration::from_secs(60);
            while !h.state().opened().is_some_and(|w| w.idle()) {
                assert!(Instant::now() < end, "{panel} never settled");
                h.step();
                std::thread::sleep(Duration::from_millis(20));
            }
            h.run_steps(4);
            for n in h.query_all_by_role(egui::accesskit::Role::Heading) {
                strips += &format!("{name}-{panel} {:?}\n", n.rect());
            }
            let img = drawn_afresh(h);
            img.save(dir.join(format!("{name}-{panel}.png"))).unwrap();
        };
        h.state_mut().opened_mut().unwrap().go_to("buck/u1");
        shot(&mut h, "properties");
        for tab in ["Findings", "Changes", "History", "Activity", "Instructions"] {
            if tab == "Changes" {
                let w = h.state_mut().opened_mut().unwrap();
                w.set_compare(Some("HEAD".into()));
            }
            h.get_all_by_label(tab).next().unwrap().click();
            h.run_steps(4);
            if tab == "Findings" {
                pick_a_finding(&mut h);
            }
            shot(&mut h, &tab.to_lowercase());
        }
        h.state_mut().opened_mut().unwrap().set_compare(None);
        type Open = fn(&mut Window);
        let right: [(&str, Open); 5] = [
            ("comments", Window::open_comments),
            ("rules", Window::open_rules),
            ("stackup", Window::open_stackup),
            ("lint-rules", open_lint_rules),
            ("documents", Window::open_documents),
        ];
        for (panel, open) in right {
            open(h.state_mut().opened_mut().unwrap());
            h.run_steps(4);
            match panel {
                "rules" => {
                    let w = h.state_mut().opened_mut().unwrap();
                    w.rules.choose(Node::Class("power".into()));
                    w.rules.edits.insert("clearance".into(), "0.25 mm".into());
                    w.rules_edited(Instant::now());
                    let end = Instant::now() + Duration::from_secs(30);
                    while h.state().opened().unwrap().rules.preview.is_none() {
                        assert!(Instant::now() < end, "no preview");
                        h.step();
                        std::thread::sleep(Duration::from_millis(20));
                    }
                }
                "lint-rules" => h.get_by_label("Open Built-in").click(),
                _ => {}
            }
            shot(&mut h, panel);
        }
        drop(h);
        let mut h = merge_shown(
            &format!("review-59f-{name}"),
            dark,
            egui::vec2(1500.0, 1000.0),
        );
        shot(&mut h, "conflicts");
    }
    set("ui.contrast", "normal");
    std::fs::write(dir.join("strips.txt"), strips).unwrap();
}
