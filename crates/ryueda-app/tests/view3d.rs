//! The 3D tile against a real daemon (ryueda 19.F): the buck with its
//! footprints' models meshed by the built ryucad, every modelled part
//! drawn; without ryucad, the banner and placeholders; a click on U1 in
//! 3D selecting it as the Board tile does; and a part moved by an agent
//! moving in 3D with no mesh asked again.

mod common;

use common::{
    agent, buck_modelled, daemon, gpu, looks_as_it_did, one_at_a_time, ryucad_exe, shared,
};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryu_app::testing::drawn_afresh;
use ryueda_app::core::view3d::View;
use ryueda_app::ui::app::App;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn window_in(root: &Path, dark: bool) -> Harness<'static, App> {
    let root = root.to_owned();
    let h = Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()));
    h.ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    h
}

/// Steps frames until `done` holds, 240 s at most (models are meshed by
/// ryucad meanwhile), saying where it was going when it times out.
fn frames_to(h: &mut Harness<'static, App>, what: &str, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(240);
    while !done(h.state()) {
        if Instant::now() >= end {
            let w = h.state().opened().unwrap();
            let toasts: Vec<String> = w.toasts.shown().iter().map(|t| t.text.clone()).collect();
            panic!(
                "the window never got {what}: toasts {toasts:?}, 3D error {:?}, meshes {:?}, errors {:?}, held {:?}",
                w.view3d.error,
                w.view3d.model.as_ref().map(|m| m.meshes.clone()),
                w.view3d.mesh_errors,
                w.view3d.meshes.keys().collect::<Vec<_>>()
            );
        }
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(4);
}

/// The modelled buck with the mesher `ryucad` (a path that may not
/// exist) and a parts cache of its own, so no other test's meshes are
/// found: the daemon the window starts reads both.
fn project(name: &str, ryucad: &Path) -> std::path::PathBuf {
    shared();
    // SAFETY: under `one_at_a_time`, before the window's daemon starts.
    unsafe {
        std::env::set_var("RYUCAD_EXE", ryucad);
        std::env::set_var("RYUEDA_CACHE_DIR", shared().join(format!("cache-{name}")));
    }
    buck_modelled(name)
}

/// The window on `root` with the Board tile on the buck and the 3D tile
/// open, its board built.
fn opened(root: &Path) -> Harness<'static, App> {
    opened_in(root, false)
}

fn opened_in(root: &Path, dark: bool) -> Harness<'static, App> {
    let mut h = window_in(root, dark);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.step();
    h.get_by_label("Board: buck").click();
    frames_to(&mut h, "the board", |a| {
        a.opened()
            .and_then(|w| w.board.as_ref())
            .is_some_and(|b| b.scene.is_some())
    });
    h.state_mut().opened_mut().unwrap().open_3d();
    frames_to(&mut h, "the 3D board", |a| {
        a.opened().is_some_and(|w| w.view3d.model.is_some())
    });
    h
}

/// Whether every part with a model has each of its meshes held and no
/// placeholder.
fn all_meshed(a: &App) -> bool {
    a.opened().is_some_and(|w| {
        let v = &w.view3d;
        v.model.as_ref().is_some_and(|m| {
            m.parts.iter().filter(|p| !p.models.is_empty()).all(|p| {
                p.placeholder.is_none() && p.models.iter().all(|i| v.meshes.contains_key(&i.key))
            })
        })
    })
}

/// Whether the board says no model can be drawn, and each part with one
/// has its placeholder for `reason`. Both, as the first can come a round
/// trip before the second: an answer since the token brings the meshes'
/// states without the parts, and the window then asks for the whole.
fn none_drawn(a: &App, reason: &str) -> bool {
    a.opened().is_some_and(|w| {
        let v = &w.view3d;
        v.no_models().is_some()
            && v.model.as_ref().is_some_and(|m| {
                m.parts
                    .iter()
                    .filter(|p| !p.models.is_empty())
                    .all(|p| p.placeholder.as_ref().is_some_and(|x| x.reason == reason))
            })
    })
}

