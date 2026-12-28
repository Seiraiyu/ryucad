//! The Stackup tile (ryueda 19.D): a thin view over `core::stackup`. The
//! cross-section to scale on the left; on the right the table (one row a
//! layer), the build, spans, finish and colours, the impedance each
//! class solves to per signal layer, the warnings, Apply, and Change
//! preset.

use crate::core::stackup::Band;
use crate::core::window::Window;
use eframe::egui::{self, Color32, Stroke};
use std::time::Instant;

const FINISHES: [&str; 8] = [
    "hasl",
    "lf_hasl",
    "enig",
    "osp",
    "immersion_silver",
    "immersion_tin",
    "enepig",
    "hard_gold",
];
const COLOURS: [&str; 7] = ["green", "red", "yellow", "blue", "white", "black", "purple"];

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    if let Some(e) = &w.stackup.error {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("Stackup: {}", e.message),
        );
    }
    let greyed = w.stackup.error.is_some();
    ui.add_enabled_ui(!greyed, |ui| {
        // What is wrong as it's typed. Its one line is there with nothing
        // to say, so typing moves no row (as the Rules tile's, #2152).
        let fault = w.stackup.fault.as_deref().unwrap_or(" ");
        let colour = ui.visuals().error_fg_color;
        ui.add(egui::Label::new(egui::RichText::new(fault).color(colour)).truncate());
        // Narrower than the section and the table: a shorter section
        // above the page, so the page's fields stay inside the tile.
        if ui.available_width() < SECTION_WIDTH + TABLE_WIDTH {
            ui.allocate_ui(egui::vec2(ui.available_width(), 160.0), |ui| {
                section(ui, w);
            });
            ui.separator();
            egui::ScrollArea::both()
                .id_salt("stackup-page")
                .show(ui, |ui| page(ui, w));
            return;
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(SECTION_WIDTH);
                section(ui, w);
            });
            ui.separator();
            ui.vertical(|ui| {
                egui::ScrollArea::both()
                    .id_salt("stackup-page")
                    .show(ui, |ui| page(ui, w));
            });
        });
    });
}

/// The section's column, beside the page.
const SECTION_WIDTH: f32 = 160.0;

/// About what the table's eight columns take.
const TABLE_WIDTH: f32 = 560.0;

fn colour(kind: &str, dark: bool) -> Color32 {
    match (kind, dark) {
        ("copper", _) => Color32::from_rgb(0xc8, 0x7f, 0x3a),
        ("core", false) => Color32::from_rgb(0xb9, 0xc7, 0x8a),
        ("core", true) => Color32::from_rgb(0x5d, 0x6a, 0x3a),
        (_, false) => Color32::from_rgb(0xdf, 0xe6, 0xb8),
        (_, true) => Color32::from_rgb(0x46, 0x4f, 0x2c),
    }
}

/// The cross-section to scale: thin layers 4 points tall at least, each
/// labelled with its true thickness.
fn section(ui: &mut egui::Ui, w: &Window) {
    let height = ui.available_height().min(420.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(140.0, height), egui::Sense::hover());
    let dark = ui.visuals().dark_mode;
    let p = ui.painter_at(rect);
    for Band {
        top,
        height: h,
        kind,
        label,
    } in w.stackup.section(height, 4.0)
    {
        let r = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, top), egui::vec2(80.0, h));
        p.rect_filled(r, 0.0, colour(kind, dark));
        p.rect_stroke(
            r,
            0.0,
            Stroke::new(0.5, ui.visuals().weak_text_color()),
            egui::StrokeKind::Inside,
        );
        p.text(
            r.right_center() + egui::vec2(6.0, 0.0),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(10.0),
            ui.visuals().text_color(),
        );
    }
}

