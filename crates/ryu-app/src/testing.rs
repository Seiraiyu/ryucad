//! What the windows' tests share, behind the `testing` feature, which only
//! tests turn on: it brings `egui_kittest`.

use std::sync::atomic::{AtomicU32, Ordering};

/// The window's picture with its letters packed afresh (#1878). egui packs
/// each letter into one shared image as it is first drawn, so where one
/// lands depends on what the window showed while it loaded, and its place
/// moves an edge pixel by one step. egui ignores the fonts it has, so each
/// call gives it one more, unused, family by another name.
pub fn drawn_afresh<T>(h: &mut egui_kittest::Harness<'_, T>) -> image::RgbaImage {
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let n = CALLS.fetch_add(1, Ordering::Relaxed);
    let mut fonts = crate::fonts::definitions();
    let family = egui::FontFamily::Name(format!("afresh-{n}").into());
    fonts.families.insert(family, vec!["inter".to_owned()]);
    h.ctx.set_fonts(fonts);
    h.step();
    h.step();
    h.render().unwrap()
}