#[test]
fn the_buck_in_3d_with_every_model_meshed_by_ryucad() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("view3d-meshed", &ryucad_exe());
    let mut h = opened(&root);
    frames_to(&mut h, "every model meshed", all_meshed);
    let w = h.state().opened().unwrap();
    let m = w.view3d.model.as_ref().unwrap();
    // The inductor, the regulator and the capacitors are modelled.
    for d in ["L1", "U1", "C1"] {
        let p = m.parts.iter().find(|p| p.designator == d).unwrap();
        assert!(
            !p.models.is_empty() && p.placeholder.is_none(),
            "{d}: {p:?}"
        );
    }
    assert!(!w.view3d.no_mesher());
    assert!(
        h.query_by_label("Install ryucad to see the parts' models")
            .is_none()
    );
    assert!(h.query_by_label("Board in 3D").is_some());
}

#[test]
fn without_ryucad_the_banner_shows_and_every_model_is_a_placeholder() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("view3d-none", Path::new("/no/such/ryucad"));
    let mut h = opened(&root);
    frames_to(&mut h, "no mesher", |a| none_drawn(a, "no_mesher"));
    let w = h.state().opened().unwrap();
    let m = w.view3d.model.as_ref().unwrap();
    assert!(m.parts.iter().filter(|p| !p.models.is_empty()).all(|p| {
        p.placeholder
            .as_ref()
            .is_some_and(|x| x.reason == "no_mesher")
    }));
    assert!(w.view3d.meshes.is_empty());
    h.get_by_label("Install ryucad to see the parts' models");
    // No ryucad: no Open in ryucad.
    assert!(h.query_by_label("Open in ryucad").is_none());
}

/// #2157: the 3D tile opened first, with no board in the Board tile yet:
/// it asks for the board's scene its faces are drawn from.
#[test]
fn the_3d_tile_alone_draws_the_boards_faces() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("view3d-alone", Path::new("/no/such/ryucad"));
    let mut h = window_in(&root, false);
    frames_to(&mut h, "the navigator", |a| {
        a.opened()
            .is_some_and(|w| w.nav.boards_of("supply").next().is_some())
    });
    h.state_mut().opened_mut().unwrap().open_3d();
    let end = Instant::now() + Duration::from_secs(60);
    while h
        .state()
        .opened()
        .and_then(|w| w.board.as_ref())
        .is_none_or(|b| b.scene.is_none())
    {
        assert!(Instant::now() < end, "no scene asked for the 3D board");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    h.run_steps(4);
    assert!(h.query_by_label("Board in 3D").is_some(), "3D in front");
}

/// #2153: a ryucad from before `mesh --step` (v0.13.2 and older) is said
/// once above the board, with its version and the one needed; updated in
/// its place, Try again draws every model.
#[cfg(unix)]
#[test]
fn a_ryucad_too_old_says_so_and_an_updated_one_draws_the_models() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let exe = shared().join("old-ryucad");
    let write = |body: &str| {
        let new = exe.with_extension("new");
        ryu_doc::testing::write_program(&new, &format!("#!/bin/sh\n{body}\n"));
        std::fs::rename(&new, &exe).unwrap();
    };
    write(
        r#"if [ "$1" = --version ]; then echo '{"ok":true,"result":{"ryucad":"0.13.2"}}'; exit; fi
echo '{"ok":false,"error":{"code":"usage","message":"unexpected argument --step found"}}'; exit 2"#,
    );
    let root = project("view3d-old", &exe);
    let mut h = opened(&root);
    frames_to(&mut h, "the ryucad too old", |a| {
        none_drawn(a, "mesher_too_old")
    });
    let w = h.state().opened().unwrap();
    let why = w.view3d.no_models().unwrap().to_owned();
    assert!(
        why.contains("(0.13.2) is too old") && why.contains(ryueda::mesher::RYUCAD_NEEDED),
        "{why}"
    );
    let m = w.view3d.model.as_ref().unwrap();
    for p in m.parts.iter().filter(|p| !p.models.is_empty()) {
        let x = p.placeholder.as_ref().unwrap();
        assert_eq!((x.reason.as_str(), &x.error), ("mesher_too_old", &None));
    }
    assert_eq!(h.query_all_by_label(&why).count(), 1);
    write(&format!("exec '{}' \"$@\"", ryucad_exe().display()));
    h.get_by_label("Try again").click();
    frames_to(&mut h, "every model meshed", all_meshed);
    assert_eq!(h.state().opened().unwrap().view3d.no_models(), None);
    assert!(h.query_by_label("Try again").is_none());
}

