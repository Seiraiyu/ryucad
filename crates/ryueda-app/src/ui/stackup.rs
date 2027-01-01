//! The Stackup tile (ryueda 19.D): a thin view over `core::stackup`. The
//! cross-section to scale on the left; on the right the table (one row a
//! layer), the build, finish and colours, Apply, the via spans, the
//! impedance each class solves to per signal layer, and Change preset.

use crate::core::stackup::{Band, Layer};
use crate::core::window::Window;
use eframe::egui::{self, Color32, Stroke};
use ryu_app::icon::Icon;
use ryu_app::panel;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone, Typed};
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

/// What the tile keeps between frames: its tables, each kept by its lines
/// themselves, a page of them at most.
#[derive(Default)]
pub struct Lines {
    layers: Kept<Vec<Line>>,
    spans: Kept<Vec<Line>>,
    impedance: Kept<Vec<Line>>,
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines) {
    let greyed = w.stackup.error.is_some();
    if let Some(e) = &w.stackup.error {
        panel::words(ui, &[(Tone::Bad, format!("Stackup: {}", e.message))]);
    }
    if w.stackup.answer.is_none() {
        if !greyed {
            panel::empty(
                ui,
                Icon::TABLE,
                "No board shown",
                "Open a board to see its layers.",
                None,
                |_| {},
            );
        }
        return;
    }
    ui.add_enabled_ui(!greyed, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Narrower than the section and the table: the section above the
        // page, whose table scrolls sideways.
        if ui.available_width() < SECTION_WIDTH + TABLE_WIDTH {
            egui::ScrollArea::vertical()
                .id_salt("stackup-section")
                .max_height((ui.available_height() * 0.4).min(200.0))
                .auto_shrink([false, true])
                .show(ui, |ui| section(ui, w, 0.0));
            page(ui, w, kept);
            return;
        }
        let (all, height) = (ui.available_rect_before_wrap(), ui.available_height());
        let line = ui.visuals().widgets.noninteractive.bg_stroke;
        let split = all.left() + SECTION_WIDTH;
        ui.painter().vline(split, all.y_range(), line);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            for (width, left) in [
                (SECTION_WIDTH, true),
                (all.width() - SECTION_WIDTH - 1.0, false),
            ] {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        if left {
                            egui::ScrollArea::vertical()
                                .id_salt("stackup-section")
                                .auto_shrink(false)
                                .show(ui, |ui| section(ui, w, 420.0));
                        } else {
                            page(ui, w, kept);
                        }
                    },
                );
            }
        });
    });
}

/// The section's column, beside the page.
const SECTION_WIDTH: f32 = 160.0;

/// About what the table's columns take.
const TABLE_WIDTH: f32 = 590.0;

/// The least a layer is drawn tall: room for its thickness beside it.
const BAND: f32 = 14.0;

fn colour(kind: &str, dark: bool) -> Color32 {
    match (kind, dark) {
        ("copper", _) => Color32::from_rgb(0xc8, 0x7f, 0x3a),
        ("core", false) => Color32::from_rgb(0xb9, 0xc7, 0x8a),
        ("core", true) => Color32::from_rgb(0x5d, 0x6a, 0x3a),
        (_, false) => Color32::from_rgb(0xdf, 0xe6, 0xb8),
        (_, true) => Color32::from_rgb(0x46, 0x4f, 0x2c),
    }
}

/// `nm` in millimetres.
fn mm3(nm: &serde_json::Value) -> String {
    format!("{:.3} mm", nm.as_i64().unwrap_or(0) as f64 / 1e6)
}

/// The cross-section to scale under its strip, `most` tall where there is
/// room: a thin layer is drawn tall enough for its true thickness to be
/// read beside it.
fn section(ui: &mut egui::Ui, w: &Window, most: f32) {
    let Some(a) = &w.stackup.answer else {
        return;
    };
    panel::strip(ui, None, "Section", &mm3(&a["thickness_nm"]));
    let layers = a["layers"].as_array().map_or(0, Vec::len);
    let height = (ui.available_height() - 16.0)
        .min(most)
        .max(BAND * layers as f32 + 24.0);
    panel::section(ui, |ui| {
        let size = egui::vec2(ui.available_width(), height);
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let dark = ui.visuals().dark_mode;
        for Band {
            top,
            height: h,
            kind,
            label,
        } in w.stackup.section(height, BAND)
        {
            let r = egui::Rect::from_min_size(rect.min + egui::vec2(0.0, top), egui::vec2(70.0, h));
            ui.painter().rect_filled(r, 0.0, colour(kind, dark));
            ui.painter().rect_stroke(
                r,
                0.0,
                Stroke::new(0.5, ui.visuals().weak_text_color()),
                egui::StrokeKind::Inside,
            );
            let at = egui::Rect::from_min_max(
                egui::pos2(r.right() + 6.0, r.top()),
                egui::pos2(rect.right(), r.bottom()),
            );
            let text = egui::RichText::new(label).size(11.0);
            ui.put(at, |ui: &mut egui::Ui| {
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(text).truncate())
                })
                .inner
            });
        }
    });
}

