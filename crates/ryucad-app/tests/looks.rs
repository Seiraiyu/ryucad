//! The window and the icon sheet in every look (design 199, Testing):
//! Drafting, Graphite and Studio, light and dark, and high contrast, each
//! compared with a picture of it within a tolerance, as the viewport's
//! snapshots are (`snapshot.rs`): the pictures are lavapipe's, other
//! adapters only check that something was drawn. The window is the
//! sample project's, 1600 by 1000, as the mockups draw it.
//! `UPDATE_SNAPSHOTS=1` draws them again; a failing run leaves its
//! picture beside its own as `*.new.png`.

mod common;

use common::{Project, gpu, ryucad};
use eframe::egui;
use egui_kittest::Harness;
use ryu_app::testing::drawn_afresh;
use ryucad_app::ui::app::{App, Screen};
use std::path::Path;
use std::time::{Duration, Instant};

/// A channel further off than this counts as a different pixel.
const CHANNEL: u8 = 24;
/// At most this share of pixels may differ.
const SHARE: f64 = 0.01;

/// What differs between two runs of the same build, so the exact compare
/// leaves it out: the Activity tile's newest row, where the annotation
/// just added shows its age (`1 s ago`) and its file, whose name is a new
/// random ID every run; and the Drawings picture's rows' ages.
/// `[left, top, right, bottom)` in pixels.
const VARIES: [(&str, [u32; 4]); 4] = [
    ("annotate", [282, 882, 720, 908]),
    ("direct", [282, 882, 720, 908]),
    ("redlines", [282, 882, 720, 908]),
    // The drawing's Activity rows' ages (`9 s ago`), down the tile.
    ("drawings", [282, 874, 346, 975]),
];

/// `RYUCAD_PICTURES_KEEP=<dir>` saves every picture this file draws in
/// `<dir>`; `RYUCAD_PICTURES_SAME=<dir>` requires each to be the one kept
/// there, pixel for pixel (ryueda 3.C: moving the shell into `ryu-app`
/// moves no pixel). Both on one adapter: the kept pictures are its own.
/// Only [`VARIES`] is left out. `RYUCAD_PICTURES_SAME_ONLY=<a,b>` holds
/// only the pictures named so (ryueda 20.F: the Drawings tile's, as its
/// painter moves into `ryu-app`).
fn same_as_kept(img: &image::RgbaImage, name: &str) {
    if let Some(only) = std::env::var_os("RYUCAD_PICTURES_SAME_ONLY")
        && !only.to_string_lossy().split(',').any(|n| n == name)
    {
        return;
    }
    if let Some(dir) = std::env::var_os("RYUCAD_PICTURES_KEEP") {
        let dir = Path::new(&dir);
        std::fs::create_dir_all(dir).unwrap();
        img.save(dir.join(format!("{name}.png"))).unwrap();
    }
    if let Some(dir) = std::env::var_os("RYUCAD_PICTURES_SAME") {
        let path = Path::new(&dir).join(format!("{name}.png"));
        let kept = image::open(&path)
            .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
            .to_rgba8();
        assert_eq!(kept.dimensions(), img.dimensions(), "{name}");
        let varies = |x: u32, y: u32| {
            VARIES.iter().any(|(n, [x0, y0, x1, y1])| {
                *n == name && (*x0..*x1).contains(&x) && (*y0..*y1).contains(&y)
            })
        };
        let moved = img
            .enumerate_pixels()
            .zip(kept.pixels())
            .filter(|((x, y, a), b)| a != b && !varies(*x, *y))
            .count();
        let new = path.with_extension("moved.png");
        if moved > 0 {
            img.save(&new).unwrap();
        }
        assert_eq!(
            moved,
            0,
            "{name}: {moved} pixels moved; see {}",
            new.display()
        );
    }
}

fn looks_as_it_did(lavapipe: bool, img: &image::RgbaImage, name: &str) {
    same_as_kept(img, name);
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/snapshots/{name}-lavapipe.png"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        img.save(&path).unwrap();
        return;
    }
    let first = img.get_pixel(0, 0);
    let drawn = img.pixels().filter(|p| *p != first).count();
    if !lavapipe {
        assert!(drawn > 5000, "{name}: drew {drawn} pixels");
        eprintln!("{name}: drawn, not compared (the picture is lavapipe's)");
        return;
    }
    let want = image::open(&path).unwrap().to_rgba8();
    assert_eq!(want.dimensions(), img.dimensions(), "{name}");
    let differ = img
        .pixels()
        .zip(want.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > CHANNEL))
        .count();
    let limit = (f64::from(img.width() * img.height()) * SHARE) as usize;
    if differ > limit {
        img.save(path.with_extension("new.png")).unwrap();
    }
    assert!(
        differ <= limit,
        "{differ} pixels differ (at most {limit}); see {name}-lavapipe.new.png"
    );
}

/// The looks, themes and contrasts the snapshots are taken in, with
/// their names.
const VARIANTS: [(&str, &str, &str, &str); 8] = [
    ("drafting", "light", "normal", "drafting-light"),
    ("drafting", "dark", "normal", "drafting-dark"),
    ("graphite", "light", "normal", "graphite-light"),
    ("graphite", "dark", "normal", "graphite-dark"),
    ("studio", "light", "normal", "studio-light"),
    ("studio", "dark", "normal", "studio-dark"),
    ("drafting", "light", "high", "high-light"),
    ("drafting", "dark", "high", "high-dark"),
];

