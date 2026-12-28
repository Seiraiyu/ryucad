//! The Board tile's layers against real daemons (ryueda 19.B, #1582):
//! the layer bar makes a layer current, Shift+S cycles single-layer
//! mode, `+` and `-` step through the buck's four copper layers without
//! asking the daemon for a scene, and a swatch's look is kept in the
//! person's preferences.

mod common;

use common::{buck_board, daemon, gpu, one_at_a_time};
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use ryueda_app::core::board::Single;
use ryueda_app::ui::app::App;
use std::path::Path;
use std::time::{Duration, Instant};

fn window(root: &Path) -> Harness<'static, App> {
    let root = root.to_owned();
    Harness::builder()
        .with_size(egui::vec2(1400.0, 900.0))
        .wgpu()
        .build_eframe(move |cc| App::open(&cc.egui_ctx, &root, daemon()))
}

/// Steps frames until `done` holds, a minute at most.
fn frames(h: &mut Harness<'static, App>, done: impl Fn(&App) -> bool) {
    let end = Instant::now() + Duration::from_secs(60);
    while !done(h.state()) {
        assert!(Instant::now() < end, "the window never got there");
        h.step();
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The buck's board opened through the navigator and drawn.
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
    h.run_steps(4);
    h
}

/// The board's current layer and single-layer mode.
fn layers(a: &App) -> (String, Single) {
    let b = a.opened().unwrap().board.as_ref().unwrap();
    let current = b.layers.current(b.scene.as_ref().unwrap(), b.side);
    (current.unwrap().to_owned(), b.layers.single)
}

#[test]
fn the_layer_bar_and_its_keys_step_through_the_copper_layers() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("layers-bar");
    let mut h = opened(&root);
    assert_eq!(layers(h.state()), ("copper.top".into(), Single::Off));
    // The bar names the four layers in stack order.
    for word in ["top", "in1", "in2", "bottom"] {
        h.get_by_label(word);
    }
    h.get_by_label("in1").click();
    h.run_steps(2);
    assert_eq!(layers(h.state()).0, "copper.in1");
    // The current layer is in the person's view, for agents and Follow.
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        h.step();
        let v = common::agent(&root, "view.get", serde_json::json!({}));
        if v["view"]["board"]["layer"] == "copper.in1" {
            break;
        }
        assert!(Instant::now() < end, "the agent never saw in1: {v}");
        std::thread::sleep(Duration::from_millis(50));
    }
    let asked = |a: &App| a.opened().unwrap().board.as_ref().unwrap().asked.clone();
    let before = asked(h.state());
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::S);
    h.run_steps(2);
    assert_eq!(layers(h.state()).1, Single::Dim);
    h.get_by_label("Others dimmed");
    h.key_press(egui::Key::Plus);
    h.run_steps(2);
    assert_eq!(layers(h.state()).0, "copper.in2");
    h.key_press(egui::Key::Minus);
    h.key_press(egui::Key::Minus);
    h.run_steps(2);
    assert_eq!(layers(h.state()).0, "copper.top");
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::S);
    h.run_steps(2);
    assert_eq!(layers(h.state()).1, Single::Hide);
    assert_eq!(asked(h.state()), before, "no scene was asked");
    // A swatch's menu: in1's pours as outlines, kept for the person.
    h.get_by_label("copper.in1 colour").click();
    h.run_steps(2);
    h.get_by_label("Pours as outlines").click();
    h.run_steps(2);
    let w = h.state().opened().unwrap();
    assert!(w.board_looks.of("copper.in1").outlined);
    assert_eq!(
        ryueda_app::core::prefs::get("ui.board_layers")["copper.in1"]["outlined"],
        true
    );
}