/// The build and what is wrong with it or its total, always in view; the
/// table and the rest scroll under them.
fn page(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines) {
    let Some(a) = w.stackup.answer.clone() else {
        return;
    };
    let mut edited = false;
    panel::strip(ui, None, "Stackup", a["preset"].as_str().unwrap_or(""));
    panel::section(ui, |ui| {
        ui.horizontal_wrapped(|ui| edited |= build(ui, w, &a));
        // What is wrong as it's typed takes the total's one line, so
        // typing moves no row (as the Rules tile's, #2152).
        let line = match &w.stackup.fault {
            Some(why) => egui::RichText::new(why).color(ui.visuals().error_fg_color),
            None => egui::RichText::new(total(w, &a)).weak(),
        };
        ui.add(egui::Label::new(line).truncate());
    });
    egui::ScrollArea::vertical()
        .id_salt("stackup-page")
        .auto_shrink(false)
        .show(ui, |ui| {
            change_preset(ui, w);
            edited |= table(ui, w, &mut kept.layers);
            edited |= board(ui, w);
            let warnings: Vec<(Tone, String)> = (a["warnings"].as_array().into_iter().flatten())
                .filter_map(|x| Some((Tone::Warning, x["message"].as_str()?.to_owned())))
                .collect();
            panel::words(ui, &warnings);
            panel::buttons(ui, |ui| {
                let can = w.stackup.dirty() && w.stackup.fault.is_none();
                if ui
                    .add_enabled(can, ryu_app::buttons::main(can, "Apply"))
                    .clicked()
                {
                    w.apply_stackup();
                }
                if ui
                    .add_enabled(w.stackup.dirty(), egui::Button::new("Revert"))
                    .clicked()
                {
                    w.stackup.revert();
                    edited = true;
                }
            });
            edited |= spans(ui, w, &mut kept.spans);
            impedance(ui, &a, &mut kept.impedance);
        });
    if edited {
        w.stackup_edited(Instant::now());
    }
}

/// The build: the template the layers match, the others offered; and
/// Change preset.
fn build(ui: &mut egui::Ui, w: &mut Window, a: &serde_json::Value) -> bool {
    let matched = a["template"].as_str().unwrap_or("custom");
    let now = w.stackup.template.as_deref().unwrap_or(matched).to_owned();
    let mut chosen = now.clone();
    let label = ui.label("Build");
    egui::ComboBox::from_id_salt("build")
        .selected_text(&now)
        .show_ui(ui, |ui| {
            for t in (a["offered"].as_array().into_iter().flatten()).filter_map(|t| t.as_str()) {
                ui.selectable_value(&mut chosen, t.to_owned(), t);
            }
        })
        .response
        .labelled_by(label.id);
    if ui.button("Change preset…").clicked() {
        w.stackup.preset_to = Some(a["preset"].as_str().unwrap_or_default().to_owned());
    }
    let taken = chosen != now;
    if taken {
        w.stackup.take_template(&chosen);
    }
    taken
}

/// The whole thickness beside the preset's.
fn total(w: &Window, a: &serde_json::Value) -> String {
    let tolerance = match w.stackup.tolerance.trim() {
        "" => "no tolerance set".to_owned(),
        t => format!("±{t} %"),
    };
    format!(
        "Total {}, the preset’s is {}, {tolerance}",
        mm3(&a["thickness_nm"]),
        mm3(&a["preset_thickness_nm"]),
    )
}

