//! The Find box over the canvas (ryueda 19.C): the query, its parsed
//! text and count as it is typed, Enter selecting every match, Escape
//! closing (the app's keys take it), the recent queries a click away.

use crate::core::window::Window;
use eframe::egui;

pub fn show(ctx: &egui::Context, w: &mut Window, over: egui::Rect) {
    if !w.find.is_open() {
        return;
    }
    let mut text = w.find.text.clone();
    let mut enter = false;
    let mut close = false;
    egui::Area::new(egui::Id::unique("find"))
        .fixed_pos(over.center_top() + egui::vec2(-220.0, 8.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .hint_text("kind=via net=rail:gnd layer=in1")
                            .desired_width(330.0),
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Find")
                    });
                    // Enter surrenders a single line's focus: read it before
                    // any focus is asked for again.
                    if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        enter = true;
                    } else if w.find.take_focus() {
                        r.request_focus();
                    }
                    ui.menu_button("Recent", |ui| {
                        for q in w.recent_queries.clone() {
                            if ui.button(&q).clicked() {
                                text = q;
                                ui.close();
                            }
                        }
                    });
                });
                if let Some(a) = w.find.shown() {
                    ui.label(egui::RichText::new(&a.text).monospace());
                }
                let colour = if w.find.shown().is_none() && !w.find.text.trim().is_empty() {
                    ui.visuals().warn_fg_color
                } else {
                    ui.visuals().text_color()
                };
                ui.colored_label(colour, w.find.summary());
                for x in w.find.shown().iter().flat_map(|a| &a.warnings) {
                    ui.colored_label(ui.visuals().warn_fg_color, x);
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(w.find.shown().is_some(), egui::Button::new("Select"))
                        .clicked()
                    {
                        enter = true;
                    }
                    if ui.button("Close").clicked() {
                        close = true;
                    }
                });
            });
        });
    w.find.typed(&text);
    if enter {
        w.find_select();
    } else if close {
        w.find.close();
    }
}