/// Runs frames until `done` holds.
fn frames<T>(h: &mut Harness<'static, T>, done: impl Fn(&T) -> bool, seen: impl Fn(&T) -> String) {
    let t = Instant::now();
    loop {
        h.step();
        if done(h.state()) {
            return;
        }
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "timed out: {}",
            seen(h.state())
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The preferences a test sets and the window's user name are the whole
/// process's: one test at a time.
static ALONE: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[test]
fn the_window_and_the_icon_sheet_look_as_they_did() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    let info = adapter.get_info();
    let lavapipe = format!("{} {}", info.name, info.driver).contains("llvmpipe");
    // The window's name is the OS user's: the same in every picture.
    // SAFETY: set before any window reads it, the tests one at a time.
    unsafe { std::env::set_var("USER", "dana") };
    // The sample, as Open sample… writes it.
    let p = Project::named("sample");
    std::fs::remove_file(p.root.join("ryucad.json")).unwrap();
    std::fs::remove_file(p.root.join(".gitattributes")).unwrap();
    // And the agents' guide `init` writes beside it (ryucad 49.A).
    std::fs::remove_file(p.root.join("AGENTS.md")).unwrap();
    std::fs::remove_file(p.root.join("CLAUDE.md")).unwrap();
    ryucad_app::core::start::open_sample(ryucad(), &p.root).unwrap();
    for (look, theme, contrast, name) in VARIANTS {
        for (key, value) in [
            ("ui.style", look),
            ("ui.theme", theme),
            ("ui.contrast", contrast),
            ("ui.scale", "1"),
            ("ui.layout", "{}"),
        ] {
            p.ok(&["config", "set", key, value]);
        }
        // The icon sheet, in the look's palette.
        let (l, c) = (
            ryucad_app::ui::style::Look::parse(look),
            ryucad_app::ui::style::Contrast::parse(contrast),
        );
        let dark = theme == "dark";
        let mut sheet = Harness::builder()
            .with_size(egui::vec2(800.0, 2320.0))
            .wgpu()
            .build_ui(move |ui| {
                ryucad_app::ui::fonts::install(ui.ctx());
                ryucad_app::ui::style::apply(ui.ctx(), l, c);
                ui.ctx().set_theme(if dark {
                    egui::Theme::Dark
                } else {
                    egui::Theme::Light
                });
                let p = l.colours(dark, c);
                egui::Frame::new()
                    .fill(ryucad_app::ui::style::rgb(p.app))
                    .inner_margin(16)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ryucad_app::ui::tiles::tree::sheet(ui, &p);
                    });
            });
        sheet.run_steps(3);
        looks_as_it_did(
            lavapipe,
            &drawn_afresh(&mut sheet),
            &format!("icons-{name}"),
        );
        // The window over the sample, its model drawn and nothing under
        // the pointer.
        let root = p.root.clone();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1600.0, 1000.0))
            .wgpu()
            .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
        frames(
            &mut h,
            |a| match &a.screen {
                Screen::Opened(o) => {
                    o.ws.idle()
                        && o.ws.model.meshes.len() >= 2
                        && o.ws.session.settings.text("ui.style", "") == look
                        && o.ws.session.settings.text("ui.contrast", "") == contrast
                }
                _ => false,
            },
            |a| match &a.screen {
                Screen::Opened(o) => format!(
                    "idle {}, {} meshes, style {:?}, contrast {:?}",
                    o.ws.idle(),
                    o.ws.model.meshes.len(),
                    o.ws.session.settings.get("ui.style"),
                    o.ws.session.settings.get("ui.contrast")
                ),
                _ => "no project open".to_owned(),
            },
        );
        h.event(egui::Event::PointerGone);
        for _ in 0..20 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        // The settling frames may send a request of their own (the layout
        // saved, a reading asked again): wait for it to be answered rather
        // than judge one frame, so the picture is of the window at rest.
        frames(
            &mut h,
            |a| a.opened().ws.idle(),
            |a| format!("idle {}", a.opened().ws.idle()),
        );
        looks_as_it_did(lavapipe, &drawn_afresh(&mut h), &format!("window-{name}"));
    }
    // Annotate and Direct edit (ryucad 19.B): the sample, Drafting light,
    // the default tiles. One open comment, pinned with a point on the
    // bracket where `rig` places it as `plate` (the window shows `rig`,
    // and draws markers only of pins on what it shows), so Annotate's
    // picture has a marker; the agent's, so the window's own count is 0.
    for (key, value) in [
        ("ui.style", "drafting"),
        ("ui.theme", "light"),
        ("ui.contrast", "normal"),
        ("ui.layout", "{}"),
    ] {
        p.ok(&["config", "set", key, value]);
    }
    let body = p.ok(&["inspect", "bracket"])["bodies"][0].clone();
    let pin = format!(
        "rig/plate/{}/{}",
        body["solid"].as_str().unwrap(),
        body["faces"][0]["name"].as_str().unwrap()
    );
    p.ok(&[
        "annotations",
        "add",
        &pin,
        "--comment",
        "Thicker here",
        "--point",
        "0,0,0",
    ]);
    for (mode, name) in [
        (ryucad_app::core::modes::Mode::Annotate, "annotate"),
        (ryucad_app::core::modes::Mode::Edit, "direct"),
    ] {
        let root = p.root.clone();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1600.0, 1000.0))
            .wgpu()
            .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
        frames(
            &mut h,
            |a| {
                matches!(&a.screen, Screen::Opened(o) if o.ws.idle()
                    && o.ws.model.meshes.len() >= 2
                    && o.ws.annotations.loaded)
            },
            |_| "loading".into(),
        );
        h.state_mut().opened_mut().ws.set_mode(mode);
        h.event(egui::Event::PointerGone);
        for _ in 0..20 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        frames(
            &mut h,
            |a| a.opened().ws.idle(),
            |a| format!("idle {}", a.opened().ws.idle()),
        );
        looks_as_it_did(lavapipe, &drawn_afresh(&mut h), name);
    }
    // Marking up (ryucad 20.B): the Markup bar open in Annotate on the
    // sample, an arrow, an ellipse and a note on the glass and a stroke on
    // the bracket's top, in the person's colour, the camera locked.
    let root = p.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    frames(
        &mut h,
        |a| {
            matches!(&a.screen, Screen::Opened(o) if o.ws.idle()
                && o.ws.model.meshes.len() >= 2
                && o.ws.annotations.loaded)
        },
        |_| "loading".into(),
    );
    for _ in 0..10 {
        h.step();
    }
    {
        use ryucad_app::core::markup::Tool;
        let o = h.state_mut().opened_mut();
        o.ws.set_mode(ryucad_app::core::modes::Mode::Annotate);
        let camera = o.view.nav.camera.clone();
        let hh = camera.half_height(camera.distance());
        o.ws.open_markup(camera).unwrap();
        let m = o.ws.annotations.markup.as_mut().unwrap();
        let at = |x: f64, y: f64| [x * hh, y * hh];
        m.press(at(-0.6, 0.5));
        m.drag(at(-0.2, 0.15), false);
        m.release(1e-4);
        m.choose(Tool::Ellipse);
        m.press(at(0.1, -0.1));
        m.drag(at(0.45, 0.2), false);
        m.release(1e-4);
        m.choose(Tool::PenFaces);
        let key = ("rig".to_owned(), "plate/e1".to_owned());
        m.press_face(key.clone(), "rig/plate".into(), [0.01, 0.025, 0.008]);
        m.drag_face(Some((key.clone(), [0.02, 0.03, 0.008])));
        m.drag_face(Some((key, [0.035, 0.025, 0.008])));
        m.release(1e-4);
        m.choose(Tool::Text);
        m.press(at(-0.6, 0.6));
        m.typing.as_mut().unwrap().1 = "move the pin here".into();
        m.commit_text();
        m.comment = "And round this edge 2 mm".into();
    }
    h.event(egui::Event::PointerGone);
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    frames(
        &mut h,
        |a| a.opened().ws.idle(),
        |a| format!("idle {}", a.opened().ws.idle()),
    );
    looks_as_it_did(lavapipe, &drawn_afresh(&mut h), "redlines");
    // The Drawings tile (ryueda 20.F): a box's drawing, its sheet painted,
    // its dimension chosen, Drafting light. Pixel for pixel the same
    // before and after the painter moved into ryu-app
    // (`RYUCAD_PICTURES_KEEP`, then `RYUCAD_PICTURES_SAME`).
    let p = Project::new().with_drawing();
    for (key, value) in [
        ("ui.style", "drafting"),
        ("ui.theme", "light"),
        ("ui.contrast", "normal"),
        ("ui.layout", "{}"),
    ] {
        p.ok(&["config", "set", key, value]);
    }
    let root = p.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    frames(&mut h, |a| a.opened().ws.idle(), |_| "loading".into());
    let row = "d (drawing: Block)";
    for _ in 0..40 {
        h.step();
        if egui_kittest::kittest::Queryable::query_by_label(&h, row).is_some() {
            break;
        }
    }
    egui_kittest::kittest::Queryable::get_by_label(&h, row).click();
    frames(
        &mut h,
        |a| {
            a.opened().ws.idle()
                && a.opened()
                    .ws
                    .drawings
                    .sheet
                    .as_ref()
                    .is_some_and(|s| !s.notes.is_empty())
        },
        |_| "the drawing never drew".into(),
    );
    let d1 = Some(ryucad_app::core::drawings::Pick::Annotation("d1".into()));
    h.state_mut().opened_mut().ws.drawings.choose(d1);
    h.event(egui::Event::PointerGone);
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    frames(
        &mut h,
        |a| a.opened().ws.idle(),
        |a| format!("idle {}", a.opened().ws.idle()),
    );
    looks_as_it_did(lavapipe, &drawn_afresh(&mut h), "drawings");
}