/// The layers, one row each, every field of them to edit.
fn table(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept<Vec<Line>>) -> bool {
    let mut layers = w.stackup.layers();
    let rows = layers.len();
    let own: Vec<Option<Layer>> = (0..rows).map(|k| w.stackup.own(k, rows).cloned()).collect();
    let lines: Vec<Line> = (layers.iter())
        .map(|l| {
            let name = match (&l.name, l.copper) {
                (Some(n), _) => Cell::from(n.as_str()),
                (None, true) => Cell::from("copper"),
                (None, false) => Cell::from("dielectric").tone(Tone::Weak),
            };
            let weight = match l.copper {
                true => weight(&l.thickness),
                false => String::new(),
            };
            let blank = Cell::default;
            Line {
                strong: l.copper,
                ..Line::new([
                    name,
                    blank(),
                    weight.into(),
                    blank(),
                    blank(),
                    blank(),
                    blank(),
                ])
            }
        })
        .collect();
    let typed: Vec<Typed> = (layers.iter().zip(&own))
        .map(|(l, own)| {
            // A new layer's name is the daemon's to give.
            let same = (own.as_ref()).is_some_and(|o| {
                *l == Layer {
                    name: l.name.clone(),
                    ..o.clone()
                }
            });
            match same {
                true => Typed::Same,
                false => Typed::Changed,
            }
        })
        .collect();
    let columns = [
        Column::new("Layer", Kind::Name),
        Column::new("Thickness", Kind::Field(88.0)),
        Column::new("Weight", Kind::Number),
        Column::new("Role, form", Kind::Field(84.0)),
        Column::new("Plane nets, material", Kind::Field(130.0)),
        Column::new("εr", Kind::Field(48.0)),
        Column::new("Loss", Kind::Field(56.0)),
    ];
    let mut edited = false;
    let mut fields = |ui: &mut egui::Ui, k: usize, c: usize| {
        let (l, own) = (&mut layers[k], own[k].as_ref());
        let (r, moved) = match (c, l.copper) {
            (1, _) => (
                named_field(ui, &mut l.thickness, "Thickness", k, ""),
                own.is_none_or(|o| o.thickness != l.thickness),
            ),
            (3, true) => (
                named_choice(ui, &mut l.role, "Role", k, &["signal", "plane", "mixed"]),
                own.is_none_or(|o| o.role != l.role),
            ),
            (3, false) => (
                named_choice(ui, &mut l.form, "Form", k, &["", "core", "prepreg"]),
                own.is_none_or(|o| o.form != l.form),
            ),
            // A hint, so the field shows while empty (#1752's e2e).
            (4, true) => (
                named_field(ui, &mut l.nets, "Plane nets", k, "rail:gnd, …"),
                own.is_none_or(|o| o.nets != l.nets),
            ),
            (4, false) => (
                named_field(ui, &mut l.material, "Material", k, ""),
                own.is_none_or(|o| o.material != l.material),
            ),
            (5, false) => (
                named_field(ui, &mut l.er, "εr", k, ""),
                own.is_none_or(|o| o.er != l.er),
            ),
            (6, false) => (
                named_field(ui, &mut l.loss, "Loss tangent", k, ""),
                own.is_none_or(|o| o.loss != l.loss),
            ),
            _ => return,
        };
        edited |= r.changed();
        if moved {
            panel::edge(ui, &r, &Typed::Changed);
        }
    };
    kept.keep(lines.clone(), || lines.clone());
    Table::new("layers", &columns)
        .readable()
        .typed(&|k| typed[k].clone())
        .fields(&mut fields)
        .show(ui, kept);
    if edited {
        *w.stackup.edit() = layers;
    }
    panel::buttons(ui, |ui| {
        if ui.button("Add a layer pair").clicked() {
            w.stackup.add_pair();
            edited = true;
        }
        if ui.button("Remove a layer pair").clicked() {
            w.stackup.remove_pair();
            edited = true;
        }
    });
    edited
}

/// Finish, colours and tolerance: each beside its label, on more lines in
/// a narrow tile.
fn board(ui: &mut egui::Ui, w: &mut Window) -> bool {
    panel::strip(ui, None, "Board", "");
    let mut edited = false;
    let s = &mut w.stackup;
    panel::section(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (label, width, value, options) in [
                ("Finish", 130.0, &mut s.finish, &FINISHES[..]),
                ("Mask", 84.0, &mut s.mask_colour, &COLOURS[..]),
                ("Silk", 84.0, &mut s.silk_colour, &COLOURS[..]),
            ] {
                beside(ui, width + 60.0, |ui| {
                    edited |= choice(ui, label, width, value, options);
                });
            }
            beside(ui, 150.0, |ui| {
                ui.label("Tolerance %");
                beside(ui, 56.0, |ui| {
                    let r = named_field(ui, &mut s.tolerance, "Thickness tolerance", 0, "");
                    edited |= r.changed();
                });
            });
        });
    });
    edited
}