/// The part designated `d` in the 3D board.
fn designated<'a>(
    m: &'a ryueda_app::core::view3d::Board3d,
    d: &str,
) -> &'a ryueda_app::core::view3d::Part3d {
    m.parts
        .iter()
        .find(|p| p.designator == d)
        .unwrap_or_else(|| panic!("{d} in 3D"))
}

/// The 3D view's rect, once drawn.
fn view_rect(h: &Harness<'static, App>) -> egui::Rect {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Image && n.label().as_deref() == Some("Board in 3D")
    })
    .next()
    .expect("the 3D view")
    .rect()
}

#[test]
fn a_click_on_u1_in_3d_selects_it_and_a_move_moves_it_without_a_mesh_asked() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("view3d-pick", &ryucad_exe());
    let mut h = opened(&root);
    frames_to(&mut h, "every model meshed", all_meshed);
    // From the top, fitted, as the tile's Top does.
    let rect = view_rect(&h);
    let aspect = f64::from(rect.width()) / f64::from(rect.height());
    {
        let w = h.state_mut().opened_mut().unwrap();
        let v = &mut w.view3d;
        let m = v.model.as_ref().unwrap();
        let meshes = |k: &str| v.meshes.get(k).map(|x| &x.geom);
        let (lo, hi) = m.bounds(&meshes);
        let mut o = v.orbit.unwrap_or_default();
        o.view(View::Top);
        o.fit(lo, hi, aspect);
        v.orbit = Some(o);
    }
    h.run_steps(4);
    let rect = view_rect(&h);
    let aspect = f64::from(rect.width()) / f64::from(rect.height());
    let u1 = format!("{}:U1", common::buck_board::BOARD);
    // The middle of U1's model as the tile's camera shows it, checked
    // with the tile's own pick; else the nearest point of the view that
    // picks U1. From the top, U1's middle is under C7: the fixture gives
    // every capacitor `cyl_5x10`, a cylinder 5 mm across and 10 mm tall,
    // over U1's 1 × 2 × 3 mm box, so that point rightly picks C7 (seen on
    // lavapipe, and why the click there selected nothing U1-wise).
    let (at, how) = {
        let w = h.state().opened().unwrap();
        let v = &w.view3d;
        let model = v.model.as_ref().unwrap();
        let orbit = v.orbit.unwrap();
        let meshes = |k: &str| v.meshes.get(k).map(|x| &x.geom);
        let keep = |p: &ryueda_app::core::view3d::Part3d| v.controls.pickable(p);
        let picked = |q: egui::Pos2| {
            let ndc = [
                2.0 * f64::from(q.x - rect.left()) / f64::from(rect.width()) - 1.0,
                1.0 - 2.0 * f64::from(q.y - rect.top()) / f64::from(rect.height()),
            ];
            model.pick(&orbit.ray(ndc, aspect), &meshes, &keep, true)
        };
        let part = designated(model, "U1");
        let i = &part.models[0];
        let g = &v.meshes[&i.key].geom;
        let c = [0, 1, 2].map(|k| f64::from((g.lo[k] + g.hi[k]) / 2.0));
        let m = i.matrix;
        let p = [0, 1, 2]
            .map(|r| (0..3).map(|k| f64::from(m[k][r]) * c[k]).sum::<f64>() + f64::from(m[3][r]));
        let q = orbit.project(p, aspect).unwrap();
        let centre = egui::pos2(
            rect.left() + ((q[0] + 1.0) / 2.0) as f32 * rect.width(),
            rect.top() + ((1.0 - q[1]) / 2.0) as f32 * rect.height(),
        );
        match picked(centre) {
            Some(r) if r == u1 => (centre, format!("U1's middle at {centre:?}")),
            other => {
                let mut best: Option<egui::Pos2> = None;
                let mut y = rect.top() + 2.0;
                while y < rect.bottom() {
                    let mut x = rect.left() + 2.0;
                    while x < rect.right() {
                        let q = egui::pos2(x, y);
                        if picked(q).as_deref() == Some(u1.as_str())
                            && best.is_none_or(|b| q.distance(centre) < b.distance(centre))
                        {
                            best = Some(q);
                        }
                        x += 3.0;
                    }
                    y += 3.0;
                }
                let q = best.unwrap_or_else(|| {
                    panic!(
                        "no point of {rect:?} picks {u1}; U1's middle {centre:?} picks {other:?}"
                    )
                });
                (
                    q,
                    format!("{q:?}, U1's middle {centre:?} picking {other:?}"),
                )
            }
        }
    };
    eprintln!("clicking U1 at {how}");
    h.event(egui::Event::PointerMoved(at));
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    let end = Instant::now() + Duration::from_secs(30);
    while h
        .state()
        .opened()
        .is_some_and(|w| w.selection != [u1.as_str()])
    {
        if Instant::now() >= end {
            let w = h.state().opened().unwrap();
            panic!(
                "a click at {how} in {rect:?} selected {:?}, not {u1}",
                w.selection
            );
        }
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    // The agent moves L1: it moves in 3D, its mesh the one held.
    let (before, held) = {
        let w = h.state().opened().unwrap();
        let m = w.view3d.model.as_ref().unwrap();
        let l1 = designated(m, "L1");
        (
            l1.models[0].matrix[3][0],
            Arc::clone(&w.view3d.meshes[&l1.models[0].key]),
        )
    };
    agent(
        &root,
        "board.place",
        json!({"board": "buck", "ref": "L1", "at": ["22.8mm", "11.3mm"]}),
    );
    frames_to(&mut h, "L1 moved in 3D", |a| {
        a.opened()
            .and_then(|w| w.view3d.model.as_ref())
            .is_some_and(|m| (designated(m, "L1").models[0].matrix[3][0] - before).abs() > 1e-4)
    });
    let w = h.state().opened().unwrap();
    let l1 = designated(w.view3d.model.as_ref().unwrap(), "L1");
    assert!(
        Arc::ptr_eq(&held, &w.view3d.meshes[&l1.models[0].key]),
        "L1's mesh was asked again"
    );
}