/// Explode, Section, Motion and Measures (ryucad 59.C) over two bolts,
/// one sliding into the other: each tile with all it can hold, in Direct
/// edit, Drafting light. Only the tile is the picture.
#[test]
fn the_four_view_panels_look_as_they_did() {
    use egui_kittest::kittest::Queryable;
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    let info = adapter.get_info();
    let lavapipe = format!("{} {}", info.name, info.driver).contains("llvmpipe");
    // SAFETY: set before any window reads it, the tests one at a time.
    unsafe { std::env::set_var("USER", "dana") };
    let p = common::two_bolts();
    let steps = r#"[{"instances": ["b1", "b2"], "translate": [0, 0, 30]},
        {"instances": ["b2", "washer"], "translate": [0, "-5 mm", "12.5 mm"]},
        {"instances": ["b2"], "rotate": {"axis": [0, 0, 1], "angle": "90 deg"}}]"#;
    p.ok(&["explode", "save", "frame", "apart", "--steps", steps]);
    let lifted = r#"[{"instances": ["b2"], "translate": [0, 0, 30]}]"#;
    p.ok(&["explode", "save", "frame", "lifted", "--steps", lifted]);
    let drives = r#"[{"instances": ["b2"],
        "translate": {"direction": [-1, 0, 0], "from": "0 mm", "to": "40 mm"},
        "rotate": {"axis": {"origin": [40, 0, 0], "direction": [0, 0, 1]}, "from": "0 deg", "to": "45 deg"}}]"#;
    p.ok(&[
        "motion", "save", "frame", "slam", "--steps", "11", "--drives", drives,
    ]);
    let (b1, b2) = ("frame/b1", "frame/b2");
    for (name, more) in [
        ("Between the shanks", &["--min", "30", "--max", "36"][..]),
        ("Room for a washer", &["--min", "35"]),
        ("Pitch", &[]),
    ] {
        p.ok(&[&["measures", "save", b1, b2, "--name", name][..], more].concat());
    }
    for (key, value) in [
        ("ui.style", "drafting"),
        ("ui.theme", "light"),
        ("ui.contrast", "normal"),
        ("ui.layout", "{}"),
    ] {
        p.ok(&["config", "set", key, value]);
    }
    let root = p.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    let idle = |h: &mut Harness<'static, App>, done: &dyn Fn(&App) -> bool| {
        frames(
            h,
            |a| matches!(&a.screen, Screen::Opened(o) if o.ws.idle()) && done(a),
            |_| "a panel never had what it shows".into(),
        );
    };
    idle(&mut h, &|a| a.opened().ws.model.meshes.len() >= 2);
    (h.state_mut().opened_mut().ws).set_mode(ryucad_app::core::modes::Mode::Edit);
    let press = |h: &mut Harness<'static, App>, label: &str| {
        for _ in 0..40 {
            h.step();
            if h.query_by_label(label).is_some() {
                break;
            }
        }
        h.get_by_label(label).click();
        h.run_steps(2);
    };
    for (id, first) in [
        ("explode", "Exploded views, "),
        ("section", "Cutting planes, "),
        ("motion", "Motions, "),
        ("measures", "Saved measurements, "),
    ] {
        ryucad_app::ui::shell::open(&mut h.state_mut().opened_mut().tiles, id);
        match id {
            "explode" => {
                press(&mut h, "apart");
                let shown = |a: &App| a.opened().ws.assembly.explodes.shown.is_some();
                idle(&mut h, &shown);
            }
            "section" => {
                let ws = &mut h.state_mut().opened_mut().ws;
                ws.show_explode(None, None, true);
                let planes = [([0.0, 0.0, 1.0], 0.012), ([0.0, 0.6, 0.8], -0.0025)];
                ws.set_sections(
                    (planes.iter())
                        .map(|(n, d)| {
                            let p = ryucad::section::Plane::new([0.0; 3], *n).unwrap();
                            p.with_offset(*d)
                        })
                        .collect::<Vec<_>>(),
                );
                idle(&mut h, &|a| a.opened().ws.view.sections.planes.len() == 2);
            }
            "motion" => {
                press(&mut h, "slam");
                idle(&mut h, &|a| a.opened().ws.assembly.motions.frames_current());
                press(&mut h, "Sweep");
                let swept = |a: &App| {
                    let w = a.opened().ws.assembly.motions.sweep.as_ref();
                    w.is_some_and(|w| w.loaded)
                };
                idle(&mut h, &swept);
                h.state_mut().opened_mut().ws.jump_motion(0.5);
            }
            _ => {
                // It opens in the short row at the window's foot.
                h.set_size(egui::vec2(1000.0, 2000.0));
                let row = "Room for a washer, 34 mm, × at least 35";
                press(&mut h, row);
            }
        }
        h.event(egui::Event::PointerGone);
        for _ in 0..20 {
            h.step();
            std::thread::sleep(Duration::from_millis(20));
        }
        idle(&mut h, &|_| true);
        let img = drawn_afresh(&mut h);
        // From its first heading, as wide as its tile.
        let head = h.get_by(|n| n.label().is_some_and(|l| l.starts_with(first)));
        let head = head.rect();
        let (x, y) = (head.left().floor() as u32, head.top().floor() as u32);
        let (wide, high) = (head.width() as u32, 480.min(img.height() - y - 30));
        let tile = image::imageops::crop_imm(&img, x, y, wide, high).to_image();
        looks_as_it_did(lavapipe, &tile, &format!("panel-{id}"));
    }
}

