//! The Parameters tile: the part's parameters in a table, each as
//! written, edited in place, and its value; what is wrong with any or
//! worth knowing, in words below; and one to add.

use crate::core::params::Params;
use crate::core::workspace::Workspace;
use crate::ui::form::{self, Banner, Keys};
use crate::ui::modes::allowed;
use crate::ui::tiles::properties::told;
use crate::ui::view::View;
use eframe::egui;
use ryu_app::panel::table::{Cell, Column, Kept, Kind, Line, Table, Tone, Typed};
use ryu_app::panel::{self, Pairs};
use std::collections::BTreeMap;

/// The table's lines, kept while they say the same.
pub type Lines = Kept<Vec<Line>>;

/// What Apply says besides its name: Equations' writes one row.
const ALL: &str = "Writes every changed row and the one to add (Enter in a field)";

/// The parameters of the chosen feature's part (or the first part). Apply
/// (or Enter) sends `param.set` against the revision they were read at;
/// Revert (or Esc) puts back what was read. What the window's mode
/// refuses isn't drawn, and what was typed waits for one that doesn't.
pub fn parameters(ui: &mut egui::Ui, ws: &mut Workspace, view: &View, kept: &mut Lines) {
    let part = ws.model.followed_part(view.chosen.as_ref());
    ws.show_params(part.as_deref());
    let gate = ws.control("param.set");
    let edit = allowed(&gate);
    // Open uncertainty marks on the part's parameters (design 1087).
    let marks = ws.annotations.assumed();
    let Some(p) = &mut ws.parameters.params else {
        return;
    };
    panel::strip(ui, None, "Parameters", &p.part);
    let mut card = None;
    if edit {
        let what = format!("{}'s parameters", p.part);
        let (asked, show) = told(ui, &what, &p.changed, p.error.as_ref());
        match asked {
            Some(Banner::Reload) => p.changed.clear(),
            Some(Banner::KeepMine) => p.keep_mine(),
            None => {}
        }
        card = p.error.clone().filter(|_| show);
    }
    let mut keys = Keys::default();
    if p.params.is_empty() {
        let how = match edit {
            true => "No parameters yet: add one below, or `ryucad param set`.",
            false => "No parameters yet: `ryucad param set` adds one.",
        };
        panel::section(ui, |ui| ui.weak(how));
    } else {
        table(ui, p, &marks, edit, kept, &mut keys);
    }
    if !edit {
        return;
    }
    panel::strip(ui, None, "Add a parameter", "");
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        for (label, text, said) in [
            ("Name", &mut p.new_name, "new parameter's name"),
            ("Value", &mut p.new_value, "new parameter's value"),
        ] {
            let new = !text.trim().is_empty();
            let r = pairs.field(ui, label, new, |ui| {
                let edit = egui::TextEdit::singleline(text).font(egui::TextStyle::Monospace);
                let r = ui.add(edit.desired_width(f32::INFINITY));
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, said));
                r
            });
            // Enter in either adds it; Esc is for the whole panel.
            keys.take(ui, &r);
        }
    });
    let (dirty, saving) = (p.dirty(), p.saving);
    let names = ("Apply parameters", "Revert parameters");
    let foot = form::acts(ui, dirty, saving, names, ALL, &gate);
    if (foot.revert || keys.revert) && dirty {
        for row in &mut p.params {
            row.field.text.clone_from(&row.field.read);
            row.field.error = None;
        }
        p.new_name.clear();
        p.new_value.clear();
        p.error = None;
    }
    if (foot.apply || keys.apply) && dirty && !saving {
        ws.save_params();
    }
    if let Some(e) = card {
        ws.open_card(e);
    }
}

/// The table, and under it what is wrong with a row or worth knowing.
fn table(
    ui: &mut egui::Ui,
    p: &mut Params,
    marks: &BTreeMap<String, Vec<String>>,
    edit: bool,
    kept: &mut Lines,
    keys: &mut Keys,
) {
    let typed: Vec<Typed> = (p.params.iter())
        .map(|r| match edit {
            true => form::typed(&r.field),
            false => Typed::Same,
        })
        .collect();
    let mut words = Vec::new();
    let mut lines = Vec::new();
    for (row, t) in p.params.iter().zip(&typed) {
        let name = &row.field.name;
        if let Typed::Wrong(e) = t {
            words.push((Tone::Bad, format!("{name}: {e}")));
        }
        let mut l = Line::new([
            Cell::from(name.as_str()),
            Cell::from(row.field.read.as_str()),
            Cell::from(row.value.as_str()),
        ]);
        if !row.used_by.is_empty() {
            l.cells[0].full = Some(format!("{name}, used by {}", row.used_by.join(", ")));
        }
        let mut said = |tone, why: String| {
            l.mark.get_or_insert((tone, why.clone()));
            words.push((tone, format!("{name}: {why}")));
        };
        if let Some(e) = &row.error {
            said(Tone::Bad, e.clone());
            l.cells[2] = Cell::from("fails").tone(Tone::Bad);
        }
        let key = crate::core::annotations::param_key(Some(&p.part), name);
        if let Some(c) = marks.get(&key) {
            said(Tone::Warning, format!("unconfirmed, {}", c.join("; ")));
        }
        if row.unused {
            said(Tone::Warning, "nothing reads it".to_owned());
        }
        lines.push(l);
    }
    kept.keep(lines.clone(), || lines.clone());
    let columns = [
        Column::new("Name", Kind::Name),
        Column::new("Written", written(ui, edit, 0.44)),
        Column::new("Value", Kind::Number),
    ];
    let mut fields = |ui: &mut egui::Ui, k: usize, _: usize| {
        let f = &mut p.params[k].field;
        let name = f.name.clone();
        let r = form::cell(ui, &name, f, typed[k].clone());
        keys.take(ui, &r);
    };
    Table::new("parameters", &columns)
        .typed(&|k| typed[k].clone())
        .fields(&mut fields)
        .show(ui, kept);
    words.sort_by_key(|(t, _)| *t != Tone::Bad);
    form::words(ui, &words);
}

/// The column of what is written: a field `share` of the panel wide, or
/// text where nothing can be edited.
pub(crate) fn written(ui: &egui::Ui, edit: bool, share: f32) -> Kind {
    match edit {
        true => Kind::Field((ui.available_width() * share).clamp(90.0, 330.0)),
        false => Kind::Text,
    }
}
