//! The BOM tab, drawn from `ws.bom` (`core::bom`): the BOM of the part
//! the window shows, indented or flat, with the CSV's columns, its
//! findings and each line's problem under it. The part comes first and
//! stays in view while the rest scrolls sideways. Pointing at a line lights
//! its occurrences up; choosing it selects and frames them. In Direct edit
//! an indented line's item number is a field, set (`bom.renumber`) by its
//! ✓ or Enter and put back by Esc. While the window compares, each line
//! that differs has a sign and a colour: new, changed (each cell with its
//! old value) or removed.

use crate::core::bom::{BomTab, Finding, Line, Mark, item_number};
use crate::core::edit::Field;
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::{self, Icon};
use crate::ui::modes::{allowed, note};
use crate::ui::tiles::capital;
use crate::ui::view::View;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{self, Cell, Column, Kept, Kind, Table, Tone, Typed};
use ryucad::live::SelectMode;
use std::collections::{BTreeMap, BTreeSet};

/// A line's name for people and accessibility: `BOM line 1.2: bolt`, or in
/// the flat BOM `BOM line: bolt A`.
pub fn line_name(line: &Line, level: &str) -> String {
    if line.depth == 0 {
        format!("BOM line: {} {}", line.part, line.rev)
    } else if level.is_empty() {
        format!("BOM line: {}", line.part)
    } else {
        format!("BOM line {level}: {}", line.part)
    }
}

/// What the table's lines come from: the BOM's counter, and whether it is
/// flat.
pub type Lines = Kept<(u64, bool)>;

/// A column's heading, from the CSV's name for it.
fn title(column: &str) -> String {
    match column {
        "uom" => "Unit".to_owned(),
        "make_buy" => "Make or buy".to_owned(),
        "mpn" => "MPN".to_owned(),
        c => capital(&c.replace('_', " ")),
    }
}

/// The columns' order in the table: the part, then the rest as the CSV
/// has them.
fn order(columns: &[String]) -> Vec<usize> {
    let part = columns.iter().position(|c| c == "part");
    let rest = (0..columns.len()).filter(|i| Some(*i) != part);
    part.into_iter().chain(rest).collect()
}

/// The lines the table shows: the assembly itself, then its BOM's.
fn rows(t: &BomTab) -> Vec<&Line> {
    let top = t.top.iter().filter(|_| !t.flat);
    top.chain(t.shown()).collect()
}

/// Every line as the table draws it.
fn all_drawn(t: &BomTab, order: &[usize]) -> Vec<table::Line> {
    let mut found: BTreeMap<&str, &Finding> = BTreeMap::new();
    for f in &t.findings {
        found.entry(&f.part).or_insert(f);
    }
    let line = |l: &Line| drawn(t, l, order, found.get(l.part.as_str()).copied());
    rows(t).into_iter().map(line).collect()
}

/// `line` as the table draws it, its cells in `order`, and the first
/// thing found about its part.
fn drawn(t: &BomTab, line: &Line, order: &[usize], warned: Option<&Finding>) -> table::Line {
    let level = t.columns.iter().position(|c| c == "level");
    let level = level.map_or("", |i| line.cells[i].as_str());
    let top = level == "0";
    let tone = match &line.mark {
        Some(Mark::Added) => Tone::New,
        Some(Mark::Removed) => Tone::Removed,
        _ if line.bought => Tone::Weak,
        _ => Tone::Plain,
    };
    let cells = order.iter().map(|&i| {
        let text = line.cells[i].as_str();
        let was = match &line.mark {
            Some(Mark::Changed(old)) => old.get(&i),
            _ => None,
        };
        let mut cell = match was {
            Some(was) => Cell::from(format!("{text} (was {was})")).tone(Tone::Changed),
            None => Cell::from(text).tone(tone),
        };
        // A removed line's number is what it was, not one to set.
        if BomTab::editable(line).is_none() || line.mark == Some(Mark::Removed) {
            cell = cell.fixed();
        }
        if line.bought && cell.full.is_none() && t.columns[i] == "part" {
            cell = cell.full("Inside an assembly bought whole");
        }
        cell
    });
    let mut out = table::Line::new(cells);
    out.said = Some(match top {
        true => format!("BOM line: {}, the assembly itself", line.part),
        false => {
            let mut said = line_name(line, level);
            if let Some(Mark::Changed(old)) = &line.mark {
                for (i, was) in old {
                    let (column, now) = (title(&t.columns[*i]), &line.cells[*i]);
                    said.push_str(&format!(", {column} {now} (was {was})"));
                }
            }
            said
        }
    });
    out.level = line.depth;
    out.strong = top;
    out.mark = match (&line.mark, &line.problem) {
        (Some(Mark::Added), _) => Some((Tone::New, "added since the compared revision".into())),
        (Some(Mark::Removed), _) => {
            Some((Tone::Removed, "removed since the compared revision".into()))
        }
        (Some(Mark::Changed(_)), p) => Some((Tone::Changed, p.clone().unwrap_or_default())),
        (None, Some(p)) => Some((Tone::Bad, p.clone())),
        (None, None) => warned.map(|f| (finding_tone(f), f.message.clone())),
    };
    out.struck = line.mark == Some(Mark::Removed);
    out
}