/// A window on `p` in Drafting light, Direct edit, with its model read.
fn editing(p: &Project) -> Harness<'static, App> {
    for (key, value) in [
        ("ui.style", "drafting"),
        ("ui.theme", "light"),
        ("ui.contrast", "normal"),
        ("ui.layout", "{}"),
    ] {
        p.ok(&["config", "set", key, value]);
    }
    let root = p.root.clone();
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1200.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
    settled(&mut h, |a| !a.opened().ws.model.parts.is_empty());
    (h.state_mut().opened_mut().ws).set_mode(ryucad_app::core::modes::Mode::Edit);
    h
}

fn settled(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    frames(
        h,
        |a| matches!(&a.screen, Screen::Opened(o) if o.ws.idle()) && done(a),
        |_| "a panel never had what it shows".into(),
    );
}

/// Tile `id` alone, as the picture `panel-<id>`.
fn tile_looks_as_it_did(
    h: &mut Harness<'static, App>,
    id: &str,
    lavapipe: bool,
    done: impl Fn(&App) -> bool,
) {
    let name = format!("panel-{id}");
    tile_looks_so(h, id, &name, lavapipe, done, |_| {});
}

/// Tile `id` alone as the picture `name`, once `fixed` has set what differs
/// by the run: ages, commits and folders.
fn tile_looks_so(
    h: &mut Harness<'static, App>,
    id: &str,
    name: &str,
    lavapipe: bool,
    done: impl Fn(&App) -> bool,
    fixed: impl Fn(&mut App),
) {
    ryucad_app::ui::shell::open(&mut h.state_mut().opened_mut().tiles, id);
    settled(h, done);
    h.event(egui::Event::PointerGone);
    for _ in 0..20 {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
    settled(h, |_| true);
    fixed(h.state_mut());
    // A toast over the tile isn't the tile's.
    h.state_mut().opened_mut().ws.toasts = Default::default();
    h.step();
    let img = drawn_afresh(h);
    let tiles = &h.state().opened().tiles;
    let pane = ryucad_app::ui::shell::find(tiles, id).unwrap();
    let r = tiles.tiles.rect(pane).expect("the tile is on screen");
    // A drawing's findings are under its sheet.
    let most = if id == "drawings" { 1000 } else { 640 };
    let (x, y) = (r.left().ceil() as u32, r.top().ceil() as u32);
    let (wide, high) = (r.width() as u32, (r.height() as u32).min(most));
    let tile = image::imageops::crop_imm(&img, x, y, wide, high).to_image();
    looks_as_it_did(lavapipe, &tile, name);
}

/// The strip over the model (ryucad 60.A) in each of its states, one under
/// another, light, dark and both high contrasts. The whole windows are kept
/// by `RYUCAD_PICTURES_KEEP` alone, to look at.
#[test]
fn the_strip_looks_as_it_did() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    let info = adapter.get_info();
    let lavapipe = format!("{} {}", info.name, info.driver).contains("llvmpipe");
    // SAFETY: set before any window reads it, the tests one at a time.
    unsafe { std::env::set_var("USER", "dana") };
    // A desk lamp: a base and a post, an arm, and a head whose bulb the arm
    // has a spare of; and a shim nothing uses.
    let p = Project::named("desk-lamp");
    for (part, kind, params, colour) in [
        (
            "base",
            "cylinder",
            &["radius=60", "height=12"][..],
            "#5b6470",
        ),
        ("post", "cylinder", &["radius=6", "height=220"], "#aeb6c0"),
        ("tube", "box", &["x=160", "y=10", "z=10"], "#aeb6c0"),
        (
            "shade",
            "cone",
            &["radius=50", "top_radius=16", "height=60"],
            "#2f7f86",
        ),
        ("bulb", "sphere", &["radius=18"], "#f2d06b"),
        ("shim", "box", &["x=20", "y=20", "z=1"], "#aeb6c0"),
    ] {
        p.ok(&["part", "create", part]);
        let mut add = vec!["feature", "add", part, kind, "--id", "body"];
        for v in params {
            add.extend(["--param", v]);
        }
        p.ok(&add);
        p.ok(&["colour", part, "--colour", colour]);
    }
    for (asm, places) in [
        ("head", &[("shade", "0,0,0"), ("bulb", "0,0,-6")][..]),
        (
            "arm",
            &[
                ("tube", "0,-5,0"),
                ("bulb", "0,0,28"),
                ("head", "160,0,-40"),
            ],
        ),
        (
            "lamp",
            &[("base", "0,0,0"), ("post", "0,0,12"), ("arm", "0,0,232")],
        ),
    ] {
        p.ok(&["part", "create", asm, "--assembly"]);
        for (of, at) in places {
            p.ok(&[
                "feature", "add", asm, "instance", "--id", of, "--of", of, "--origin", at,
            ]);
        }
    }
    for (look, theme, contrast, name) in VARIANTS {
        if look != "drafting" {
            continue;
        }
        for (key, value) in [
            ("ui.style", look),
            ("ui.theme", theme),
            ("ui.contrast", contrast),
            ("ui.scale", "1"),
            ("ui.layout", "{}"),
        ] {
            p.ok(&["config", "set", key, value]);
        }
        p.ok(&["focus", "--project"]);
        let root = p.root.clone();
        let mut h = Harness::builder()
            .with_size(egui::vec2(1600.0, 1000.0))
            .wgpu()
            .build_eframe(move |cc| App::open(&cc.egui_ctx, Some(&root), ryucad()));
        settled(&mut h, |a| {
            let o = a.opened();
            o.ws.model.parts.len() == 9 && o.ws.session.settings.text("ui.contrast", "") == contrast
        });
        let mut strips = Vec::new();
        for (state, open, by) in [
            ("top", "lamp", None),
            ("part", "tube", None),
            ("several", "bulb", None),
            ("unused", "shim", None),
            ("agent", "head", Some("agent")),
        ] {
            match by {
                Some(by) => drop(p.ok(&["--as", by, "focus", open])),
                None => (h.state_mut().opened_mut().ws).open_part(Some(open.into()), None),
            }
            settled(&mut h, |a| a.opened().ws.model.open_name() == Some(open));
            h.event(egui::Event::PointerGone);
            for _ in 0..20 {
                h.step();
                std::thread::sleep(Duration::from_millis(20));
            }
            settled(&mut h, |_| true);
            h.state_mut().opened_mut().ws.toasts = Default::default();
            h.step();
            let img = drawn_afresh(&mut h);
            if let Some(dir) = std::env::var_os("RYUCAD_PICTURES_KEEP") {
                std::fs::create_dir_all(&dir).unwrap();
                img.save(Path::new(&dir).join(format!("open-{state}-{name}.png")))
                    .unwrap();
            }
            let view = h.state().opened().view.rect;
            let high = ryu_app::panel::path::HEIGHT as u32;
            let strip = image::imageops::crop_imm(
                &img,
                view.left().ceil() as u32,
                view.top() as u32 - high,
                view.width() as u32,
                high,
            );
            strips.push(strip.to_image());
        }
        let (wide, high) = strips[0].dimensions();
        let mut all = image::RgbaImage::new(wide, high * strips.len() as u32);
        for (i, s) in strips.iter().enumerate() {
            image::imageops::replace(&mut all, s, 0, i64::from(high) * i as i64);
        }
        looks_as_it_did(lavapipe, &all, &format!("strip-{name}"));
    }
}