fn page(ui: &mut egui::Ui, w: &mut Window) {
    let Some(a) = w.stackup.answer.clone() else {
        ui.weak("No board shown");
        return;
    };
    let now = Instant::now();
    let mut edited = false;
    // The build: the template it matches, the others offered.
    ui.horizontal(|ui| {
        ui.label(format!("Preset {}", a["preset"].as_str().unwrap_or("?")));
        let matched = a["template"].as_str().unwrap_or("custom");
        egui::ComboBox::from_label("Build")
            .selected_text(w.stackup.template.as_deref().unwrap_or(matched))
            .show_ui(ui, |ui| {
                for t in a["offered"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|t| t.as_str())
                {
                    if ui.selectable_label(false, t).clicked() {
                        w.stackup.take_template(t);
                        edited = true;
                    }
                }
            });
        if ui.button("Change preset…").clicked() {
            w.stackup.preset_to = Some(a["preset"].as_str().unwrap_or_default().to_owned());
        }
    });
    // The table.
    let mut layers = w.stackup.layers();
    egui::Grid::new("stackup-table")
        .striped(true)
        .num_columns(8)
        .show(ui, |ui| {
            for h in [
                "Layer",
                "Thickness",
                "Weight",
                "Role / form",
                "Plane nets / material",
                "εr",
                "Loss",
                "",
            ] {
                ui.strong(h);
            }
            ui.end_row();
            // One grid row a layer: no `push_id` round a row (its child
            // ui would be one cell), so its combo boxes are salted by row.
            for (i, l) in layers.iter_mut().enumerate() {
                ui.label(l.name.clone().unwrap_or_else(|| {
                    if l.copper {
                        "copper".into()
                    } else {
                        "dielectric".into()
                    }
                }));
                edited |= named_field(ui, &mut l.thickness, "Thickness", i, 70.0);
                ui.weak(if l.copper {
                    weight(&l.thickness)
                } else {
                    String::new()
                });
                if l.copper {
                    let r = egui::ComboBox::from_id_salt(("role", i))
                        .selected_text(l.role.clone())
                        .show_ui(ui, |ui| {
                            for r in ["signal", "plane", "mixed"] {
                                edited |=
                                    ui.selectable_value(&mut l.role, r.to_owned(), r).changed();
                            }
                        });
                    named_combo(&r.response, "Role", &l.role);
                    // A hint, so the field shows while empty (#1752's e2e).
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut l.nets)
                            .id(egui::Id::unique(("stackup", "Plane nets", i)))
                            .hint_text("rail:gnd, …")
                            .desired_width(120.0),
                    );
                    r.widget_info(|| {
                        egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Plane nets")
                    });
                    edited |= r.changed();
                    ui.label("");
                    ui.label("");
                } else {
                    let r = egui::ComboBox::from_id_salt(("form", i))
                        .selected_text(if l.form.is_empty() { "—" } else { &l.form })
                        .show_ui(ui, |ui| {
                            for f in ["", "core", "prepreg"] {
                                edited |= ui
                                    .selectable_value(
                                        &mut l.form,
                                        f.to_owned(),
                                        if f.is_empty() { "—" } else { f },
                                    )
                                    .changed();
                            }
                        });
                    named_combo(&r.response, "Form", &l.form);
                    edited |= named_field(ui, &mut l.material, "Material", i, 120.0);
                    edited |= named_field(ui, &mut l.er, "εr", i, 50.0);
                    edited |= named_field(ui, &mut l.loss, "Loss tangent", i, 50.0);
                }
                ui.label("");
                ui.end_row();
            }
        });
    if edited && w.stackup.template.is_none() {
        *w.stackup.edit() = layers;
    }
    ui.horizontal(|ui| {
        if ui.button("Add a layer pair").clicked() {
            w.stackup.add_pair();
            edited = true;
        }
        if ui.button("Remove a layer pair").clicked() {
            w.stackup.remove_pair();
            edited = true;
        }
    });
    let total = a["thickness_nm"].as_i64().unwrap_or(0);
    let want = a["preset_thickness_nm"].as_i64().unwrap_or(0);
    ui.label(format!(
        "Total {:.3} mm (the preset's {:.3} mm{})",
        total as f64 / 1e6,
        want as f64 / 1e6,
        if w.stackup.tolerance.trim().is_empty() {
            ", no tolerance set".to_owned()
        } else {
            format!(", ±{}%", w.stackup.tolerance.trim())
        }
    ));
    ui.separator();
    // Finish, colours, tolerance.
    ui.horizontal(|ui| {
        edited |= choice(ui, "Finish", &mut w.stackup.finish, &FINISHES);
        edited |= choice(ui, "Mask", &mut w.stackup.mask_colour, &COLOURS);
        edited |= choice(ui, "Silk", &mut w.stackup.silk_colour, &COLOURS);
        ui.label("Tolerance %");
        edited |= named_field(ui, &mut w.stackup.tolerance, "Thickness tolerance", 0, 40.0);
    });
    spans(ui, w, &mut edited);
    impedance(ui, &a);
    for x in a["warnings"].as_array().into_iter().flatten() {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            x["message"].as_str().unwrap_or_default(),
        );
    }
    if edited {
        w.stackup_edited(now);
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                w.stackup.dirty() && w.stackup.fault.is_none(),
                egui::Button::new("Apply"),
            )
            .clicked()
        {
            w.apply_stackup();
        }
        if ui
            .add_enabled(w.stackup.dirty(), egui::Button::new("Revert"))
            .clicked()
        {
            w.stackup.revert();
            w.stackup_edited(now);
        }
    });
    change_preset(ui, w);
}