fn finding_tone(f: &Finding) -> Tone {
    match f.error {
        true => Tone::Bad,
        false => Tone::Warning,
    }
}

/// The BOM tab.
pub fn tab(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Lines) {
    let gate = ws.control("bom.renumber");
    let edit = allowed(&gate);
    let root = ws.pdm.bom.root.clone();
    let name = root.as_deref().unwrap_or("");
    panel::strip(ui, Some(Icon::ASSEMBLY), "BOM", name);
    if let Some(r) = head(ui, ws) {
        ws.open_part(Some(r), None);
        return;
    }
    let t = &mut ws.pdm.bom;
    if !t.columns.is_empty() && root.is_some() {
        let columns = order(&t.columns);
        let key = (t.rev, t.flat);
        kept.keep(key, || all_drawn(t, &columns));
        let asked = lines(ui, t, &columns, edit, note(&gate), kept);
        let rev = t.rev;
        // From here the lines are the last frame's: read before a write.
        let at = |ws: &Workspace, k: usize| rows(&ws.pdm.bom)[k].clone();
        if let Some(k) = asked.pointed {
            let l = rows(&ws.pdm.bom)[k];
            let row = format!("{k} {}", l.part);
            (ws.hover).point(&ws.model, "bom", row, rev, || l.occurrences.clone());
        }
        let picked = asked.picked.map(|k| at(ws, k));
        if let Some(k) = asked.back {
            let l = at(ws, k);
            ws.pdm.bom.put_back(&l);
        } else if let Some(k) = asked.set {
            let l = at(ws, k);
            // What is typed for it, the last typed or not.
            ws.pdm.bom.edit(&l);
            ws.save_item();
        }
        if let Some(l) = picked.filter(|l| l.mark != Some(Mark::Removed)) {
            choose(ws, view, l.occurrences);
        }
    }
    foot(ui, ws);
}

/// Under the strip: Flat, Export CSV… and what the compare counts; the
/// assembly to show, if one was chosen of several.
fn head(ui: &mut egui::Ui, ws: &mut Workspace) -> Option<String> {
    let mut flat = ws.pdm.bom.flat;
    let mut focus = None;
    panel::buttons(ui, |ui| {
        ui.checkbox(&mut flat, "Flat")
            .on_hover_text("Every part bought or made at the bottom, with its total");
        let any = ws.pdm.bom.root.is_some();
        if ui
            .add_enabled(any, egui::Button::new("Export CSV…"))
            .on_hover_text("Write this BOM as CSV, as `ryucad bom --out` does")
            .clicked()
        {
            ws.open_bom_export();
        }
        if ws.pdm.bom.saving {
            ui.spinner();
        }
        let Some(c) = &ws.comparing.compare else {
            return;
        };
        match (ws.pdm.bom.summary(), &ws.pdm.bom.diff_error) {
            (Some(s), _) => ui.weak(format!("Compared with {}: {s}", c.named())),
            (None, Some(e)) => ui.colored_label(
                ui.visuals().error_fg_color,
                format!("No BOM at {}: {}", c.named(), e.message),
            ),
            (None, None) => ui.spinner(),
        };
    });
    if flat != ws.pdm.bom.flat {
        ws.set_bom_flat(flat);
    }
    let t = &mut ws.pdm.bom;
    if !t.roots.is_empty() {
        panel::section(ui, |ui| {
            ui.label("The project has several root assemblies: show one for its BOM.");
            ui.horizontal_wrapped(|ui| {
                for r in &t.roots {
                    if ui.button(format!("Show {r}")).clicked() {
                        focus = Some(r.clone());
                    }
                }
            });
        });
    } else if let Some(e) = &t.error {
        form::words(ui, &[(Tone::Bad, e.message.clone())]);
    } else if t.root.is_none() {
        panel::section(ui, |ui| ui.spinner());
    }
    if let Some(c) = t.changed.clone() {
        panel::section(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(ui.visuals().warn_fg_color, c);
                if ui.button("OK").clicked() {
                    t.changed = None;
                }
            });
        });
    }
    focus
}