/// The right-hand panels of ryucad 59.D, each with all it can hold, in
/// Direct edit, Drafting light. Only the tile is the picture.
#[test]
fn the_eight_edit_panels_look_as_they_did() {
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    let info = adapter.get_info();
    let lavapipe = format!("{} {}", info.name, info.driver).contains("llvmpipe");
    // SAFETY: set before any window reads it, the tests one at a time.
    unsafe { std::env::set_var("USER", "dana") };
    let key = |part: &str, f: &str| (part.to_owned(), f.to_owned());

    // A box with a rounded edge, sized by parameters, annotated.
    let p = Project::new().with_part();
    let up = common::face_up(&p, "p", "base", 1.0);
    let edges = p.ok(&["inspect", "p", "base"])["bodies"][0]["edges"].clone();
    let edges: Vec<String> = (edges.as_array().unwrap().iter())
        .filter(|e| {
            e["curve"]["dir"][2]
                .as_f64()
                .is_some_and(|z| z.abs() == 1.0)
        })
        .map(|e| format!("p/base/{}", e["name"].as_str().unwrap()))
        .collect();
    p.ok(&["pdm", "init"]);
    p.ok(&["param", "set", "--project", "wall=4 mm"]);
    p.ok(&[
        "param",
        "set",
        "p",
        "gap=0.2 mm",
        "soft_r=1 mm",
        "spare=3 mm",
    ]);
    p.ok(&[
        "feature", "add", "p", "fillet", "--id", "soft", "--radius", "soft_r", "--edge", &edges[0],
        "--edge", &edges[1], "--edge", &edges[2],
    ]);
    let p = p.committed();
    p.ok(&["feature", "edit", "p", "soft", "--radius", "soft_r * 2"]);
    p.ok(&["param", "set", "p", "gap=0.3 mm"]);
    p.ok(&["param", "set", "--project", "wall=4.5 mm"]);
    p.ok(&["props", "set", "p", "number=100-0042"]);
    let face = format!("p/base/{up}");
    let made = p.ok(&[
        "annotations",
        "add",
        &face,
        &edges[3],
        "--comment",
        "Round these two.",
    ]);
    let id = made["annotation"]["id"].as_str().unwrap();
    p.ok(&[
        "--as",
        "claude-1",
        "annotations",
        "reply",
        id,
        "1 mm or 2 mm?",
    ]);
    p.ok(&["annotations", "reply", id, "2 mm"]);
    p.ok(&[
        "--as",
        "claude-1",
        "assume",
        "feature:p/base",
        "--comment",
        "The base is 20 mm wide",
        "--confirm",
        "the drawing",
    ]);
    let mut h = editing(&p);
    let chosen = key("p", "soft");
    let o = h.state_mut().opened_mut();
    o.view.chosen = Some(chosen.clone());
    o.ws.open_form(Some(chosen));
    settled(&mut h, |a| a.opened().ws.forms.form.is_some());
    // One edge taken out, and a size typed, neither applied.
    {
        let f = h.state_mut().opened_mut().ws.forms.form.as_mut().unwrap();
        let g = &mut f.blend.as_mut().unwrap().groups[0];
        let out = g.edges.chosen[1].clone();
        g.edges.toggle(&out);
        g.sizes[0].1.text = "soft_r * 3".into();
    }
    tile_looks_as_it_did(&mut h, "properties", lavapipe, |_| true);
    h.state_mut()
        .opened_mut()
        .ws
        .forms
        .form
        .as_mut()
        .unwrap()
        .revert();
    ryucad_app::ui::shell::open(&mut h.state_mut().opened_mut().tiles, "parameters");
    settled(&mut h, |a| a.opened().ws.parameters.params.is_some());
    let gap = |h: &mut Harness<'static, App>, text: Option<&str>| {
        let list = &mut h.state_mut().opened_mut().ws.parameters.params;
        let f = &mut list.as_mut().unwrap().params[0].field;
        f.text = text.map_or(f.read.clone(), str::to_owned);
    };
    gap(&mut h, Some("0.4 mm"));
    tile_looks_as_it_did(&mut h, "parameters", lavapipe, |_| true);
    gap(&mut h, None);
    tile_looks_as_it_did(&mut h, "equations", lavapipe, |_| true);
    let annotated = |a: &App| a.opened().ws.annotations.all.len() == 2;
    settled(&mut h, annotated);
    {
        // When each was made is the only thing that differs by the run.
        let a = &mut h.state_mut().opened_mut().ws.annotations;
        for e in a.all.values_mut() {
            for s in e.assumption.iter_mut().flat_map(|m| &mut m.trail) {
                s.at = "2026-12-12T09:14:00Z".to_owned();
            }
        }
        a.generation += 1;
        // The comment, not the assumption: their IDs are random.
        let mut all = a.all.iter();
        a.chosen_annotation = (all.find(|(_, e)| e.assumption.is_none())).map(|(k, _)| k.clone());
    }
    tile_looks_as_it_did(&mut h, "annotations", lavapipe, annotated);
    tile_looks_as_it_did(&mut h, "assumptions", lavapipe, annotated);
    (h.state_mut().opened_mut().ws).set_compare(Some("HEAD".to_owned()));
    tile_looks_as_it_did(&mut h, "changes", lavapipe, |a| {
        let c = a.opened().ws.comparing.compare.as_ref();
        c.is_some_and(|c| c.loaded && c.ghosts.len() == c.wanted.len())
    });
    drop(h);

    // A bent plate, placed twice.
    let p = Project::new().with_sheet_metal();
    p.ok(&["feature", "delete", "p", "u"]);
    p.ok(&["pdm", "init"]);
    p.ok(&["part", "create", "frame", "--assembly"]);
    for i in ["left", "right"] {
        p.ok(&[
            "feature", "add", "frame", "instance", "--id", i, "--of", "p",
        ]);
    }
    let mut h = editing(&p);
    let o = h.state_mut().opened_mut();
    o.view.chosen = Some(key("p", "plate"));
    o.ws.set_focus(Some("p".to_owned()));
    tile_looks_as_it_did(&mut h, "part", lavapipe, |a| {
        let pdm = &a.opened().ws.pdm;
        pdm.props.is_some() && pdm.where_used.is_some()
    });
    drop(h);

    // A merge both sides changed.
    let p = Project::new().with_part().committed().diverged();
    assert!(!p.try_git(&["merge", "--no-edit", "theirs"]));
    let mut h = editing(&p);
    tile_looks_as_it_did(&mut h, "conflicts", lavapipe, |a| {
        a.opened().ws.branches.merge.is_some()
    });
}