/// A solved length as `board stackup` answers it: `{value, source}`
/// (the CLI's 300 µm the window once showed as "—", #1752's e2e), or a
/// bare number.
fn length(v: &serde_json::Value) -> Option<i64> {
    v.as_i64().or_else(|| v["value"].as_i64())
}

/// A text field named `name` in the table's row `row`. Its ID is its own,
/// not its place's among the widgets: one that comes or goes above it
/// while it is typed in would take its keyboard (#2152).
fn named_field(ui: &mut egui::Ui, text: &mut String, name: &str, row: usize, width: f32) -> bool {
    let r = ui.add(
        egui::TextEdit::singleline(text)
            .id(egui::Id::unique(("stackup", name, row)))
            .desired_width(width),
    );
    let name = name.to_owned();
    r.widget_info(move || egui::WidgetInfo::labeled(egui::Role::TextInput, true, name.clone()));
    r.changed()
}

fn choice(ui: &mut egui::Ui, label: &str, value: &mut String, options: &[&str]) -> bool {
    let mut changed = false;
    // The label before its combo, as the other fields have theirs.
    let l = ui.label(label);
    let r = egui::ComboBox::from_id_salt(label)
        .selected_text(if value.is_empty() {
            "—"
        } else {
            value.as_str()
        })
        .show_ui(ui, |ui| {
            changed |= ui.selectable_value(value, String::new(), "—").changed();
            for o in options {
                changed |= ui.selectable_value(value, (*o).to_owned(), *o).changed();
            }
        });
    r.response.labelled_by(l.id);
    changed
}

/// Names a table's combo for a screen reader: its column's heading is no
/// label of its own.
fn named_combo(r: &egui::Response, label: &str, value: &str) {
    r.widget_info(|| {
        let mut i = egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label);
        i.current_text_value = Some(value.to_owned());
        i
    });
}

/// A copper thickness typed in µm as its weight in ounces.
fn weight(thickness: &str) -> String {
    ryueda::coord::nm(&serde_json::json!(thickness), ryueda::units::Unit::Mm)
        .map(|nm| format!("{} oz", ryueda::board::stackupcmd::weight_oz(nm)))
        .unwrap_or_default()
}

