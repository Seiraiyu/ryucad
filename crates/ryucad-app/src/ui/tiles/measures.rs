//! The Measures tile (design 1087, ryucad 35.E): each saved measurement
//! with its value and how it stands to its range, what it measures lit up
//! when pointed at and shown by its eye; and the chosen one's range and
//! its way onto a drawing. What the window's mode refuses isn't drawn
//! (#1366).

use crate::core::measures::Row;
use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::modes::{allowed, gated, gated_if, note};
use eframe::egui;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Pairs};
use std::collections::BTreeMap;

/// The table's lines, kept under the listing's counter, and what is
/// chosen and typed, by measurement.
#[derive(Debug, Default)]
pub struct Lines {
    table: Kept<u64>,
    chosen: Option<String>,
    /// Ranges typed and not what the file says.
    ranges: BTreeMap<String, (String, String)>,
    /// Drawings and views typed.
    drawings: BTreeMap<String, (String, String)>,
}

pub fn measures(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    if !ws.view.measures.loaded {
        ws.list_measures();
        ws.view.measures.loaded = true;
        ui.spinner();
        return;
    }
    if let Some(e) = &ws.view.measures.error {
        panel::section(ui, |ui| {
            ui.colored_label(ui.visuals().error_fg_color, &e.message);
        });
    }
    let rows = &ws.view.measures.rows;
    if rows.is_empty() {
        let how = "Measure something, then Save in the Measure window.";
        let cli = Some("ryucad measures save");
        panel::empty(ui, Icon::MEASURE, "No saved measurements", how, cli, |_| {});
        return;
    }
    panel::strip(ui, None, "Saved measurements", &rows.len().to_string());
    table(ui, ws, kept);
    let rows = &ws.view.measures.rows;
    let chosen = rows.iter().find(|r| kept.chosen.as_ref() == Some(&r.id));
    if let Some(row) = chosen.cloned() {
        panel::strip(ui, None, &row.name, "");
        range(ui, ws, &row, &mut kept.ranges);
        drawing(ui, ws, &row, &mut kept.drawings);
    }
}

/// Every saved measurement.
fn table(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    let delete = ws.control("measure.delete");
    let m = &ws.view.measures;
    let rows = &m.rows;
    kept.table.keep(m.rev, || rows.iter().map(line).collect());
    let columns = [
        Column::new("Name", Kind::Name),
        Column::new("Value", Kind::Number),
        Column::new("Range", Kind::Text),
    ];
    let actions = [
        Action {
            icon: Icon::EYE,
            name: &|k| format!("Show {}", rows[k].name),
            note: "Select what it measures and measure it again",
        },
        Action {
            icon: Icon::X,
            name: &|k| format!("Delete {}", rows[k].name),
            note: note(&delete),
        },
    ];
    let actions = &actions[..if allowed(&delete) { 2 } else { 1 }];
    let chosen = rows
        .iter()
        .position(|r| kept.chosen.as_ref() == Some(&r.id));
    let seen = Table::new("measures", &columns)
        .actions(actions)
        .pick(chosen)
        .show(ui, &mut kept.table);
    if let Some(k) = seen.pointed {
        let row = &rows[k];
        (ws.hover).point(&ws.model, "measures", row.id.as_str(), m.rev, || row.refs());
    }
    if let Some(k) = seen.picked {
        kept.chosen = (chosen != Some(k)).then(|| rows[k].id.clone());
    }
    match seen.action {
        Some((k, 0)) => {
            let spec = rows[k].spec.clone();
            ws.show_measure(&spec);
        }
        Some((k, _)) => {
            let id = rows[k].id.clone();
            ws.delete_measure(id);
        }
        None => {}
    }
}

