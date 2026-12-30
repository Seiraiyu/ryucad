//! The Explode tile (`explode.edit`): the shown assembly's exploded
//! views, one chosen to show, a slider playing it from assembled to
//! exploded, its steps (each can be taken out, and lights up what it
//! moves), and a new step made by dragging the selected occurrences along
//! an axis in the viewport.

use crate::core::explode::Entry;
use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::modes::{allowed, note};
use eframe::egui;
use ryu_app::buttons;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Ends, Item, Pairs};

/// The steps' lines, kept under what they are made from: the listing's
/// counter, the explode and the unit.
pub type Steps = Kept<(u64, String, &'static str)>;

/// Draws the tile.
pub fn explode(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Steps) {
    let Some(part) = ws
        .assembly
        .explodes
        .part
        .clone()
        .or_else(|| ws.shown_assembly())
    else {
        let how = "Show an assembly to explode it (View > Show).";
        panel::empty(ui, Icon::EXPLODE, "No assembly shown", how, None, |_| {});
        return;
    };
    if ws.assembly.explodes.part.as_deref() != Some(part.as_str()) {
        ws.assembly.explodes.part = Some(part.clone());
        ws.read_explodes();
    }
    let gate = ws.control("explode.save");
    let edits = allowed(&gate);
    let shown = ws
        .assembly
        .explodes
        .current(&part)
        .map(|(e, f)| (e.id.clone(), f));
    panel::strip(ui, None, "Exploded views", &part);
    let list = &ws.assembly.explodes.list;
    let chosen = panel::section(ui, |ui| {
        if list.is_empty() {
            ui.weak(if edits {
                "None yet: select occurrences and add a step."
            } else {
                "None yet: Direct edit or an agent adds one."
            });
        }
        let on = |e: &Entry| shown.as_ref().is_some_and(|(id, _)| *id == e.id);
        panel::choice(
            ui,
            list.iter().map(|e| Item {
                name: &e.id,
                on: on(e),
                refused: e.error.as_deref(),
            }),
        )
        .map(|k| list[k].id.clone())
    });
    if let Some(id) = chosen {
        ws.show_explode(Some(&id), Some(1.0), false);
    }
    if let Some((id, f)) = &shown {
        position(ui, ws, *f);
        steps(ui, ws, &part, id, kept);
    }
    add(ui, ws, &part);
}

/// How far through it is, and Collapse.
fn position(ui: &mut egui::Ui, ws: &mut Workspace, mut f: f64) {
    panel::strip(ui, None, "Position", "");
    panel::section(ui, |ui| {
        let value = format!("{:.0}%", f * 100.0);
        let ends = Ends {
            from: "Assembled",
            to: "Exploded",
            value: &value,
            spoken: "explode fraction",
            marks: &[],
        };
        let r = panel::slider(ui, &mut f, ends);
        if r.changed() {
            ws.slide_explode(f);
        }
        // Written when let go, or at once when typed.
        if r.drag_stopped() || (r.changed() && !r.dragged()) {
            ws.show_explode(None, Some(f), false);
        }
        if ui
            .button("Collapse")
            .on_hover_text("Show it assembled, no explode")
            .clicked()
        {
            ws.show_explode(None, None, true);
        }
    });
}

/// The shown explode's steps.
fn steps(ui: &mut egui::Ui, ws: &mut Workspace, part: &str, id: &str, kept: &mut Steps) {
    let unit = ws.unit();
    let x = &ws.assembly.explodes;
    let Some(at) = x.list.iter().position(|e| e.id == id) else {
        return;
    };
    let entry = &x.list[at];
    let count = entry.resolved.len();
    let rev = x.rev;
    kept.keep((rev, id.to_owned(), unit.as_str()), || {
        lines(entry, unit.factor())
    });
    // What no one step is at fault for.
    let others: Vec<String> = (entry.warnings.iter())
        .filter(|w| w.step.is_none_or(|k| k >= count))
        .map(|w| w.message.clone())
        .collect();
    panel::strip(ui, None, "Steps", &count.to_string());
    let by = format!("By ({})", unit.as_str());
    let columns = [
        Column::new("#", Kind::Number),
        Column::new("Moves", Kind::Name),
        Column::new("Parts", Kind::Number),
        Column::new(&by, Kind::Number),
    ];
    let gate = ws.control("explode.save");
    let remove = [Action {
        icon: Icon::X,
        name: &|k| format!("Remove step {}", k + 1),
        note: note(&gate),
    }];
    let actions: &[Action] = if allowed(&gate) { &remove } else { &[] };
    let seen = Table::new("steps", &columns)
        .actions(actions)
        .show(ui, kept);
    if !others.is_empty() {
        panel::section(ui, |ui| {
            for w in &others {
                ui.colored_label(ui.visuals().warn_fg_color, w);
            }
        });
    }
    if let Some(k) = seen.pointed {
        let entry = &ws.assembly.explodes.list[at];
        let moved = entry.resolved.get(k).map(|s| s.occurrences.as_slice());
        let refs = || {
            (moved.unwrap_or_default().iter())
                .map(|o| format!("{part}/{o}"))
                .collect()
        };
        (ws.hover).point(&ws.model, "explode", format!("{id}/{k}"), rev, refs);
    }
    if let Some((k, _)) = seen.action {
        ws.remove_step(k);
    }
}

/// A new step out of the selection, or a new explode's first.
fn add(ui: &mut egui::Ui, ws: &mut Workspace, part: &str) {
    if let Some(a) = &ws.assembly.explodes.adding {
        let names: Vec<&str> = a.instances.iter().map(String::as_str).collect();
        let what = crate::core::short::names(&names);
        panel::buttons(ui, |ui| {
            ui.label(format!("Moving {what}: drag an arrow in the viewport."));
            if ui.button("Cancel step").clicked() {
                ws.assembly.explodes.adding = None;
                ws.sync_explode();
            }
        });
        return;
    }
    let gate = ws.control("explode.save");
    if !allowed(&gate) {
        return;
    }
    let new = ws.assembly.explodes.current(part).is_none();
    if new {
        panel::strip(ui, None, "New exploded view", "");
        panel::section(ui, |ui| {
            Pairs::new(ui).field(ui, "Name", false, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut ws.assembly.explodes.name)
                        .desired_width(f32::INFINITY),
                );
                r.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "new explode's name")
                });
                r
            });
        });
    }
    let named = !new || !ws.assembly.explodes.name.is_empty();
    let selected = ws.myself().is_some_and(|m| {
        (m.selection.iter()).any(|r| ws.model.occurrence_path(r).is_some_and(|(a, _)| a == part))
    });
    let lacks = match (selected, named) {
        (false, _) => Some("Select occurrences of the assembly first."),
        (_, false) => Some("Name the new explode first."),
        _ => None,
    };
    panel::buttons(ui, |ui| {
        let b = buttons::main(lacks.is_none(), "Add step from selection");
        let r = ui.add_enabled(lacks.is_none(), b);
        let r = match lacks {
            Some(why) => r.on_disabled_hover_text(why),
            None => {
                let what = "Drag the selection along an axis; let go to add the step";
                r.on_hover_text([what, note(&gate)].join("\n").trim_end())
            }
        };
        if r.clicked() {
            ws.start_step();
        }
    });
}

