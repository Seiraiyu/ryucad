//! The Equations tile: every parameter of the project and of each part,
//! and every expression of each part's features, in one table, filtered
//! by project, part or feature, each edited in place and written where it
//! lives by its row's ✓ or Enter; and a section that adds a parameter to
//! the project or a part.

use crate::core::equations::{Equations, Filter, Place};
use crate::core::workspace::Workspace;
use crate::ui::form::{self, Banner};
use crate::ui::icon::Icon;
use crate::ui::modes::{allowed, note};
use crate::ui::tiles::parameters::written;
use crate::ui::tiles::properties::told;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone, Typed};
use std::collections::BTreeMap;

/// The table's lines, kept while the rows, the filter and the open
/// uncertainty marks stay the same.
pub type Lines = Kept<(u64, Filter, u64)>;

pub fn equations(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    ws.show_equations();
    let gate = ws.control("param.set");
    let edit = allowed(&gate);
    // Open uncertainty marks on parameters, the project's among them
    // (design 1087).
    let marks = ws.annotations.assumed();
    let at = (ws.parameters.equations_rev, ws.annotations.generation);
    let Some(e) = &mut ws.parameters.equations else {
        ui.spinner();
        return;
    };
    let shown = e.shown();
    panel::strip(ui, None, "Equations", &shown.len().to_string());
    let mut card = None;
    if edit {
        let (asked, show) = told(ui, "the table", &e.changed, e.error.as_ref());
        match asked {
            Some(Banner::Reload) => e.changed.clear(),
            Some(Banner::KeepMine) => e.keep_mine(),
            None => {}
        }
        card = e.error.clone().filter(|_| show);
    }
    panel::section(ui, |ui| filter(ui, e));
    if shown.is_empty() {
        let none = match e.filter {
            Filter::Project => "The project has no parameters yet",
            _ => "No parameters or expressions here",
        };
        panel::section(ui, |ui| ui.weak(none));
    }
    let key = (at.0, e.filter.clone(), at.1);
    kept.keep(key, || shown.iter().map(|i| line(e, *i, &marks)).collect());
    let write = match shown.is_empty() {
        true => None,
        false => table(ui, e, &shown, edit, note(&gate), kept),
    };
    let mut add = false;
    if edit {
        let parts: Vec<String> = ws.model.parts.keys().cloned().collect();
        panel::strip(ui, None, "Add a parameter", "");
        add = new(ui, e, &parts, note(&gate));
    }
    if let Some(i) = write {
        ws.save_equation(i);
    } else if add {
        ws.add_equation();
    }
    if let Some(e) = card {
        ws.open_card(e);
    }
}

fn filter(ui: &mut egui::Ui, e: &mut Equations) {
    ui.horizontal(|ui| {
        let show = ui.label("Show");
        egui::ComboBox::from_id_salt("equations filter")
            .selected_text(e.filter.label())
            .show_ui(ui, |ui| {
                for f in e.filters() {
                    let label = f.label();
                    ui.selectable_value(&mut e.filter, f, label);
                }
            })
            .response
            .labelled_by(show.id);
    });
}

/// Row `i`'s line: where it is, its name, what is written and its value.
fn line(e: &Equations, i: usize, marks: &BTreeMap<String, Vec<String>>) -> Line {
    let row = &e.rows[i];
    let mut l = Line::new([
        Cell::from(row.place.within()),
        Cell::from(row.place.name()),
        Cell::from(row.field.read.as_str()),
        Cell::from(row.value.as_str()),
    ]);
    if !row.reads.is_empty() {
        let reads = format!("{}, reads {}", row.value, row.reads.join(", "));
        l.cells[3].full = Some(reads);
    }
    let marked = match &row.place {
        Place::Parameter { part, name } => {
            marks.get(&crate::core::annotations::param_key(part.as_deref(), name))
        }
        _ => None,
    };
    if let Some(c) = marked {
        l.mark = Some((Tone::Warning, format!("unconfirmed, {}", c.join("; "))));
    }
    if let Some(err) = &row.error {
        l.mark = Some((Tone::Bad, err.clone()));
        l.cells[3] = Cell::from("fails").tone(Tone::Bad);
    }
    l
}