/// The chosen one's limits, to type where the mode allows.
fn range(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    row: &Row,
    typed: &mut BTreeMap<String, (String, String)>,
) {
    let gate = ws.control("measure.edit");
    let (lo, hi) = &row.range;
    if !allowed(&gate) {
        let said = |s: &str| if s.is_empty() { "none" } else { s }.to_owned();
        panel::section(ui, |ui| {
            let pairs = Pairs::new(ui);
            pairs.text(ui, "At least", &said(lo));
            pairs.text(ui, "At most", &said(hi));
        });
        return;
    }
    let (mut a, mut b) = typed.get(&row.id).unwrap_or(&row.range).clone();
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        field(ui, &pairs, "At least", a != *lo, &mut a, "none");
        field(ui, &pairs, "At most", b != *hi, &mut b, "none");
    });
    panel::buttons(ui, |ui| {
        if gated(ui, &gate, egui::Button::new("Set range")).clicked() {
            let patch = crate::core::measures::range_patch(&a, &b);
            ws.edit_measure(row.id.clone(), None, Some(Some(patch)));
        }
    });
    if (&a, &b) == (lo, hi) {
        typed.remove(&row.id);
    } else {
        typed.insert(row.id.clone(), (a, b));
    }
}

/// The chosen one onto a drawing's view.
fn drawing(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    row: &Row,
    typed: &mut BTreeMap<String, (String, String)>,
) {
    let gate = ws.control("drawing.edit");
    if !allowed(&gate) {
        return;
    }
    let (name, view) = typed.entry(row.id.clone()).or_default();
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        field(ui, &pairs, "Drawing", false, name, "");
        field(ui, &pairs, "View", false, view, "v1");
    });
    panel::buttons(ui, |ui| {
        let ready = !name.is_empty() && !view.is_empty();
        if gated_if(ui, &gate, ready, egui::Button::new("Add to drawing")).clicked() {
            ws.measure_to_drawing(row.part.clone(), name.clone(), view.clone(), row.id.clone());
        }
    });
}

fn field(ui: &mut egui::Ui, pairs: &Pairs, label: &str, new: bool, text: &mut String, hint: &str) {
    pairs.field(ui, label, new, |ui| {
        let edit = egui::TextEdit::singleline(text).hint_text(hint);
        let r = ui.add(edit.desired_width(f32::INFINITY));
        let said = label.to_lowercase();
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, &said));
        r
    });
}

/// A measurement's line: its value in short, and its range with how it
/// stands to it.
fn line(row: &Row) -> Line {
    let told = row.value.clone().unwrap_or_default();
    let range = row.range_text();
    let (value, range) = match row.status.as_str() {
        "pass" => (
            row.short(),
            Cell::from(format!("✓ {range}")).tone(Tone::Good),
        ),
        "fail" => (
            row.short(),
            Cell::from(format!("× {range}")).tone(Tone::Bad),
        ),
        "measured" => (row.short(), Cell::from(range).tone(Tone::Weak)),
        // Why there is no value is its sign's hover.
        _ => {
            let mut l = Line::new([
                Cell::from(row.name.as_str()),
                Cell::from("—").tone(Tone::Warning),
                Cell::from(row.status.as_str()).tone(Tone::Warning),
            ]);
            l.mark = Some((Tone::Warning, told));
            return l;
        }
    };
    Line::new([
        Cell::from(row.name.as_str()),
        Cell::from(value).full(told),
        range,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn each_status_is_said_in_words_and_a_mark() {
        let of = |status: &str, range: serde_json::Value| {
            let v = json!({"id": "m", "name": "gap", "status": status, "range": range,
                "value": {"value": "0.12 mm", "exact": true}});
            let l = line(&Row::of(&v));
            (l.cells[1].text.clone(), l.cells[2].clone(), l.mark)
        };
        let both = json!({"min": "0.1 mm", "max": "0.2 mm"});
        let (value, range, mark) = of("pass", both);
        assert_eq!((value.as_str(), mark), ("0.12 mm", None));
        assert_eq!(
            (range.text.as_str(), range.tone),
            ("✓ 0.1 to 0.2", Tone::Good)
        );
        let (_, range, _) = of("fail", json!({"min": "0.15 mm"}));
        assert_eq!(
            (range.text.as_str(), range.tone),
            ("× at least 0.15", Tone::Bad)
        );
        assert_eq!(of("measured", json!(null)).1.text, "none");
        let gone = json!({"id": "m", "name": "gap", "status": "outdated",
            "error": {"message": "p/base/9 is gone"}});
        let l = line(&Row::of(&gone));
        assert_eq!(l.cells[2].text, "outdated");
        assert_eq!(l.mark, Some((Tone::Warning, "p/base/9 is gone".into())));
    }
}