/// What was done to the table's lines, each by its place.
#[derive(Default)]
struct Asked {
    pointed: Option<usize>,
    picked: Option<usize>,
    /// Its number is to be set, or put back.
    set: Option<usize>,
    back: Option<usize>,
}

/// The table: item numbers are fields where they can be set.
fn lines(
    ui: &mut egui::Ui,
    t: &mut BomTab,
    order: &[usize],
    edit: bool,
    note: &str,
    kept: &mut Lines,
) -> Asked {
    // Copies of the few lines something is typed for.
    let typed: BTreeMap<usize, (String, Typed)> = (rows(t).iter().enumerate())
        .filter(|_| edit && (t.editing.is_some() || !t.typed.is_empty()))
        .filter_map(|(k, l)| Some((k, t.typed_for(l).filter(|e| e.dirty())?)))
        .map(|(k, e)| {
            let how = item_number(&e.text).map_or_else(Typed::Wrong, |_| Typed::Changed);
            (k, (item_name(&e.part, &e.parent), how))
        })
        .collect();
    let chosen = (t.chosen.as_ref()).and_then(|c| {
        rows(t)
            .iter()
            .position(|l| !c.is_empty() && l.occurrences == *c)
    });
    // A changed number says what it was beside its field.
    let item = order.iter().position(|i| t.columns[*i] == "item");
    let was = item.is_some_and(|c| {
        (kept.lines().iter()).any(|l| l.cells[c].tone == Tone::Changed && !l.cells[c].fixed)
    });
    let titles: Vec<String> = order.iter().map(|i| title(&t.columns[*i])).collect();
    let columns: Vec<Column> = (order.iter().zip(&titles))
        .map(|(i, title)| {
            let kind = match t.columns[*i].as_str() {
                "item" if edit && !t.flat => Kind::Field(if was { 140.0 } else { 78.0 }),
                "quantity" => Kind::Number,
                // Takes the room left.
                "description" => Kind::Name,
                _ => Kind::Text,
            };
            Column::new(title, kind)
        })
        .collect();
    let (saving, comparing) = (t.saving, t.diff.is_some());
    let state = |k: usize| typed.get(&k).map(|(_, t)| t.clone()).unwrap_or_default();
    let mut asked = Asked::default();
    let tip = match note {
        "" => "Writes only this number".to_owned(),
        n => format!("Writes only this number\n{n}"),
    };
    // What a field's typing changes, put in once the lines aren't read.
    let mut text: Option<(usize, String)> = None;
    let data = &*t;
    let all = rows(data);
    let mut fields = |ui: &mut egui::Ui, k: usize, c: usize| {
        let l = all[k];
        let parent = BomTab::editable(l).unwrap_or("");
        let now = l.item.map(|n| n.to_string()).unwrap_or_default();
        let mut f = Field::new("item", now);
        if let Some(e) = data.typed_for(l) {
            f.text.clone_from(&e.text);
        }
        ui.horizontal(|ui| {
            let r = ui
                .allocate_ui(egui::vec2(52.0, ui.available_height()), |ui| {
                    form::cell(ui, &item_name(&l.part, parent), &mut f, state(k))
                })
                .inner;
            if r.changed() {
                text = Some((k, f.text.clone()));
            }
            // Beside its field, not at the row's end, which may be out of
            // view to the right.
            let ready = !saving && state(k) == Typed::Changed;
            let name = format!("Set {}", item_name(&l.part, parent));
            let on = (ready)
                .then(|| icon::button(ui, Icon::CHECK, 14.0, &name, &tip, false, Ok(())).clicked());
            if on == Some(true) {
                asked.set = Some(k);
            }
            if r.lost_focus() {
                let pressed = |key| ui.input(|i| i.key_pressed(key));
                if pressed(egui::Key::Enter) && state(k) == Typed::Changed {
                    asked.set = Some(k);
                } else if pressed(egui::Key::Escape) {
                    asked.back = Some(k);
                }
            }
            if let Some(Mark::Changed(old)) = &l.mark
                && let Some(old) = old.get(&order[c])
            {
                ui.colored_label(ui.visuals().warn_fg_color, format!("(was {old})"));
            }
        });
    };
    let mut table = Table::new("bom", &columns)
        .readable()
        .pick(chosen)
        .fields(&mut fields);
    if edit && !t.flat {
        table = table.typed(&state);
    }
    if comparing {
        table = table.signs();
    }
    let seen = table.show(ui, kept);
    asked.pointed = seen.pointed;
    asked.picked = seen.picked;
    if let Some((k, text)) = text {
        let l = rows(t)[k].clone();
        t.type_item(&l, text);
    }
    let words: Vec<(Tone, String)> = (typed.values())
        .filter_map(|(name, t)| match t {
            Typed::Wrong(why) => Some((Tone::Bad, format!("{name}: {why}"))),
            _ => None,
        })
        .collect();
    form::words(ui, &words);
    asked
}

