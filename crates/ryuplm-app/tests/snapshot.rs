//! The window as lavapipe draws it, in both themes, within a tolerance
//! (design 938, Testing), and every control named for accesskit.

mod common;

use common::{catalogue, daemon, ecos, gpu, one_at_a_time, priced};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryu_app::testing::drawn_afresh;
use ryuplm_app::ui::app::App;
use std::path::Path;
use std::time::{Duration, Instant};

const W: f32 = 1200.0;
const H: f32 = 800.0;
const CHANNEL: u8 = 24;
const SHARE: f64 = 0.01;

/// The seeded catalogue drawn with its first item open, idle, flashes off;
/// evidence judged at `day` when given.
fn loaded(root: &Path, dark: bool, day: Option<&str>) -> Harness<'static, App> {
    let root = root.to_owned();
    let mut h = Harness::builder()
        .with_size(egui::vec2(W, H))
        .wgpu()
        // Pinned: never the login name of whoever wrote the PNGs.
        .build_eframe(move |cc| App::open_as(&cc.egui_ctx, &root, daemon(), "person"));
    h.ctx.set_theme(if dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    let end = Instant::now() + Duration::from_secs(30);
    let mut opened = false;
    h.step();
    if let Some(d) = day {
        h.state_mut().opened_mut().unwrap().set_today(d);
    }
    loop {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
        let w = h.state_mut().opened_mut().unwrap();
        if !opened && let Some(r) = w.rows.get(0).cloned() {
            w.open_item(Some(r.id));
            opened = true;
        }
        let w = h.state().opened().unwrap();
        let regs = !ryuplm_app::core::window::regulations(&w.counts).is_empty();
        if opened
            && w.card.value.is_some()
            && w.bom.value.is_some()
            && (!regs || w.compliance.value.is_some())
            && w.idle()
        {
            break;
        }
        assert!(Instant::now() < end, "the window never settled");
    }
    let w = h.state_mut().opened_mut().unwrap();
    w.flash_on = false;
    w.flash.clear();
    for _ in 0..4 {
        h.step();
    }
    h
}

fn looks_as_it_did(img: &image::RgbaImage, name: &str) {
    if let Some(why) = differs(img, name) {
        panic!("{why}");
    }
}

/// Why `img` doesn't look as snapshot `name` did (its `.new.png` written
/// beside it), or `None` when it does, isn't compared here, or was saved.
fn differs(img: &image::RgbaImage, name: &str) -> Option<String> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/snapshots/{name}-lavapipe.png"));
    if std::env::var_os("UPDATE_SNAPSHOTS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        img.save(&path).unwrap();
        return None;
    }
    let (adapter, _, _) = ryuplm_app::ui::smoke::headless().unwrap();
    let info = adapter.get_info();
    if !format!("{} {}", info.name, info.driver).contains("llvmpipe") {
        let drawn = img
            .pixels()
            .filter(|p| p.0[..3] != img.get_pixel(0, 0).0[..3])
            .count();
        assert!(drawn > 20_000, "{} drew {drawn} pixels", info.name);
        eprintln!(
            "{}: drawn, not compared (the picture is lavapipe's)",
            info.name
        );
        return None;
    }
    let want = image::open(&path)
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        .to_rgba8();
    assert_eq!(want.dimensions(), img.dimensions(), "{name}");
    let differ = img
        .pixels()
        .zip(want.pixels())
        .filter(|(a, b)| a.0.iter().zip(b.0).any(|(x, y)| x.abs_diff(y) > CHANNEL))
        .count();
    let limit = (f64::from(img.width() * img.height()) * SHARE) as usize;
    if differ <= limit {
        return None;
    }
    img.save(path.with_extension("new.png")).unwrap();
    Some(format!(
        "{differ} pixels differ (at most {limit}); see {name}-lavapipe.new.png"
    ))
}

#[test]
fn the_window_looks_as_it_did_in_both_themes() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("snapshot", 300);
    for (dark, name) in [(false, "window-light"), (true, "window-dark")] {
        let mut h = loaded(&root, dark, None);
        let img = drawn_afresh(&mut h);
        looks_as_it_did(&img, name);
    }
}

#[test]
fn the_window_with_compliance_and_costs_looks_as_it_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = priced("snapshot-compliance", 60);
    for (dark, name) in [(false, "compliance-light"), (true, "compliance-dark")] {
        let mut h = loaded(&root, dark, Some("2026-06-15"));
        let img = drawn_afresh(&mut h);
        looks_as_it_did(&img, name);
    }
}