/// `add` on one line that is `width` wide, whole on the next line where
/// this one hasn't the room.
fn beside(ui: &mut egui::Ui, width: f32, add: impl FnOnce(&mut egui::Ui)) {
    let size = egui::vec2(width, ui.spacing().interact_size.y);
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.allocate_ui_with_layout(size, layout, add);
}

/// A solved length as `board stackup` answers it: `{value, source}`
/// (the CLI's 300 µm the window once showed as "—", #1752's e2e), or a
/// bare number.
fn length(v: &serde_json::Value) -> Option<i64> {
    v.as_i64().or_else(|| v["value"].as_i64())
}

/// A text field named `name` in the table's row `row`, as wide as its
/// cell. Its ID is its own, not its place's among the widgets: one that
/// comes or goes above it while it is typed in would take its keyboard
/// (#2152).
fn named_field(
    ui: &mut egui::Ui,
    text: &mut String,
    name: &str,
    row: usize,
    hint: &str,
) -> egui::Response {
    let field = egui::TextEdit::singleline(text)
        .id(egui::Id::unique(("stackup", name, row)))
        .hint_text(hint)
        .desired_width(ui.available_width());
    ui.add(field).accessible_name(name)
}

/// One of `options` in the table's row `row`, named for a screen reader:
/// its column's heading is no label of its own.
fn named_choice(
    ui: &mut egui::Ui,
    value: &mut String,
    name: &str,
    row: usize,
    options: &[&str],
) -> egui::Response {
    let mut changed = false;
    let mut r = egui::ComboBox::from_id_salt((name, row))
        .width(ui.available_width())
        .truncate()
        .selected_text(or_dash(value).to_owned())
        .show_ui(ui, |ui| {
            for o in options {
                changed |= (ui.selectable_value(value, (*o).to_owned(), or_dash(o))).changed();
            }
        })
        .response
        .accessible_name(name);
    if changed {
        r.mark_changed();
    }
    r
}

fn or_dash(value: &str) -> &str {
    match value {
        "" => "—",
        v => v,
    }
}

fn choice(
    ui: &mut egui::Ui,
    label: &str,
    width: f32,
    value: &mut String,
    options: &[&str],
) -> bool {
    let mut changed = false;
    // The label before its combo, as the other fields have theirs.
    let l = ui.label(label);
    let r = egui::ComboBox::from_id_salt(label)
        .width(width)
        .selected_text(or_dash(value).to_owned())
        .show_ui(ui, |ui| {
            changed |= ui.selectable_value(value, String::new(), "—").changed();
            for o in options {
                changed |= ui.selectable_value(value, (*o).to_owned(), *o).changed();
            }
        });
    r.response.labelled_by(l.id);
    changed
}

/// A copper thickness typed in µm as its weight in ounces.
fn weight(thickness: &str) -> String {
    ryueda::coord::nm(&serde_json::json!(thickness), ryueda::units::Unit::Mm)
        .map(|nm| format!("{} oz", ryueda::board::stackupcmd::weight_oz(nm)))
        .unwrap_or_default()
}

/// The via spans, each with Remove; Add takes the whole board through.
fn spans(ui: &mut egui::Ui, w: &mut Window, kept: &mut Kept<Vec<Line>>) -> bool {
    let list = &w.stackup.spans;
    panel::strip(ui, None, "Via spans", &list.len().to_string());
    let mut edited = false;
    if list.is_empty() {
        let none = "None declared: through vias only, unless the preset makes blind ones";
        panel::words(ui, &[(Tone::Weak, none.into())]);
    } else {
        let s = |v: &serde_json::Value| v.as_str().unwrap_or("?").to_owned();
        let lines: Vec<Line> = (list.iter())
            .map(|v| {
                let layers = format!("{} to {}", s(&v["from"]), s(&v["to"]));
                Line::new([s(&v["id"]), s(&v["kind"]), layers])
            })
            .collect();
        kept.keep(lines.clone(), || lines.clone());
        let columns = [
            Column::new("Span", Kind::Text),
            Column::new("Kind", Kind::Text),
            Column::new("Layers", Kind::Name),
        ];
        let remove = [Action {
            icon: Icon::TRASH,
            name: &|_| "Remove span".into(),
            note: "",
        }];
        let seen = Table::new("spans", &columns)
            .actions(&remove)
            .show(ui, kept);
        if let Some((k, _)) = seen.action {
            w.stackup.spans.remove(k);
            edited = true;
        }
    }
    panel::buttons(ui, |ui| {
        if !ui.button("Add a through span").clicked() {
            return;
        }
        let copper: Vec<String> = (w.stackup.layers().into_iter())
            .filter(|l| l.copper)
            .filter_map(|l| l.name)
            .collect();
        if let [top, .., bottom] = &copper[..] {
            let id = format!("s{}", w.stackup.spans.len() + 1);
            w.stackup
                .spans
                .push(serde_json::json!({"id": id, "from": top, "to": bottom, "kind": "through"}));
            edited = true;
        }
    });
    edited
}

