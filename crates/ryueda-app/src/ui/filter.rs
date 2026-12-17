//! The selection filter's strip over the Board and Sheet tiles (ryueda
//! 19.C): a "Select" menu of the canvas's kinds with All on and All off,
//! saying in its title when some are off.

use crate::core::filter::{Canvas, Filter, title};
use crate::core::window::Window;
use eframe::egui;

pub fn strip(ui: &mut egui::Ui, w: &mut Window, c: Canvas) {
    let mut f: Filter = w.filter.clone();
    let off = c.words().iter().filter(|x| !f.on(c, x)).count();
    let label = if off == 0 {
        "Select: all".to_owned()
    } else {
        format!("Select: {} of {}", c.words().len() - off, c.words().len())
    };
    let r = ui.menu_button(label, |ui| {
        ui.horizontal(|ui| {
            if ui.button("All on").clicked() {
                f.all(c, true);
            }
            if ui.button("All off").clicked() {
                f.all(c, false);
            }
        });
        ui.separator();
        for word in c.words() {
            let mut on = f.on(c, word);
            if ui.checkbox(&mut on, title(word)).changed() {
                f.set(c, word, on);
            }
        }
    });
    r.response
        .on_hover_text("Selection filter: what a click, hover or box picks");
    if f != w.filter {
        w.set_filter(f);
    }
}