/// [`loaded`] with the ECOs tab in front and the first ECO open, settled.
fn with_an_eco(root: &Path, dark: bool) -> Harness<'static, App> {
    let mut h = loaded(root, dark, None);
    let a = h.state_mut();
    ryu_app::shell::open(&ryuplm_app::ui::tiles::SPEC, &mut a.tree, "ecos");
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        h.step();
        std::thread::sleep(Duration::from_millis(20));
        let w = h.state_mut().opened_mut().unwrap();
        if w.eco.is_none()
            && let Some(first) = w.ecos.value.as_ref().and_then(|e| e.first()).cloned()
        {
            w.open_eco(Some(first.id));
        }
        let w = h.state().opened().unwrap();
        if w.eco_card.value.is_some()
            && w.impact.value.is_some()
            && w.coverage.value.is_some()
            && w.idle()
        {
            break;
        }
        assert!(Instant::now() < end, "the ECO never settled");
    }
    for _ in 0..4 {
        h.step();
    }
    h
}

#[test]
fn the_window_with_ecos_looks_as_it_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = ecos("snapshot-ecos", 60, 12);
    for (dark, name) in [(false, "ecos-light"), (true, "ecos-dark")] {
        let mut h = with_an_eco(&root, dark);
        let img = drawn_afresh(&mut h);
        looks_as_it_did(&img, name);
    }
}

/// The message of a window closed with a write unanswered (#2628), over the
/// window it holds: `ryu_app::closing`'s, the same in every product's.
#[test]
fn a_window_that_is_not_saved_yet_looks_as_it_did() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = ryuplm_app::core::link::find_root(&catalogue("snapshot-closing", 300)).unwrap();
    for (dark, name) in [(false, "closing-light"), (true, "closing-dark")] {
        let mut h = loaded(&root, dark, None);
        let held = ryu_session::lock::try_take::<ryuplm::Plm>(&root, "import.run").unwrap();
        assert!(held.is_some());
        h.state_mut().opened_mut().unwrap().undo();
        let window = h.input_mut().viewports.entry(egui::ViewportId::ROOT);
        window.or_default().events.push(egui::ViewportEvent::Close);
        h.step();
        std::thread::sleep(ryu_app::closing::BRIEFLY);
        // Past its fading in.
        for _ in 0..20 {
            h.step();
        }
        h.get_by_label(ryu_app::closing::TITLE);
        let img = h.render().unwrap();
        looks_as_it_did(&img, name);
    }
}

#[test]
fn every_control_is_named() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = catalogue("names", 300);
    let h = loaded(&root, false, None);
    for label in [
        "Navigator",
        "Items",
        "Item",
        "BOM",
        "Where used",
        "Findings",
        "Changes",
        "Releases",
        "Imports",
        "Documents",
        "Activity",
        "ECOs",
        "ECO",
        "Edit",
        "View",
        "Tools",
        "Copy reference",
        "Copy number",
    ] {
        assert!(
            h.query_all_by_label(label).next().is_some(),
            "nothing named {label}"
        );
    }
    assert_eq!(unnamed(&h), 0, "unnamed buttons");
    // And with compliance and costs: the Navigator's statuses, Show and
    // Open in the Item tile.
    let root = priced("names-compliance", 60);
    let h = loaded(&root, false, Some("2026-06-15"));
    assert_eq!(unnamed(&h), 0, "unnamed buttons with compliance");
    // And with ECOs: the tab, the Navigator's groups, the ECO tile's
    // Shows, Opens and Copies.
    let root = ecos("names-ecos", 60, 12);
    let h = with_an_eco(&root, false);
    assert_eq!(unnamed(&h), 0, "unnamed buttons with ECOs");
}

fn unnamed(h: &Harness<'static, App>) -> usize {
    h.query_all_by(|n| {
        n.role() == egui::accesskit::Role::Button && n.label().is_none_or(|l| l.trim().is_empty())
    })
    .count()
}

/// ryucad 59.A's visual review: the seeded catalogue in every look, light
/// and dark, and in high contrast, each as `look-<look>-<theme>.png` in
/// `RYUPLM_REVIEW_DIR`.
#[test]
#[ignore = "review pictures: RYUPLM_REVIEW_DIR=<dir>"]
fn looks_review_pictures() {
    let _one = one_at_a_time();
    assert!(gpu(), "the review needs an adapter");
    let dir =
        std::path::PathBuf::from(std::env::var("RYUPLM_REVIEW_DIR").expect("RYUPLM_REVIEW_DIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let root = catalogue("review-looks", 300);
    let set = |key: &str, value: &str| ryuplm_app::core::prefs::set(key, value.into()).unwrap();
    for (look, contrast, name) in [
        ("drafting", "normal", "drafting"),
        ("graphite", "normal", "graphite"),
        ("studio", "normal", "studio"),
        ("drafting", "high", "high"),
    ] {
        set("ui.style", look);
        set("ui.contrast", contrast);
        for (dark, theme) in [(false, "light"), (true, "dark")] {
            let mut h = loaded(&root, dark, None);
            let img = drawn_afresh(&mut h);
            img.save(dir.join(format!("look-{name}-{theme}.png")))
                .unwrap();
        }
    }
    set("ui.style", "drafting");
    set("ui.contrast", "normal");
}