/// The bottom panels of ryucad 59.E, each with all it can hold, in Direct
/// edit, Drafting light. Only the tile is the picture.
#[test]
fn the_eight_bottom_panels_look_as_they_did() {
    use serde_json::json;
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    let info = adapter.get_info();
    let lavapipe = format!("{} {}", info.name, info.driver).contains("llvmpipe");
    // SAFETY: set before any window reads it, the tests one at a time.
    unsafe { std::env::set_var("USER", "dana") };

    // An assembly of three parts, one of them numbered and released.
    let p = Project::new().with_drawing();
    for part in ["bolt", "washer"] {
        p.ok(&["part", "create", part]);
    }
    p.ok(&["part", "create", "frame", "--assembly"]);
    for (id, of) in [
        ("b1", "p"),
        ("s1", "bolt"),
        ("s2", "bolt"),
        ("w1", "washer"),
    ] {
        p.ok(&[
            "feature", "add", "frame", "instance", "--id", id, "--of", of,
        ]);
    }
    p.ok(&["pdm", "init"]);
    p.ok(&[
        "props",
        "set",
        "p",
        "number=100-0042",
        "name=Block",
        "make_buy=make",
    ]);
    p.ok(&["props", "set", "bolt", "number=200-0012", "make_buy=buy"]);
    let (_lib, url) = common::library();
    p.ok(&["deps", "add", &url]);
    let p = p.committed();
    p.ok(&["release", "propose", "p", "--note", "First issue"]);
    p.git(&["add", "."]);
    p.git(&["commit", "-q", "-m", "Release the block"]);
    p.ok(&[
        "--as",
        "agent-b",
        "worktree",
        "add",
        "../arm",
        "-b",
        "arm",
        "--no-warm",
    ]);
    p.git(&["branch", "thicker-walls"]);
    p.ok(&["feature", "edit", "p", "b", "--param", "x=45"]);
    p.ok(&[
        "--as", "claude-1", "feature", "edit", "p", "b", "--param", "y=32",
    ]);

    let mut h = editing(&p);
    // Room for every row of the bottom tiles.
    h.set_size(egui::vec2(1600.0, 2200.0));
    let o = h.state_mut().opened_mut();
    o.ws.set_focus(Some("frame".to_owned()));
    let bom = |a: &App| a.opened().ws.pdm.bom.root.as_deref() == Some("frame");
    ryucad_app::ui::shell::open(&mut h.state_mut().opened_mut().tiles, "bom");
    settled(&mut h, bom);
    // A number typed, not yet set.
    let t = &mut h.state_mut().opened_mut().ws.pdm.bom;
    let line = t.tree[1].clone();
    t.edit(&line);
    t.editing.as_mut().unwrap().text = "30".into();
    tile_looks_so(&mut h, "bom", "panel-bom", lavapipe, bom, |_| {});
    h.state_mut().opened_mut().ws.pdm.bom.editing = None;

    // The commit compared with is filled.
    let days = |n: u64| {
        let now = std::time::SystemTime::now();
        let since = now.duration_since(std::time::UNIX_EPOCH).unwrap();
        since.as_secs() - n * 86_400 - 3_600
    };
    let commits = |a: &App| a.opened().ws.activity.history.is_some();
    tile_looks_so(&mut h, "history", "panel-history", lavapipe, commits, |a| {
        let t = &mut a.opened_mut().ws.activity;
        let list = t.history.as_mut().unwrap()["commits"].as_array_mut();
        for (k, c) in list.unwrap().iter_mut().enumerate() {
            c["id"] = json!(["4b1de77a02c4", "90c2f1ab6e55"][k % 2]);
            c["time"] = json!(days(k as u64 + 2));
        }
        t.history_rev += 1;
    });
    tile_looks_so(
        &mut h,
        "branches",
        "panel-branches",
        lavapipe,
        |a| !a.opened().ws.branches.previews.is_empty(),
        |_| {},
    );
    tile_looks_so(
        &mut h,
        "deps",
        "panel-deps",
        lavapipe,
        |a| !a.opened().ws.deps.rows.is_empty(),
        |a| {
            let t = &mut a.opened_mut().ws.deps;
            t.rows[0].url = "https://example.com/fasteners".into();
            t.rev += 1;
        },
    );
    let entries = |a: &App| !a.opened().ws.activity.entries.is_empty();
    tile_looks_so(
        &mut h,
        "activity",
        "panel-activity",
        lavapipe,
        entries,
        |a| {
            let t = &mut a.opened_mut().ws.activity;
            let all = t.entries.len() as u64;
            for (k, e) in t.entries.iter_mut().enumerate() {
                e["time_ms"] = json!(days(all - k as u64) * 1000);
            }
            t.generation += 1;
        },
    );
    // A command waiting for its keys, and why the last were refused.
    let s = &mut h.state_mut().opened_mut().shortcuts;
    s.search = "zoom".into();
    s.capturing = Some("view.fit_selection");
    s.refused = Some("F is already Zoom to fit (view.fit).".into());
    tile_looks_so(
        &mut h,
        "shortcuts",
        "panel-shortcuts",
        lavapipe,
        |_| true,
        |_| {},
    );
    h.state_mut().opened_mut().shortcuts = Default::default();

    // The block: its releases, and its drawing with a finding shown.
    let ws = &mut h.state_mut().opened_mut().ws;
    ws.set_focus(Some("p".to_owned()));
    let released = |a: &App| !a.opened().ws.pdm.releases.records("p").is_empty();
    tile_looks_so(
        &mut h,
        "releases",
        "panel-releases",
        lavapipe,
        released,
        |a| {
            let t = &mut a.opened_mut().ws.pdm.releases;
            let list = t.list.as_mut().unwrap()["records"].as_array_mut();
            for r in list.unwrap().iter_mut().filter(|r| r["commit"].is_string()) {
                r["commit"] = json!("4b1de77a02c4d5");
            }
            t.rev += 1;
        },
    );
    h.set_size(egui::vec2(1600.0, 1200.0));
    h.state_mut().opened_mut().ws.open_drawing("p", "d");
    settled(&mut h, |a| a.opened().ws.drawings.sheet.is_some());
    tile_looks_so(
        &mut h,
        "drawings",
        "panel-drawings",
        lavapipe,
        |_| true,
        |a| {
            let t = &mut a.opened_mut().ws.drawings;
            let sheet = t.sheet.as_mut().unwrap();
            let said = |code: &str, about: &str, message: &str| {
                let mut f = ryucad_app::core::drawings::Finding {
                    code: code.into(),
                    severity: "warning".into(),
                    message: message.into(),
                    ..Default::default()
                };
                match about.starts_with('v') {
                    true => f.view = Some(about.into()),
                    false => f.annotation = Some(about.into()),
                }
                f
            };
            sheet.findings = vec![
                said("overlap", "d1", "dimension d1 crosses the view's own edge"),
                said("undimensioned", "v1", "the block's height has no dimension"),
            ];
            t.finding = Some(sheet.findings[1].clone());
            let shown = t.finding.as_ref().and_then(|f| f.pick());
            t.choose(shown);
        },
    );

    h.set_size(egui::vec2(1600.0, 2200.0));
    // The assembly's BOM against the last commit: one line new, one
    // changed and one gone.
    p.ok(&["part", "create", "nut"]);
    p.ok(&[
        "feature", "add", "frame", "instance", "--id", "n1", "--of", "nut",
    ]);
    p.ok(&["feature", "delete", "frame", "w1"]);
    p.ok(&["feature", "delete", "frame", "s2"]);
    let ws = &mut h.state_mut().opened_mut().ws;
    ws.set_focus(Some("frame".to_owned()));
    ws.set_compare(Some("HEAD".to_owned()));
    let marked =
        |a: &App| a.opened().ws.pdm.bom.summary().as_deref() == Some("1 new, 1 changed, 1 removed");
    tile_looks_so(&mut h, "bom", "panel-bom-compare", lavapipe, marked, |_| {});
}

