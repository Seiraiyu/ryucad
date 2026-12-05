//! The Measures tile (design 1087, ryucad 35.E): each saved measurement
//! with its value and pass/fail badge, Show, its range, Add to drawing…
//! and Delete, each write gated by the window's mode (#1366).

use crate::core::workspace::Workspace;
use crate::ui::modes::{gated, gated_if};
use eframe::egui;

pub fn measures(ui: &mut egui::Ui, ws: &mut Workspace) {
    if !ws.view.measures.loaded {
        ws.list_measures();
        ws.view.measures.loaded = true;
        ui.spinner();
        return;
    }
    if let Some(e) = &ws.view.measures.error {
        ui.colored_label(ui.visuals().error_fg_color, &e.message);
    }
    if ws.view.measures.rows.is_empty() {
        ui.weak("No saved measurements. Measure something, then Save in the Measure window (or ryucad measures save).");
        return;
    }
    enum Do {
        Show(serde_json::Value),
        Range(String, String, String),
        ToDrawing(String, String, String, String),
        Delete(String),
    }
    let mut todo = Vec::new();
    for row in ws.view.measures.rows.clone() {
        ui.horizontal(|ui| {
            let (word, warn) = row.badge();
            let colour = if warn {
                ui.visuals().warn_fg_color
            } else {
                ui.visuals().weak_text_color()
            };
            ui.colored_label(colour, word);
            ui.strong(&row.name);
            ui.label(row.value.clone().unwrap_or_default());
            if ui.small_button("Show").clicked() {
                todo.push(Do::Show(row.spec.clone()));
            }
            if gated(
                ui,
                &ws.control("measure.delete"),
                egui::Button::new("Delete").small(),
            )
            .clicked()
            {
                todo.push(Do::Delete(row.id.clone()));
            }
        });
        egui::CollapsingHeader::new("Range and drawing")
            .id_salt(("measure row", &row.id))
            .show(ui, |ui| {
                let key = ui.scope_id().with(("range", &row.id));
                let (mut lo, mut hi) = ui
                    .data_mut(|d| d.get_temp::<(String, String)>(key))
                    .unwrap_or(row.range.clone());
                ui.horizontal(|ui| {
                    ui.label("Min");
                    ui.add(egui::TextEdit::singleline(&mut lo).desired_width(70.0));
                    ui.label("Max");
                    ui.add(egui::TextEdit::singleline(&mut hi).desired_width(70.0));
                    if crate::ui::modes::button(ui, ws, "measure.edit", "Set range").clicked() {
                        todo.push(Do::Range(row.id.clone(), lo.clone(), hi.clone()));
                    }
                });
                ui.data_mut(|d| d.insert_temp(key, (lo, hi)));
                let dkey = ui.scope_id().with(("drawing", &row.id));
                let (mut drawing, mut view) = ui
                    .data_mut(|d| d.get_temp::<(String, String)>(dkey))
                    .unwrap_or_default();
                ui.horizontal(|ui| {
                    ui.label("Drawing");
                    ui.add(egui::TextEdit::singleline(&mut drawing).desired_width(70.0));
                    ui.label("View");
                    ui.add(
                        egui::TextEdit::singleline(&mut view)
                            .desired_width(40.0)
                            .hint_text("v1"),
                    );
                    if gated_if(
                        ui,
                        &ws.control("drawing.edit"),
                        !drawing.is_empty() && !view.is_empty(),
                        egui::Button::new("Add to drawing"),
                    )
                    .clicked()
                    {
                        todo.push(Do::ToDrawing(
                            row.part.clone(),
                            drawing.clone(),
                            view.clone(),
                            row.id.clone(),
                        ));
                    }
                });
                ui.data_mut(|d| d.insert_temp(dkey, (drawing, view)));
            });
    }
    for d in todo {
        match d {
            Do::Show(spec) => ws.show_measure(&spec),
            Do::Range(id, lo, hi) => ws.edit_measure(
                id,
                None,
                Some(Some(crate::core::measures::range_patch(&lo, &hi))),
            ),
            Do::ToDrawing(part, drawing, view, id) => {
                ws.measure_to_drawing(part, drawing, view, id)
            }
            Do::Delete(id) => ws.delete_measure(id),
        }
    }
}