/// The span diagram: a bar a span across the copper layers it joins, with
/// Remove; Add takes from, to and kind.
fn spans(ui: &mut egui::Ui, w: &mut Window, edited: &mut bool) {
    ui.collapsing("Via spans", |ui| {
        if w.stackup.spans.is_empty() {
            ui.weak("None declared: through vias only, unless the preset makes blind ones");
        }
        let copper: Vec<String> = w.stackup.layers().iter().filter(|l| l.copper).filter_map(|l| l.name.clone()).collect();
        let mut gone = None;
        for (i, s) in w.stackup.spans.iter().enumerate() {
            ui.horizontal(|ui| {
                let from = copper.iter().position(|c| s["from"] == **c).unwrap_or(0);
                let to = copper.iter().position(|c| s["to"] == **c).unwrap_or(0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(16.0 * copper.len() as f32, 10.0), egui::Sense::hover());
                let bar = egui::Rect::from_min_max(r.min + egui::vec2(16.0 * from as f32, 0.0), r.min + egui::vec2(16.0 * (to + 1) as f32, 10.0));
                ui.painter().rect_filled(bar, 2.0, ui.visuals().selection.bg_fill);
                ui.label(format!("{} {} {}–{}", s["id"].as_str().unwrap_or("?"), s["kind"].as_str().unwrap_or("?"), s["from"].as_str().unwrap_or("?"), s["to"].as_str().unwrap_or("?")));
                if ui.small_button("Remove span").clicked() {
                    gone = Some(i);
                }
            });
        }
        if let Some(i) = gone {
            w.stackup.spans.remove(i);
            *edited = true;
        }
        if ui.button("Add a through span").clicked() && copper.len() >= 2 {
            let id = format!("s{}", w.stackup.spans.len() + 1);
            w.stackup.spans.push(serde_json::json!({"id": id, "from": copper[0], "to": copper[copper.len() - 1], "kind": "through"}));
            *edited = true;
        }
    });
}

/// Each impedance class's solve per signal layer.
fn impedance(ui: &mut egui::Ui, a: &serde_json::Value) {
    let rows = a["impedance"].as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        return;
    }
    ui.collapsing("Impedance", |ui| {
        egui::Grid::new("stackup-z").striped(true).show(ui, |ui| {
            for h in ["Class", "Target", "Layer", "Width", "Gap"] {
                ui.strong(h);
            }
            ui.end_row();
            for z in &rows {
                for l in z["layers"].as_array().into_iter().flatten() {
                    ui.label(
                        z["class"]
                            .as_str()
                            .unwrap_or(z["net"].as_str().unwrap_or("")),
                    );
                    ui.label(format!(
                        "{} Ω{}",
                        z["target_mohm"].as_i64().unwrap_or(0) / 1000,
                        if z["pair"] == true { " diff" } else { "" }
                    ));
                    ui.label(l["layer"].as_str().unwrap_or(""));
                    match (length(&l["width_nm"]), &l["unreachable"]) {
                        (Some(wd), _) => ui.label(crate::core::rules::mm(wd)),
                        (None, u) if !u.is_null() => {
                            ui.colored_label(ui.visuals().warn_fg_color, "unreachable")
                        }
                        _ => ui.label("—"),
                    };
                    ui.label(
                        length(&l["gap_nm"])
                            .map(crate::core::rules::mm)
                            .unwrap_or_default(),
                    );
                    ui.end_row();
                }
            }
        });
    });
}

/// Change preset…: the preset chosen, its dry run's DRC delta and any
/// warning 3p2's command gives (a layer count the preset doesn't match),
/// then Apply.
fn change_preset(ui: &mut egui::Ui, w: &mut Window) {
    let Some(to) = w.stackup.preset_to.clone() else {
        return;
    };
    ui.separator();
    ui.strong("Change preset");
    let mut chosen = to.clone();
    egui::ComboBox::from_label("Preset")
        .selected_text(&chosen)
        .show_ui(ui, |ui| {
            for p in w.presets.clone() {
                ui.selectable_value(&mut chosen, p.clone(), p);
            }
        });
    if chosen != to {
        w.stackup.preset_to = Some(chosen);
        w.stackup.preset_preview = None;
        w.preview_preset();
    }
    if let Some(v) = &w.stackup.preset_preview {
        for x in v["warnings"].as_array().into_iter().flatten() {
            ui.colored_label(
                ui.visuals().warn_fg_color,
                x["message"]
                    .as_str()
                    .unwrap_or(x["code"].as_str().unwrap_or_default()),
            );
        }
        let added = v["drc"]["added"].as_array().map_or(0, Vec::len);
        ui.label(format!(
            "This adds {added} finding{}",
            if added == 1 { "" } else { "s" }
        ));
    }
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                w.stackup.preset_preview.is_some(),
                egui::Button::new("Apply preset"),
            )
            .clicked()
        {
            w.apply_preset();
        }
        if ui.button("Cancel").clicked() {
            w.stackup.preset_to = None;
            w.stackup.preset_preview = None;
        }
    });
}