/// Each impedance class's solve per signal layer.
fn impedance(ui: &mut egui::Ui, a: &serde_json::Value, kept: &mut Kept<Vec<Line>>) {
    let classes = a["impedance"].as_array().map_or(&[][..], |z| z);
    if classes.is_empty() {
        return;
    }
    panel::strip(ui, None, "Impedance", &classes.len().to_string());
    let mut lines = Vec::new();
    for z in classes {
        let name = (z["class"].as_str().or(z["net"].as_str())).unwrap_or("");
        let target = format!(
            "{} Ω{}",
            z["target_mohm"].as_i64().unwrap_or(0) / 1000,
            if z["pair"] == true { " pair" } else { "" }
        );
        for l in z["layers"].as_array().into_iter().flatten() {
            let out = !l["unreachable"].is_null();
            let width = match length(&l["width_nm"]) {
                Some(wd) => Cell::from(crate::core::rules::mm(wd)),
                None if out => Cell::from("unreachable").tone(Tone::Warning),
                None => Cell::from("—"),
            };
            let gap = length(&l["gap_nm"]).map(crate::core::rules::mm);
            let layer = l["layer"].as_str().unwrap_or("");
            let texts = [name, &target, layer].map(Cell::from);
            let line = Line::new(
                texts
                    .into_iter()
                    .chain([width, gap.unwrap_or_default().into()]),
            );
            lines.push(line);
        }
    }
    kept.keep(lines.clone(), || lines.clone());
    let columns = [
        Column::new("Class", Kind::Name),
        Column::new("Target", Kind::Text),
        Column::new("Layer", Kind::Text),
        Column::new("Width", Kind::Number),
        Column::new("Gap", Kind::Number),
    ];
    Table::new("impedance", &columns).show(ui, kept);
}

/// Change preset…: the preset chosen, its dry run's DRC delta and any
/// warning 3p2's command gives (a layer count the preset doesn't match),
/// then Apply. Under the button that opens it.
fn change_preset(ui: &mut egui::Ui, w: &mut Window) {
    let Some(to) = w.stackup.preset_to.clone() else {
        return;
    };
    panel::strip(ui, None, "Change preset", "");
    let mut chosen = to.clone();
    panel::section(ui, |ui| {
        ui.horizontal(|ui| {
            let l = ui.label("Preset");
            egui::ComboBox::from_id_salt("preset")
                .selected_text(&chosen)
                .show_ui(ui, |ui| {
                    for p in &w.presets {
                        ui.selectable_value(&mut chosen, p.clone(), p);
                    }
                })
                .response
                .labelled_by(l.id);
        });
        let Some(v) = &w.stackup.preset_preview else {
            return;
        };
        for x in v["warnings"].as_array().into_iter().flatten() {
            let text = x["message"].as_str().or(x["code"].as_str());
            let colour = ui.visuals().warn_fg_color;
            let text = egui::RichText::new(text.unwrap_or_default()).color(colour);
            ui.add(egui::Label::new(text).wrap());
        }
        let added = v["drc"]["added"].as_array().map_or(0, Vec::len);
        ui.label(format!(
            "This adds {added} finding{}",
            if added == 1 { "" } else { "s" }
        ));
    });
    if chosen != to {
        w.stackup.preset_to = Some(chosen);
        w.stackup.preset_preview = None;
        w.preview_preset();
    }
    panel::buttons(ui, |ui| {
        let ready = w.stackup.preset_preview.is_some();
        if ui
            .add_enabled(ready, egui::Button::new("Apply preset"))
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