/// The buck in 3D with every model meshed, from the tile's first view,
/// its toasts and flashes gone: what the snapshot and the review show.
fn meshed_shown(root: &Path, dark: bool) -> Harness<'static, App> {
    let mut h = opened_in(root, dark);
    frames_to(&mut h, "every model meshed", all_meshed);
    frames_to(&mut h, "an idle window", |a| {
        a.opened().is_some_and(|w| w.idle())
    });
    {
        let w = h.state_mut().opened_mut().unwrap();
        w.flash_on = false;
        w.flash.clear();
    }
    h.run_steps(4);
    h
}

/// The 3D tile as lavapipe draws it (ryueda 19.F): the buck's board with
/// its parts meshed by ryucad.
#[test]
fn board3d_looks_as_it_did_light() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("snapshot-board3d", &ryucad_exe());
    let mut h = meshed_shown(&root, false);
    looks_as_it_did(&drawn_afresh(&mut h), "board3d-light");
}

/// The 3D tile's controls are named (ryucad 11.E's rule), the
/// placeholders' list too.
#[test]
fn every_board3d_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("names-board3d", Path::new("/no/such/ryucad"));
    let mut h = opened(&root);
    frames_to(&mut h, "no mesher", |a| none_drawn(a, "no_mesher"));
    for label in [
        "Top",
        "Bottom",
        "Iso",
        "Side",
        "Components",
        "DNP",
        "Layers",
        "Substrate opacity",
        "Board in 3D",
        "Install ryucad to see the parts' models",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    assert!(
        h.query_all_by(|n| n.label().is_some_and(|l| l.starts_with("Placeholders (")))
            .next()
            .is_some(),
        "no placeholders' list"
    );
    let unnamed = h
        .query_all_by(|n| {
            n.role() == egui::accesskit::Role::Button
                && n.label().is_none_or(|l| l.trim().is_empty())
        })
        .count();
    assert_eq!(unnamed, 0, "unnamed buttons in the 3D tile");
}