/// #2155: a layer's colour is picked in its swatch's menu, which stays
/// open meanwhile; a swatch under More the same.
#[test]
fn a_layers_colour_is_picked_in_its_swatchs_menu() {
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("layers-colour");
    let mut h = opened(&root);
    let colour =
        |h: &Harness<'static, App>, l: &str| h.state().opened().unwrap().board_looks.of(l).colour;
    for layer in ["copper.in1", "silk.top"] {
        if layer == "silk.top" {
            h.get_by_label("More").click();
            h.run_steps(3);
        }
        assert_eq!(colour(&h, layer), None);
        h.get_by_label(&format!("{layer} colour")).click();
        h.run_steps(3);
        // Red's slider and then Blue's, the menu still open.
        let mut was = None;
        for channel in ["Red", "Blue"] {
            let label = h.query_all_by_label(channel).next().unwrap().rect();
            let row = h
                .query_all_by_role(egui::accesskit::Role::Slider)
                .map(|n| n.rect())
                .find(|r| (r.center().y - label.center().y).abs() < 4.0)
                .unwrap();
            let at = egui::pos2(row.left() + row.width() * 0.4, row.center().y);
            h.event(egui::Event::PointerMoved(at));
            for pressed in [true, false] {
                h.event(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                });
                h.step();
            }
            h.run_steps(2);
            let now = colour(&h, layer);
            assert!(now.is_some() && now != was, "{layer}: {was:?} to {now:?}");
            was = now;
        }
        assert!(
            h.query_all_by_label("Opacity").next().is_some(),
            "the menu closed"
        );
        h.get_by_label("Board render's colour").click();
        h.run_steps(3);
        assert_eq!(colour(&h, layer), None);
        assert!(
            h.query_all_by_label("Opacity").next().is_none(),
            "the menu stayed"
        );
    }
}

/// #2156: a pour's outline is its copper's edge alone: each stretch of it
/// has copper on one side and none on the other, over the buck's own
/// pours, whose pieces meet every 8 mm.
#[test]
fn a_pours_outline_has_no_seams() {
    use ryueda_app::core::board::boundary;
    let _one = one_at_a_time();
    if !gpu() {
        return;
    }
    let root = buck_board("layers-outline");
    let h = opened(&root);
    let w = h.state().opened().unwrap();
    let scene = w.board.as_ref().unwrap().scene.as_ref().unwrap();
    // Whether `p` is on the copper of `rings` (even and odd crossings).
    let inside = |rings: &[Vec<[i64; 2]>], p: [f64; 2]| {
        let mut odd = false;
        for r in rings {
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                let [ax, ay, bx, by] = [a[0], a[1], b[0], b[1]].map(|v| v as f64);
                if (ay > p[1]) != (by > p[1]) && p[0] < (bx - ax) * (p[1] - ay) / (by - ay) + ax {
                    odd = !odd;
                }
            }
        }
        odd
    };
    let (mut pieces, mut looked) = (0, 0);
    for o in scene.owners.values().filter(|o| o.kind == "pour") {
        for polys in o.layers.values() {
            pieces = pieces.max(polys.len());
            for [a, b] in boundary(polys) {
                let d = [(b[0] - a[0]) as f64, (b[1] - a[1]) as f64];
                let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                // Short chords of an arc prove nothing at this offset.
                if len < 100_000.0 {
                    continue;
                }
                let m = [
                    (a[0] + b[0]) as f64 / 2.0 + 0.25,
                    (a[1] + b[1]) as f64 / 2.0 + 0.25,
                ];
                let n = [-d[1] / len * 50.0, d[0] / len * 50.0];
                let on = |s: f64| {
                    let p = [m[0] + s * n[0], m[1] + s * n[1]];
                    polys.iter().any(|poly| inside(poly, p))
                };
                assert!(
                    on(1.0) != on(-1.0),
                    "{}: a seam {a:?} to {b:?}",
                    o.reference
                );
                looked += 1;
            }
        }
    }
    assert!(pieces > 1 && looked > 20, "{pieces} pieces, {looked} edges");
}