fn item_name(part: &str, parent: &str) -> String {
    format!("Item of {part} in {parent}")
}

/// Under the table: a refused number, each line that can't be read, and
/// what the BOM's checks found.
fn foot(ui: &mut egui::Ui, ws: &Workspace) {
    form::words(ui, &said(&ws.pdm.bom));
}

/// At most so many lines are written under the table; the sign of a line
/// says its own.
const SAID: usize = 20;

fn said(t: &BomTab) -> Vec<(Tone, String)> {
    let mut parts = BTreeSet::new();
    let problems = (t.top.iter().filter(|_| !t.flat).chain(t.shown()))
        .filter_map(|l| Some((l.part.as_str(), l.problem.as_deref()?)))
        .filter(|p| parts.insert(*p))
        .map(|(part, p)| (Tone::Bad, format!("{part}: {p}")));
    let found = (t.findings.iter()).map(|f| (finding_tone(f), f.message.clone()));
    let refused = t.edit_error.iter().map(|e| (Tone::Bad, e.clone()));
    let mut all = refused.chain(problems).chain(found);
    let mut words: Vec<(Tone, String)> = all.by_ref().take(SAID).collect();
    let more = all.count();
    if more > 0 {
        let more = format!("and {more} more: each line's sign says its own");
        words.push((Tone::Weak, more));
    }
    words
}

/// Export CSV…, while `ws.bom_export` is open: where to write the BOM as
/// the tab shows it, indented or flat.
pub fn export(
    ctx: &egui::Context,
    ws: &mut Workspace,
    browse: &mut Option<crate::ui::step::Browse>,
    view: egui::Rect,
) {
    let root = ws.pdm.bom.root.clone().unwrap_or_default();
    let Some(e) = &mut ws.pdm.bom_export else {
        return;
    };
    let (mut open, mut go) = (true, false);
    crate::ui::dialogs::window("Export BOM as CSV", view)
        .open(&mut open)
        .default_width(420.0)
        .show(ctx, |ui| {
            let shape = if e.flat { "flat" } else { "indented" };
            ui.label(format!(
                "The {shape} BOM of {root}, as the working files have it"
            ));
            let how = crate::ui::step::Browse::SaveCsv;
            let entered = crate::ui::step::file_row(ui, "Save as", &mut e.path, browse, how);
            let typed = !e.path.trim().is_empty();
            go = ui
                .add_enabled(
                    typed && !e.waiting,
                    ryu_app::buttons::main(typed && !e.waiting, "Export"),
                )
                .clicked()
                || (entered && typed && !e.waiting);
            if e.waiting {
                ui.spinner();
            }
            if let Some(err) = &e.error {
                ui.colored_label(ui.visuals().error_fg_color, &err.message);
            }
            if let Some((path, n)) = &e.done {
                ui.label(format!("Wrote {n} bytes to {path}"));
            }
        });
    if go {
        ws.run_bom_export();
    }
    if !open {
        ws.pdm.bom_export = None;
    }
}