/// Task 16's review pictures (ryueda 19.F): the buck in 3D, light on the
/// left and dark on the right, as `review-19f.png` in `RYUEDA_REVIEW_DIR`.
#[test]
#[ignore = "review pictures: RYUEDA_REVIEW_DIR=<dir>"]
fn board3d_review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUEDA_REVIEW_DIR").expect("RYUEDA_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let root = project("review-19f", &ryucad_exe());
    let mut shots = Vec::new();
    for dark in [false, true] {
        let mut h = meshed_shown(&root, dark);
        shots.push(drawn_afresh(&mut h));
    }
    let (w, h) = shots[0].dimensions();
    let mut sheet = image::RgbaImage::new(w * 2, h);
    for (i, img) in shots.iter().enumerate() {
        image::imageops::overlay(&mut sheet, img, i64::from(w * i as u32), 0);
    }
    sheet.save(dir.join("review-19f.png")).unwrap();
}

/// #2015: a part's pad and its schematic component mark the part in 3D
/// just as the part itself does.
#[test]
fn a_pad_and_a_component_mark_their_part_in_3d() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = project("view3d-marks", &ryucad_exe());
    let mut h = opened(&root);
    frames_to(&mut h, "every model meshed", all_meshed);
    let l1 = format!("{}:L1", common::buck_board::BOARD);
    let component = {
        let w = h.state().opened().unwrap();
        w.nav
            .occurrences_of("supply")
            .iter()
            .find(|(refdes, ..)| refdes == "L1")
            .map(|(.., local)| local.clone())
            .expect("L1 in the netlist")
    };
    // Clear of the tile beside it, whose text follows the selection.
    let rect = view_rect(&h).shrink(20.0);
    let mut seen = |refs: Vec<String>| {
        let w = h.state_mut().opened_mut().unwrap();
        w.select_refs(refs, ryueda_app::core::window::Mode::Replace);
        h.event(egui::Event::PointerGone);
        h.run_steps(4);
        let img = drawn_afresh(&mut h);
        let ppp = h.ctx.pixels_per_point();
        image::imageops::crop_imm(
            &img,
            (rect.left() * ppp) as u32,
            (rect.top() * ppp) as u32,
            (rect.width() * ppp) as u32,
            (rect.height() * ppp) as u32,
        )
        .to_image()
    };
    let plain = seen(vec![]);
    let part = seen(vec![l1.clone()]);
    assert!(plain != part, "a selected part isn't marked");
    assert!(seen(vec![format!("{l1}/1")]) == part, "its pad");
    assert!(seen(vec![component.clone()]) == part, "{component}");
    assert!(seen(vec!["supply/none".into()]) == plain, "no such part");
}
