//! The Lint rules tile (ryueda 18.D): a thin view over
//! `core::lintrules`. A collapsing section per layer, a row per rule:
//! whether it is judged, its severity and weight (fixed, with a lock,
//! where the organisation decides them), its findings, and Edit, which
//! copies the command that edits it.

use crate::core::lintrules::{LintRules, Row};
use crate::core::window::Window;
use eframe::egui;

pub fn show(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    if !w.lint_rules.read {
        ui.weak("Reading the rules…");
        return;
    }
    if w.lint_rules.faults > 0 {
        ui.colored_label(
            ui.visuals().warn_fg_color,
            format!(
                "{} rule(s) left out: `ryueda lint` lists why",
                w.lint_rules.faults
            ),
        );
    }
    let layers = w.lint_rules.layers.clone();
    egui::ScrollArea::vertical()
        .id_salt("lint_rules")
        .show(ui, |ui| {
            for l in &layers {
                let open = l.layer != "builtin";
                egui::CollapsingHeader::new(format!("{} ({})", l.title(), l.rules.len()))
                    .id_salt(&l.layer)
                    .default_open(open)
                    .show(ui, |ui| {
                        if l.rules.is_empty() {
                            ui.weak("No rules.");
                        }
                        for r in &l.rules {
                            ui.push_id(&r.full, |ui| row(ui, w, r, copy));
                        }
                    });
            }
        });
}

fn row(ui: &mut egui::Ui, w: &mut Window, r: &Row, copy: &mut Option<String>) {
    ui.horizontal(|ui| {
        let mut on = r.on();
        let fixed = r.fixed();
        let toggled = ui
            .add_enabled(!fixed, egui::Checkbox::without_text(&mut on))
            .on_hover_text(if fixed {
                "The organisation decides this rule"
            } else {
                "Judge this rule"
            })
            .changed();
        if toggled && let Some(ask) = w.lint_rules.toggle(&r.full) {
            w.lint_rule_write(ask);
        }
        if fixed {
            ui.label("🔒")
                .on_hover_text(format!("{}: {}", r.state, r.full));
        }
        let mut severity = r.severity.clone();
        ui.add_enabled_ui(!fixed, |ui| {
            egui::ComboBox::from_id_salt("severity")
                .selected_text(&severity)
                .width(70.0)
                .show_ui(ui, |ui| {
                    for s in ["error", "warning", "off"] {
                        ui.selectable_value(&mut severity, s.to_owned(), s);
                    }
                });
        });
        if severity != r.severity
            && let Some(ask) = w.lint_rules.set_severity(&r.full, &severity)
        {
            w.lint_rule_write(ask);
        }
        let mut weight = r.weight;
        let dragged = ui
            .add_enabled(
                !fixed,
                egui::DragValue::new(&mut weight)
                    .range(0..=100)
                    .prefix("× "),
            )
            .on_hover_text("Points per finding")
            .drag_stopped();
        if dragged
            && weight != r.weight
            && let Some(ask) = w.lint_rules.set_weight(&r.full, weight)
        {
            w.lint_rule_write(ask);
        }
        let found = if r.findings == 1 {
            "1 finding".to_owned()
        } else {
            format!("{} findings", r.findings)
        };
        ui.label(found);
        ui.label(egui::RichText::new(&r.full).monospace());
        if r.board {
            ui.weak("boards")
                .on_hover_text("Judges the project's boards, not its sheets");
        }
        if r.full.contains(':') {
            let hover = match &r.path {
                Some(p) if !r.personal() => format!("Copy the edit command ({p})"),
                _ => "Copy the edit command".to_owned(),
            };
            if ui.small_button("Edit").on_hover_text(hover).clicked() {
                *copy = Some(LintRules::edit_command(&r.full));
            }
        }
    });
    if !r.what.is_empty() {
        ui.indent("what", |ui| ui.weak(&r.what));
    }
}