/// Every piece a panel is made of (`ryu_app::panel`, ryucad 59.C) in each
/// of its states, in a column as wide as the window's right one.
fn pieces(ui: &mut egui::Ui) {
    use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
    use ryu_app::panel::{self, Badge, Ends, Item, Mark, Pairs};
    use ryucad_app::ui::icon::Icon;
    panel::strip(ui, Some(Icon::EXPLODE), "Exploded views", "rig");
    panel::section(ui, |ui| {
        let item = |name, on, refused| Item { name, on, refused };
        panel::choice(
            ui,
            [
                item("bottom_off", true, None),
                item("front_off", false, None),
                item("broken", false, Some("step 1 names nothing")),
            ],
        );
    });
    panel::strip(ui, None, "Position", "frame 61 of 120");
    panel::section(ui, |ui| {
        let bad = ui.visuals().error_fg_color;
        let marks = [0.78, 0.84, 0.9].map(|at| Mark {
            at,
            colour: bad,
            width: 1.5,
        });
        let ends = Ends {
            from: "Start",
            to: "End",
            value: "50%",
            spoken: "how far",
            marks: &marks,
        };
        panel::slider(ui, &mut 0.5, ends);
        ui.add(ryu_app::buttons::main(true, "Play"));
    });
    panel::strip(ui, None, "Plane 1", "XY");
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        pairs.text(ui, "Status", "read only");
        for (label, new) in [("Offset (mm)", false), ("Azimuth (°)", true)] {
            pairs.field(ui, label, new, |ui| {
                let mut text = "12".to_owned();
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(80.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
                r
            });
        }
        panel::chip(ui, "rig/lid#e1");
    });
    panel::strip(ui, None, "Steps", "5");
    let columns = [
        Column::new("#", Kind::Number),
        Column::new("Moves", Kind::Name),
        Column::new("Range", Kind::Text),
        Column::new("By (mm)", Kind::Number),
    ];
    let mut kept = Kept::default();
    kept.keep(0, || {
        let row = |k: &str, moves: &str, range: Cell, by: &str| {
            Line::new([Cell::from(k), Cell::from(moves), range, Cell::from(by)])
        };
        let good = Cell::from("✓ 1 to 2").tone(Tone::Good);
        let bad = Cell::from("× over 3").tone(Tone::Bad);
        let old = Cell::from("outdated").tone(Tone::Warning);
        let weak = Cell::from("none").tone(Tone::Weak);
        let long = "a name far too long for its column";
        let mut out = vec![
            row("1", "br1–br4", good, "Z −45"),
            row("2", long, bad, "Y −120"),
            row("3", "top, gone", old, "90° about Z"),
            row("4", "base", weak.clone(), "X +12.5"),
            row("5", "was", weak, "0"),
        ];
        out[2].mark = Some((Tone::Warning, "names gone".into()));
        out[4].greyed = true;
        out
    });
    let actions = [Action {
        icon: Icon::X,
        name: &|k| format!("Remove step {}", k + 1),
        note: "",
    }];
    Table::new("steps", &columns)
        .actions(&actions)
        .pick(Some(3))
        .show(ui, &mut kept);
    panel::buttons(ui, |ui| {
        let _ = ui.button("Collapse");
        ui.add_enabled(false, egui::Button::new("Add step"));
    });
    for (title, open) in [("Placement", false), ("Stable names", true)] {
        panel::fold(ui, title, None, (title, "2"), open, |ui| {
            let columns = [Column::new("Edge", Kind::Name)];
            let mut kept = Kept::default();
            kept.keep(0, || {
                let mut out = vec![Line::new(["edge 3f2a91bc"]), Line::new(["edge 90ab17e4"])];
                out[0].struck = true;
                out[1].mark = Some((Tone::Bad, "it is gone".into()));
                out
            });
            Table::new("edges", &columns).show(ui, &mut kept);
        });
    }
    let badge = |text, fill, ink| Badge { text, fill, ink };
    let teal = egui::Color32::from_rgb(0, 120, 120);
    panel::badged(ui, badge("#3", teal, egui::Color32::WHITE), "dana", "open");
    let amber = egui::Color32::from_rgb(230, 158, 0);
    panel::badged(ui, badge("?", amber, egui::Color32::BLACK), "agent", "open");
    // An icon that is on, one greyed, and one row without; and what a
    // compare says of a line. Wider than the panel, it scrolls sideways.
    panel::person(ui, teal, Icon::USER, "dana", "2 changes");
    let columns = [
        Column::new("Part", Kind::Name),
        Column::new("Quantity", Kind::Number),
        Column::new("Material", Kind::Text),
        Column::new("Description", Kind::Text),
    ];
    let mut kept = Kept::default();
    kept.keep(0, || {
        let row = |name: &str, n: &str, tone: Option<Tone>| {
            let last = Cell::from("Hexagon head, plated");
            let mut l = Line::new([name.into(), n.into(), "Steel 8.8".into(), last]);
            match tone {
                Some(Tone::Changed) => l.cells[1].tone = Tone::Changed,
                Some(t) => l.cells.iter_mut().for_each(|c| c.tone = t),
                None => {}
            }
            l.mark = tone.map(|t| (t, String::new()));
            l
        };
        let mut out = vec![
            row("frame", "1", None),
            row("bracket", "2 (was 1)", Some(Tone::Changed)),
            row("washer", "16", Some(Tone::New)),
            row("spacer", "4", Some(Tone::Removed)),
        ];
        out[0].strong = true;
        out[1].level = 1;
        out[2].level = 1;
        out
    });
    let acts = |k: usize, _: usize| match k {
        0 => Act::On(Icon::GIT_DIFF),
        1 => Act::Do(Icon::GIT_DIFF),
        2 => Act::Not(Icon::GIT_DIFF, "it is new".into()),
        _ => Act::No,
    };
    let actions = [Action {
        icon: Icon::GIT_DIFF,
        name: &|k| format!("Compare line {}", k + 1),
        note: "",
    }];
    Table::new("lines", &columns)
        .signs()
        .readable()
        .show(ui, &mut kept);
    Table::new("compared", &columns[..2])
        .chosen(Some(0))
        .actions(&actions)
        .acts(&acts)
        .show(ui, &mut Kept::clone(&kept));
    panel::strip(ui, None, "Nothing yet", "");
    let how = "Show an assembly to explode it.";
    let cli = Some("ryucad explode save");
    panel::empty(ui, Icon::EXPLODE, "No assembly shown", how, cli, |_| {});
}

