//! Pictures compared to the pixel depend only on what they show (#1878).

mod common;

use common::gpu;
use eframe::egui;
use egui_kittest::Harness;
use ryu_app::testing::drawn_afresh;
use std::{cell::Cell, rc::Rc};

/// #1878: the same page, after other letters were laid out first, is the
/// same picture to the pixel.
#[test]
fn a_picture_does_not_depend_on_what_was_drawn_before() {
    if gpu().is_none() {
        return;
    }
    let sizes = [10.0, 11.0, 12.0, 13.0, 14.0];
    let page = |before: &'static str| {
        let loading = Rc::new(Cell::new(true));
        let still = loading.clone();
        let mut installed = false;
        let mut h = Harness::builder()
            .with_size(egui::vec2(900.0, 700.0))
            .wgpu()
            .build_ui(move |ui| {
                if !installed {
                    ryu_app::fonts::install(ui.ctx());
                    installed = true;
                }
                // Laid out, which packs its letters, and never drawn.
                for s in sizes.into_iter().filter(|_| still.get()) {
                    let font = egui::FontId::proportional(s);
                    let _ = ui
                        .painter()
                        .layout_no_wrap(before.into(), font, egui::Color32::BLACK);
                }
                for s in sizes.into_iter().cycle().take(30) {
                    let text = "bracket (rebuilding, working, fixed) The quick brown fox \
                                jumps over 0123456789 [lazy] dogs";
                    let colour = egui::Color32::from_rgb(90, 87, 80);
                    ui.label(egui::RichText::new(text).size(s).color(colour));
                }
            });
        for _ in 0..4 {
            h.step();
        }
        loading.set(false);
        drawn_afresh(&mut h)
    };
    let plain = page("");
    for before in ["zyxwvutsrqponmlkjihgfedcba)(9876543210", "@#$%&WMQ"] {
        let other = page(before);
        let moved = plain
            .pixels()
            .zip(other.pixels())
            .filter(|(x, y)| x != y)
            .count();
        assert_eq!(moved, 0, "pixels moved after {before}");
    }
}