/// The table of the rows `shown`; which row is to be written. Only the
/// rows in view are drawn.
fn table(
    ui: &mut egui::Ui,
    e: &mut Equations,
    shown: &[usize],
    edit: bool,
    note: &str,
    kept: &mut Lines,
) -> Option<usize> {
    // What is typed: few rows of what may be thousands.
    let typed: BTreeMap<usize, Typed> = (shown.iter().enumerate().filter(|_| edit))
        .map(|(k, i)| (k, &e.rows[*i].field))
        .filter(|(_, f)| f.error.is_some() || f.dirty())
        .map(|(k, f)| (k, form::typed(f)))
        .collect();
    let saving = e.saving.is_some();
    let columns = [
        Column::new("In", Kind::Text),
        Column::new("Name", Kind::Name),
        Column::new("Written", written(ui, edit, 0.36)),
        Column::new("Value", Kind::Number),
    ];
    let whole: BTreeMap<usize, String> = (typed.keys())
        .map(|k| (*k, e.rows[shown[*k]].place.whole()))
        .collect();
    let acts = |k: usize, _: usize| {
        (!saving && whole.contains_key(&k))
            .then_some(Icon::CHECK)
            .into()
    };
    let tip = match note {
        "" => "Writes only this row".to_owned(),
        n => format!("Writes only this row\n{n}"),
    };
    let actions = [Action {
        icon: Icon::CHECK,
        name: &|k| format!("Apply {}", whole.get(&k).map_or("", String::as_str)),
        note: &tip,
    }];
    let mut write = None;
    let mut fields = |ui: &mut egui::Ui, k: usize, _: usize| {
        let row = &mut e.rows[shown[k]];
        let t = typed.get(&k).cloned().unwrap_or_default();
        let name = row.place.whole();
        let r = form::cell(ui, &name, &mut row.field, t);
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if enter && row.field.dirty() {
            write = Some(shown[k]);
        }
    };
    let seen = Table::new("equations", &columns)
        .marks(1)
        .typed(&|k| typed.get(&k).cloned().unwrap_or_default())
        .actions(if edit { &actions } else { &[] })
        .acts(&acts)
        .fields(&mut fields)
        .show(ui, kept);
    let words: Vec<(Tone, String)> = (typed.iter())
        .filter_map(|(k, t)| match t {
            Typed::Wrong(why) => Some((Tone::Bad, format!("{}: {why}", whole[k]))),
            _ => None,
        })
        .collect();
    form::words(ui, &words);
    seen.action.map(|(k, _)| shown[k]).or(write)
}

/// The section that adds a parameter: whether to add it.
fn new(ui: &mut egui::Ui, e: &mut Equations, parts: &[String], note: &str) -> bool {
    let ready = e.add_request().is_some() && e.saving.is_none();
    let mut add = false;
    panel::buttons(ui, |ui| {
        let to = ui.label("To");
        let current =
            (e.new_part.clone()).map_or("the project".to_owned(), |p| format!("part {p}"));
        egui::ComboBox::from_id_salt("equations new scope")
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut e.new_part, None, "the project");
                for p in parts {
                    ui.selectable_value(&mut e.new_part, Some(p.clone()), format!("part {p}"));
                }
            })
            .response
            .labelled_by(to.id);
        for (text, hint, said) in [
            (&mut e.new_name, "name", "new equation's name"),
            (&mut e.new_value, "value", "new equation's value"),
        ] {
            let edit = egui::TextEdit::singleline(text)
                .hint_text(hint)
                .desired_width(130.0);
            ui.add(edit)
                .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, said));
        }
        let b = ui.add_enabled(ready, egui::Button::new("Add"));
        b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ready, "Add parameter"));
        let b = if note.is_empty() {
            b
        } else {
            b.on_hover_text(note)
        };
        add = b.clicked();
        if e.saving.is_some() {
            ui.spinner();
        }
    });
    add
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    #[test]
    fn thousands_of_rows_draw_those_in_view_and_keep_what_was_typed() {
        use egui::accesskit::Role;
        let rows: Vec<_> = (0..5000)
            .map(|k| json!({"what": "parameter", "part": "p", "name": format!("w{k}"), "text": "4 mm"}))
            .collect();
        let v = json!({"rows": rows, "revisions": {"project": "r", "parts": {"p": "r"}}});
        let e = Equations::from_list(&v, "mm");
        let mut kept = Lines::default();
        let mut h = Harness::builder()
            .with_size(egui::vec2(650.0, 400.0))
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                move |ui, (e, at): &mut (Equations, f32)| {
                    let shown = e.shown();
                    kept.keep((1, Filter::All, 1), || {
                        shown
                            .iter()
                            .map(|i| line(e, *i, &BTreeMap::new()))
                            .collect()
                    });
                    assert_eq!(kept.built, 1);
                    egui::ScrollArea::vertical()
                        .vertical_scroll_offset(*at)
                        .show(ui, |ui| table(ui, e, &shown, true, "", &mut kept));
                },
                (e, 0.0),
            );
        h.run();
        let drawn =
            |h: &Harness<'_, (Equations, f32)>| h.query_all_by_role(Role::TextInput).count();
        assert!((10..=20).contains(&drawn(&h)), "{}", drawn(&h));
        let first = h.query_all_by_role(Role::TextInput).next().unwrap();
        first.set_text_value_accesskit("5 mm");
        h.run();
        h.get_by_label("Apply p w0");
        h.state_mut().1 = 60_000.0;
        h.run();
        assert!((10..=20).contains(&drawn(&h)), "{}", drawn(&h));
        assert!(h.query_by_label("Apply p w0").is_none());
        h.state_mut().1 = 0.0;
        h.run();
        let first = h.query_all_by_role(Role::TextInput).next().unwrap();
        assert_eq!(first.value().as_deref(), Some("5 mm"));
        assert_eq!(h.state().0.rows[0].field.text, "5 mm");
    }
}