#[test]
fn the_panel_pieces_look_as_they_did() {
    use ryucad_app::ui::style::{self, Contrast, Look};
    let _alone = ALONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some((adapter, _, _)) = gpu() else {
        return;
    };
    let info = adapter.get_info();
    let lavapipe = format!("{} {}", info.name, info.driver).contains("llvmpipe");
    for (dark, contrast, name) in [
        (false, "normal", "light"),
        (true, "normal", "dark"),
        (false, "high", "high-light"),
        (true, "high", "high-dark"),
    ] {
        let (look, contrast) = (Look::parse("drafting"), Contrast::parse(contrast));
        let mut h = Harness::builder()
            .with_size(egui::vec2(300.0, 1160.0))
            .wgpu()
            .build_ui(move |ui| {
                ryucad_app::ui::fonts::install(ui.ctx());
                style::apply(ui.ctx(), look, contrast);
                ui.ctx().set_theme(match dark {
                    true => egui::Theme::Dark,
                    false => egui::Theme::Light,
                });
                egui::Frame::new()
                    .fill(style::rgb(look.colours(dark, contrast).app))
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());
                        ryu_app::panel::stack(ui, pieces);
                    });
            });
        h.run_steps(3);
        looks_as_it_did(lavapipe, &drawn_afresh(&mut h), &format!("panels-{name}"));
    }
}
