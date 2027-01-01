//! Scratch: v0.4.4's window looks drawn offscreen, a picture each, into RYUEDA_REVIEW_DIR.

mod common;

use common::{agent, buck_board, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::core::library::Kind;
use ryueda_app::ui::app::App;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

fn window(root: &Path, w: f32, h: f32) -> Harness<'static, App> {
    let root = root.to_owned();
    let h = Harness::builder()
        .with_size(egui::vec2(w, h))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
    h.ctx.set_theme(egui::Theme::Light);
    h
}

fn frames_to(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(240);
    while !done(h.state()) {
        assert!(Instant::now() < end, "the window never got {what}");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(6);
}

fn save(h: &mut Harness<'static, App>, name: &str) {
    if let Some(w) = h.state_mut().opened_mut() {
        w.flash.clear();
    }
    h.run_steps(4);
    let dir = PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    h.render()
        .unwrap()
        .save(dir.join(format!("{name}.png")))
        .unwrap();
    let (adapter, _, _) = ryueda_app::ui::smoke::headless().unwrap();
    let i = adapter.get_info();
    println!(
        "LOOK {name} drawn on {} {} {:?}",
        i.name, i.driver, i.backend
    );
}

#[test]
fn look_2247_another_sheet() {
    let _one = one_at_a_time();
    assert!(gpu());
    let root = common::rp2040_in_git("looks-rp2040");
    let mut h = window(&root, 1400.0, 900.0);
    frames_to(&mut h, "the first sheet", |a| {
        a.opened()
            .is_some_and(|w| w.idle() && w.scene.as_ref().is_some_and(|s| s.sheets.len() > 1))
    });
    save(&mut h, "2247-a-first-sheet");
    h.get_all_by_label_contains("C1 ")
        .next()
        .expect("C1 in the list")
        .click();
    frames_to(&mut h, "C1", |a| {
        a.opened()
            .is_some_and(|w| !w.selection.is_empty() && w.idle())
    });
    save(&mut h, "2247-b-zoomed-to-c1");
    for n in [2, 3] {
        let was = h
            .state()
            .opened()
            .unwrap()
            .scene
            .as_ref()
            .unwrap()
            .sheet
            .clone();
        let label = format!("Sheet {n}");
        h.get_all_by_label(&label)
            .next()
            .expect("the sheet's row")
            .click();
        frames_to(&mut h, "the sheet", |a| {
            a.opened()
                .is_some_and(|w| w.idle() && w.scene.as_ref().is_some_and(|s| s.sheet != was))
        });
        save(&mut h, &format!("2247-c-sheet-{n}"));
    }
}

#[test]
fn look_2248_narrow_3d() {
    let _one = one_at_a_time();
    assert!(gpu());
    let root = buck_board("looks-3d");
    let mut h = window(&root, 950.0, 800.0);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.get_by_label("Board: buck").click();
    frames_to(&mut h, "the board", |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some())
    });
    h.state_mut().opened_mut().unwrap().open_3d();
    frames_to(&mut h, "the 3D board", |a| {
        a.opened()
            .is_some_and(|w| w.idle() && w.view3d.model.is_some())
    });
    // "Top" is also a name on the Board tile, which is behind.
    for v in ["Top", "Bottom", "Iso"] {
        h.get_all_by_label(v).next().unwrap().click();
        h.run_steps(8);
        save(&mut h, &format!("2248-narrow-{}", v.to_lowercase()));
    }
}

#[test]
fn look_2251_and_2543_library() {
    let _one = one_at_a_time();
    assert!(gpu());
    let root = buck_board("looks-library");
    agent(
        &root,
        "libcomp.edit",
        json!({"libcomp": "r_47k", "maker_datasheet": "https://maker.example/r.pdf", "datasheet": "https://dist.example/r.pdf"}),
    );
    let mut h = window(&root, 1400.0, 1000.0);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.state_mut().opened_mut().unwrap().open_library();
    frames_to(&mut h, "the library", |a| {
        a.opened().is_some_and(|w| {
            w.library
                .libs
                .first()
                .is_some_and(|l| Kind::ALL.iter().all(|k| l.rows.contains_key(k)))
        })
    });
    h.state_mut().opened_mut().unwrap().show_board("buck");
    frames_to(&mut h, "the board in front", |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some())
    });
    save(&mut h, "2251-library-list");
    h.get_by_label("47k").click();
    // Show clicked as soon as it is there, the page still filling in.
    let end = Instant::now() + Duration::from_secs(60);
    while h.query_by_label("Show R1").is_none() {
        assert!(Instant::now() < end, "no Show R1");
        h.step();
    }
    println!(
        "LOOK clicked with the footprint's facts {}",
        if h.state().opened().unwrap().library.page.facts.is_some() {
            "in"
        } else {
            "still to come"
        }
    );
    save(&mut h, "2543-a-page-when-show-appears");
    h.get_by_label("Show R1").click();
    frames_to(&mut h, "R1 selected", |a| {
        a.opened()
            .is_some_and(|w| w.idle() && w.selection.iter().any(|r| r.ends_with("r1")))
    });
    assert!(
        h.query_by_label("Schematic sheet").is_some(),
        "the Sheet in front"
    );
    save(&mut h, "2543-b-after-show");
}