/// An explode's steps as its table's lines.
fn lines(e: &Entry, factor: f64) -> Vec<Line> {
    let written = |k: usize| e.steps.get(k).unwrap_or(&serde_json::Value::Null);
    (e.resolved.iter().enumerate())
        .map(|(k, s)| {
            let step = written(k);
            let names = texts(&step["instances"]);
            let mut l = Line::new([
                Cell::from((k + 1).to_string()).tone(Tone::Weak),
                Cell::from(crate::core::short::names(&names)).full(names.join(", ")),
                Cell::from(s.occurrences.len().to_string()),
                Cell::from(crate::core::short::step(s, factor)).full(how(step)),
            ]);
            let why: Vec<&str> = (e.warnings.iter())
                .filter(|w| w.step == Some(k))
                .map(|w| w.message.as_str())
                .collect();
            if !why.is_empty() {
                l.mark = Some((Tone::Warning, why.join("\n")));
            }
            l
        })
        .collect()
}

fn texts(v: &serde_json::Value) -> Vec<&str> {
    let list = v.as_array().into_iter().flatten();
    list.filter_map(|x| x.as_str()).collect()
}

/// How a step moves, as its file writes it.
fn how(step: &serde_json::Value) -> String {
    let mut out = Vec::new();
    if let Some(t) = step.get("translate") {
        out.push(format!("by ({})", texts(t).join(", ")));
    }
    if let Some(r) = step.get("rotate") {
        out.push(format!(
            "turned {} about {}",
            r["angle"].as_str().unwrap_or_default(),
            r["axis"]
        ));
    }
    out.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::explode::Explodes;
    use serde_json::json;

    #[test]
    fn steps_read_as_what_moves_and_how() {
        assert_eq!(
            how(&json!({"instances": ["p1"], "translate": ["0 mm", "0 mm", "40 mm"]})),
            "by (0 mm, 0 mm, 40 mm)"
        );
        assert_eq!(
            how(&json!({"instances": ["base"],
                        "rotate": {"axis": [0, 0, 1], "angle": "90 deg"}})),
            "turned 90 deg about [0,0,1]"
        );
    }

    #[test]
    fn a_step_s_line_is_short_and_a_name_that_is_gone_marks_its_own() {
        let mut x = Explodes::default();
        x.listed(
            "rig",
            &json!({"explodes": [{"explode": "apart",
                "steps": [
                    {"instances": ["br1", "br2", "br3"], "translate": ["0 mm", "0 mm", "45 mm"]},
                    {"instances": ["gone", "lid"], "translate": ["0 mm", "-120 mm", "0 mm"]}],
                "resolved": [
                    {"occurrences": ["br1", "br2", "br3/a", "br3/b"],
                     "translate_m": [0.0, 0.0, 0.045], "centre_m": [0.0, 0.0, 0.0]},
                    {"occurrences": ["lid"],
                     "translate_m": [0.0, -0.12, 0.0], "centre_m": [0.0, 0.0, 0.0]}],
                "warnings": [{"message": "step 2 names gone", "pointer": "/steps/1/instances/0"}]
            }]}),
        );
        let l = lines(&x.list[0], 0.001);
        let text = |k: usize| {
            l[k].cells
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(text(0), ["1", "br1–br3", "4", "Z +45"]);
        assert_eq!(text(1), ["2", "gone, lid", "1", "Y −120"]);
        assert_eq!(l[0].cells[1].full.as_deref(), Some("br1, br2, br3"));
        assert_eq!(
            l[0].cells[3].full.as_deref(),
            Some("by (0 mm, 0 mm, 45 mm)")
        );
        assert_eq!(l[0].mark, None);
        assert_eq!(l[1].mark, Some((Tone::Warning, "step 2 names gone".into())));
    }
}
