//! The values Set width and Set net class ask for before they write
//! (ryueda 19.C): a small window each, Apply sending the writes.

use crate::core::act::Asking;
use crate::core::window::Window;
use eframe::egui;

pub fn show(ctx: &egui::Context, w: &mut Window) {
    let Some(asking) = w.asking.clone() else {
        return;
    };
    let (title, label, mut text) = match &asking {
        Asking::Width(t) => ("Set width", "Width", t.clone()),
        Asking::Class(t) => ("Set net class", "Net class", t.clone()),
    };
    let mut apply = false;
    let mut cancel = false;
    egui::Window::new(title)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(label);
                let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(160.0));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    apply = true;
                }
            });
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !text.trim().is_empty(),
                        ryu_app::buttons::main(!text.trim().is_empty(), "Apply"),
                    )
                    .clicked()
                {
                    apply = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
            });
        });
    if cancel {
        w.asking = None;
        return;
    }
    if apply && !text.trim().is_empty() {
        w.asking = None;
        match asking {
            Asking::Width(_) => w.act_width(text.trim()),
            Asking::Class(_) => w.act_class(text.trim()),
        }
        return;
    }
    w.asking = Some(match asking {
        Asking::Width(_) => Asking::Width(text),
        Asking::Class(_) => Asking::Class(text),
    });
}