/// Chooses a line: its occurrences become this window's selection, and
/// the view frames them.
fn choose(ws: &mut Workspace, view: &mut View, occurrences: Vec<String>) {
    ws.pdm.bom.chosen = Some(occurrences.clone());
    ws.select(occurrences.clone(), SelectMode::Replace);
    view.fit_entities(ws, &occurrences);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::bom::tests::{COLUMNS, answer};
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};
    use serde_json::json;

    fn harness(t: BomTab, width: f32) -> Harness<'static, BomTab> {
        let mut kept = Lines::default();
        Harness::builder()
            .with_size(egui::vec2(width, 300.0))
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                move |ui, t: &mut BomTab| {
                    let columns = order(&t.columns);
                    kept.keep((t.rev, t.flat), || all_drawn(t, &columns));
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        let asked = lines(ui, t, &columns, true, "", &mut kept);
                        if let Some(k) = asked.back {
                            let l = rows(t)[k].clone();
                            t.put_back(&l);
                        }
                    });
                },
                t,
            )
    }

    #[test]
    fn the_part_comes_first_and_the_rest_as_the_csv_has_them() {
        let columns: Vec<String> = COLUMNS.iter().map(|c| c.to_string()).collect();
        let titles: Vec<String> = order(&columns)
            .iter()
            .map(|i| title(&columns[*i]))
            .collect();
        assert_eq!(
            titles,
            [
                "Part",
                "Level",
                "Item",
                "Number",
                "Name",
                "Revision",
                "Quantity",
                "Unit",
                "Make or buy",
                "Material",
                "Description",
                "Finish"
            ]
        );
    }

    #[test]
    fn a_narrow_bom_scrolls_sideways_and_its_parts_stay() {
        let mut t = BomTab::default();
        t.take(&answer());
        let mut h = harness(t, 320.0);
        h.run();
        let part = h.get_by_label("BOM line 1: p").rect();
        let field = h.get_by_label("Item of p in asm").rect();
        assert!(part.right() <= 320.5, "{part:?}");
        h.event(egui::Event::PointerMoved(part.center()));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(-60.0, 0.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::default(),
        });
        h.run();
        assert_eq!(h.get_by_label("BOM line 1: p").rect(), part);
        let now = h.get_by_label("Item of p in asm").rect();
        assert!(now.left() < field.left() - 30.0, "{field:?} {now:?}");
    }

    #[test]
    fn numbers_are_typed_in_many_rows_and_only_those_in_view_are_drawn() {
        let rows: Vec<_> = (1..=5000)
            .map(|k| {
                json!({"part": format!("p{k}"), "rev": "working", "item": k,
                       "instances": [format!("i{k}")], "properties": {},
                       "quantity": {"count": 1, "uom": "each"}, "uom": "each"})
            })
            .collect();
        let mut t = BomTab::default();
        t.take(&json!({"root": "asm", "columns": COLUMNS, "findings": [],
            "tree": {"part": "asm", "rev": "working", "children": rows}}));
        let mut h = harness(t, 900.0);
        h.run();
        let fields = |h: &Harness<'_, BomTab>| {
            h.query_all_by_role(egui::accesskit::Role::TextInput)
                .count()
        };
        assert!((5..=20).contains(&fields(&h)), "{}", fields(&h));
        for (k, n) in [(1, "7001"), (2, "7002")] {
            h.get_by_label(&format!("Item of p{k} in asm"))
                .set_text_value_accesskit(n);
            h.run();
        }
        for k in [1, 2] {
            h.get_by_label(&format!("Set Item of p{k} in asm"));
            let name = format!("Item of p{k} in asm");
            let f = h.get_by_label(&name);
            assert_eq!(f.accesskit_node().value(), Some(format!("700{k}")));
        }
    }

    #[test]
    fn many_findings_are_counted_not_all_written_out() {
        let finding = |k: usize| Finding {
            part: format!("p{k}"),
            error: false,
            message: format!("p{k} has no part number"),
        };
        let mut t = BomTab {
            findings: (0..SAID).map(finding).collect(),
            ..BomTab::default()
        };
        assert_eq!(said(&t).len(), SAID);
        t.findings = (0..1_000).map(finding).collect();
        let words = said(&t);
        assert_eq!(words.len(), SAID + 1);
        assert_eq!(words[0].1, "p0 has no part number");
        assert!(words[SAID].1.starts_with("and 980 more"));
    }
}
