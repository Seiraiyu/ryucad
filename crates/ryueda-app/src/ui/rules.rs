//! The Rules tile (ryueda 19.D): a thin view over `core::rules`. The tree
//! on the left (the board's defaults, each class, each scoped rule, the
//! preset, ERC and lint), the chosen node's page on the right: each rule
//! as written and resolved with its source and the preset's floor, a
//! field to edit it in any unit, what the edit would add to and take off
//! the board's DRC, and Apply.

use crate::core::rules::{Node, mm};
use crate::core::window::Window;
use eframe::egui;
use std::time::Instant;

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    let greyed = w.rules.error.is_some();
    if let Some(e) = &w.rules.error {
        ui.colored_label(ui.visuals().error_fg_color, format!("Rules: {}", e.message));
    }
    ui.add_enabled_ui(!greyed, |ui| {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(180.0);
                egui::ScrollArea::vertical()
                    .id_salt("rules-tree")
                    .show(ui, |ui| tree(ui, w));
            });
            ui.separator();
            ui.vertical(|ui| {
                egui::ScrollArea::vertical()
                    .id_salt("rules-page")
                    .show(ui, |ui| page(ui, w));
            });
        });
    });
}

fn tree(ui: &mut egui::Ui, w: &mut Window) {
    for (node, title) in w.rules.tree() {
        let chosen = w.rules.chosen.as_ref() == Some(&node);
        if ui.selectable_label(chosen, title).clicked() {
            w.rules.choose(node);
        }
    }
}

fn page(ui: &mut egui::Ui, w: &mut Window) {
    let Some(n) = w.rules.chosen.clone() else {
        ui.weak("Choose rules on the left");
        return;
    };
    match &n {
        Node::Board | Node::Class(_) => set_page(ui, w, &n),
        Node::Scoped(id) => scoped(ui, w, id),
        Node::Preset => preset(ui, w),
        Node::Erc => erc(ui, w),
        Node::Lint => lint(ui, w),
    }
}

/// A rule set's page: one row a rule.
fn set_page(ui: &mut egui::Ui, w: &mut Window, n: &Node) {
    let unit = w.unit;
    let rows = w.rules.page(n);
    let mut edited = false;
    egui::Grid::new("rules-rows")
        .striped(true)
        .num_columns(5)
        .show(ui, |ui| {
            ui.strong("Rule");
            ui.strong("Value");
            ui.strong("Resolved");
            ui.strong("Floor");
            ui.end_row();
            for row in &rows {
                ui.label(&row.label);
                let mut text = w
                    .rules
                    .edits
                    .get(&row.key)
                    .cloned()
                    .unwrap_or_else(|| row.written.map(mm).unwrap_or_default());
                let r = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(90.0)
                        .hint_text("unset"),
                );
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, row.label.clone())
                });
                edited |= r.changed();
                ui.label(match row.resolved {
                    Some(v) => format!("{} ({})", mm(v), row.source),
                    None => "—".to_owned(),
                });
                w.rules.edits.insert(row.key.clone(), text.clone());
                ui.weak(row.floor.map(mm).unwrap_or_default());
                if let Some(why) = w.rules.local_fault(row, &text, unit) {
                    ui.colored_label(ui.visuals().error_fg_color, why);
                }
                ui.end_row();
            }
        });
    // Rows the person didn't touch aren't edits.
    w.rules.edits.retain(|k, t| {
        rows.iter()
            .find(|r| r.key == *k)
            .is_none_or(|r| r.written.map(mm).unwrap_or_default() != *t)
    });
    if edited {
        w.rules_edited(Instant::now());
    }
    ui.separator();
    preview(ui, w);
    let faults = rows.iter().any(|r| {
        w.rules
            .edits
            .get(&r.key)
            .is_some_and(|t| w.rules.local_fault(r, t, unit).is_some())
    });
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !w.rules.edits.is_empty() && !faults,
                egui::Button::new("Apply"),
            )
            .clicked()
        {
            w.apply_rules();
        }
        if ui
            .add_enabled(!w.rules.edits.is_empty(), egui::Button::new("Revert"))
            .clicked()
        {
            w.rules.edits.clear();
            w.rules.preview = None;
        }
    });
}

/// What the edits would add to and take off the board's DRC.
fn preview(ui: &mut egui::Ui, w: &Window) {
    let Some((_, drc)) = &w.rules.preview else {
        if !w.rules.edits.is_empty() {
            ui.weak("Checking…");
        }
        return;
    };
    let added = drc["added"].as_array().map_or(0, Vec::len);
    let removed = drc["removed"].as_array().map_or(0, Vec::len);
    ui.label(format!(
        "This adds {added} finding{} and clears {removed}",
        if added == 1 { "" } else { "s" }
    ));
    for f in drc["added"].as_array().into_iter().flatten().take(5) {
        ui.weak(format!("+ {}", f["message"].as_str().unwrap_or_default()));
    }
}

/// A scoped rule's page (Task 18).
fn scoped(_: &mut egui::Ui, _: &mut Window, _: &str) {}

/// The preset's page (Task 18).
fn preset(_: &mut egui::Ui, _: &mut Window) {}

/// ERC's severities (Task 18).
fn erc(_: &mut egui::Ui, _: &mut Window) {}

/// Lint's weights (Task 18).
fn lint(_: &mut egui::Ui, _: &mut Window) {}
