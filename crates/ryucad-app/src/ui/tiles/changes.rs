//! The Changes tile: what a compare finds in the chosen feature, its part
//! and the parameters, the two sides beside each other.

use crate::core::compare::{Compare, Diff};
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::Icon;
use crate::ui::view::View;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Column, Kept, Kind, Line, Table, Tone};

/// The tables' lines, kept while they say the same: the feature's, its
/// part's, the part's parameters' and the project's.
pub type Lines = [Kept<Vec<Line>>; 4];

/// In a compare, what changed in the feature chosen in the tree since the
/// revision compared with, then in its part's PDM and in the parameters of
/// its part and of the project. A change nothing reads is weak, and said.
pub fn changes(ui: &mut egui::Ui, ws: &Workspace, view: &View, kept: &mut Lines) {
    let Some(c) = &ws.comparing.compare else {
        return;
    };
    let Some(key) = &view.chosen else {
        let what = "Choose a feature in the tree to see what changed in it";
        panel::section(ui, |ui| ui.weak(what));
        return;
    };
    let [feature, part, params, project] = kept;
    let icon = super::feature_icon(ws, &key.0, &key.1);
    let mark = c.features.get(key);
    let change = mark.map_or("", |m| m.change.as_str());
    panel::strip(ui, icon, &key.1, change);
    match mark {
        Some(m) if m.values.is_empty() && m.lines.is_empty() => {
            say(ui, &[format!("{} was {change}", key.1)]);
        }
        Some(m) => {
            table(ui, "feature", c, &m.values, &[], feature);
            say(ui, &m.lines);
        }
        None if !c.loaded => {
            panel::section(ui, |ui| ui.spinner());
        }
        None => say(ui, &[format!("{} is as it was", key.1)]),
    }
    // The part's properties, records and state, beside its features'.
    if let Some(m) = c.pdm.get(&key.0) {
        let title = format!("Part {}", key.0);
        panel::strip(ui, Some(Icon::PACKAGE), &title, &m.marks.join(", "));
        table(ui, "part", c, &m.values, &[], part);
        say(ui, &m.lines);
    }
    let title = format!("Parameters of {}", key.0);
    let lists = [
        ("params", title, c.params.get(&key.0), params),
        (
            "project",
            "Project parameters".to_owned(),
            Some(&c.project_params),
            project,
        ),
    ];
    for (id, title, list, kept) in lists {
        let Some(list) = list.filter(|l| !l.is_empty()) else {
            continue;
        };
        panel::strip(ui, None, &title, &list.len().to_string());
        let values: Vec<Diff> = list.iter().map(|p| p.value.clone()).collect();
        let unused: Vec<bool> = list.iter().map(|p| p.unused).collect();
        table(ui, id, c, &values, &unused, kept);
        let named = list.iter().filter(|p| p.unused);
        let named: Vec<String> = named.map(|p| p.value.what.clone()).collect();
        if !named.is_empty() {
            say(ui, &[format!("Read by nothing: {}", named.join(", "))]);
        }
    }
}

fn say(ui: &mut egui::Ui, lines: &[String]) {
    let words: Vec<_> = lines.iter().map(|l| (Tone::Weak, l.clone())).collect();
    form::words(ui, &words);
}

/// Values that differ, a row each, under the two sides' names; those
/// `weak` says are drawn weak.
fn table(
    ui: &mut egui::Ui,
    id: &str,
    c: &Compare,
    values: &[Diff],
    weak: &[bool],
    kept: &mut Kept<Vec<Line>>,
) {
    if values.is_empty() {
        return;
    }
    let lines = values.iter().enumerate().map(|(k, d)| {
        let mut l = Line::new([d.what.as_str(), &d.from, &d.to]);
        l.greyed = weak.get(k) == Some(&true);
        l
    });
    let lines: Vec<Line> = lines.collect();
    kept.keep(lines.clone(), || lines.clone());
    let [from, to] = c.sides();
    let columns = [
        Column::new("What", Kind::Name),
        Column::new(&from, Kind::Text),
        Column::new(&to, Kind::Text),
    ];
    Table::new(id, &columns).show(ui, kept);
}
