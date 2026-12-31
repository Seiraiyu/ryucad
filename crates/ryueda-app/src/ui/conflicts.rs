//! The Conflicts tile (designs 688 and 1835, phase 7): a merge in
//! progress, a heading an item with its sides in a table and its answers
//! under it, a layout's areas settled together, and what finishes the
//! merge. Only the items in view are drawn (#2610).

use crate::core::merge::{Action as Answer, Batch, Group, Merge, Pick, Row, groups, rows};
use crate::core::window::Window;
use crate::ui::canvas::code_word;
use crate::ui::rows::Heights;
use eframe::egui;
use ryu_app::buttons;
use ryu_app::icon::{self, Icon, glyphs::Glyph};
use ryu_app::panel;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone, Typed};
use std::collections::BTreeMap;

/// What the tile keeps between frames.
#[derive(Default)]
pub struct Items {
    /// The merge's counter these were read at.
    at: Option<u64>,
    singles: Vec<Row>,
    groups: Vec<Group>,
    finish: Finish,
    /// The areas' tables, a block each.
    tables: Vec<Kept<u64>>,
    heights: Heights,
    /// What each layout area takes when its block's Apply is pressed.
    picks: BTreeMap<String, Pick>,
    /// The area whose words and sides are under its block's table.
    area: BTreeMap<String, usize>,
}

/// What is left once everything is settled, as lists.
#[derive(Default)]
struct Finish {
    lists: Vec<(&'static str, bool, Vec<String>)>,
    tables: Vec<Kept<u64>>,
    /// The `git add` that stages it all, if anything waits for one.
    add: Option<String>,
}

impl Finish {
    fn of(m: &Merge) -> Finish {
        let line = |v: &serde_json::Value| {
            let message = v["message"].as_str().or(v["line"].as_str());
            message.map_or_else(|| v.to_string(), str::to_owned)
        };
        let all = |v: &serde_json::Value| -> Vec<String> {
            v.as_array().into_iter().flatten().map(line).collect()
        };
        let own = |v: Vec<&str>| -> Vec<String> { v.into_iter().map(str::to_owned).collect() };
        let (settled, untracked) = (own(m.settled()), own(m.untracked()));
        let staged: Vec<&str> = (settled.iter().chain(&untracked))
            .map(String::as_str)
            .collect();
        let add = (!staged.is_empty()).then(|| format!("git add {}", staged.join(" ")));
        let mut lists = vec![
            ("Waiting for git add", true, settled),
            ("New files Git doesn't hold", true, untracked),
            // Grouped by code (ryueda 22.A): one line a code.
            (
                "Failing on a side already",
                false,
                all(&m.status["already_failing"]["by_code"]),
            ),
            ("Warnings", false, all(&m.status["warnings"])),
        ];
        lists.retain(|(_, _, l)| !l.is_empty());
        Finish {
            tables: lists.iter().map(|_| Kept::default()).collect(),
            lists,
            add,
        }
    }
}

/// What was pressed in one frame.
#[derive(Default)]
struct Pressed {
    send: Option<Batch>,
    /// An item to show, on one side or as it now is.
    show: Option<(Row, Option<&'static str>)>,
    copy: Option<String>,
}

const SIDES: [(&str, &str, &str); 2] = [
    ("ours", "Ours", "Show ours"),
    ("theirs", "Theirs", "Show theirs"),
];
const READ_ONLY: &str = "The sheet or board as that side's commit draws it, read only";

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Items, copy: &mut Option<String>) {
    let stamp = w.merge.stamp();
    let Some(m) = w.merge.as_ref() else {
        panel::empty(
            ui,
            Icon::GIT_MERGE,
            "No merge in progress",
            "What a merge can't settle by itself is settled here.",
            None,
            |_| {},
        );
        return;
    };
    if kept.at != Some(stamp) {
        kept.at = Some(stamp);
        (kept.singles, kept.groups) = groups(rows(&m.status));
        kept.finish = Finish::of(m);
    }
    let busy = w.resolve_busy();
    let mut step = m.step().to_owned();
    if let Some(first) = step.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    let icon = Some(Icon::GIT_MERGE);
    panel::strip(ui, icon, &format!("{step} in progress"), &m.summary());
    if let Some(e) = &m.error {
        let why = format!(
            "Can't tell what is left: {} ({})",
            e.message,
            code_word(e.code)
        );
        panel::words(ui, &[(Tone::Bad, why)]);
    }
    if w.unloaded {
        let why = "ryueda.json holds this merge's record, so the project doesn't open: settle it here (written, not logged, as the CLI does), and the sheet opens.";
        panel::words(ui, &[(Tone::Weak, why.into())]);
    }
    let mut undo = false;
    if busy || w.last_resolve().is_some() {
        panel::buttons(ui, |ui| {
            if let Some(e) = w.last_resolve() {
                undo = ui
                    .button(format!("Undo: {}", e.text))
                    .on_hover_text("Undo the last resolve, as Activity's Undo does")
                    .clicked();
            }
            if busy {
                ui.spinner();
            }
        });
    }
    let mut pressed = Pressed::default();
    let blocks = kept.groups.len();
    let n = blocks + kept.singles.len() + 1;
    kept.tables.resize_with(blocks, Kept::default);
    kept.heights.show(ui, n, |ui, k| {
        if let Some(g) = kept.groups.get(k) {
            ui.push_id(("areas", &g.block), |ui| {
                let open = kept.area.entry(g.block.clone()).or_default();
                let table = &mut kept.tables[k];
                areas(
                    ui,
                    g,
                    m,
                    busy,
                    (stamp, table),
                    (&mut kept.picks, open),
                    &mut pressed,
                );
            });
        } else if let Some(r) = kept.singles.get(k - blocks) {
            ui.push_id(&r.id, |ui| single(ui, r, m, busy, &mut pressed));
        } else {
            finish(ui, stamp, &mut kept.finish, &mut pressed);
        }
    });
    if pressed.copy.is_some() {
        *copy = pressed.copy;
    }
    if undo {
        w.undo();
    }
    if let Some(b) = pressed.send {
        w.resolve(b);
    }
    match pressed.show {
        Some((r, None)) => w.show_conflict(&r),
        Some((r, Some(side))) => w.show_side(&r, side),
        None => {}
    }
}

fn refusal(e: &ryu_doc::error::Error) -> String {
    format!("Refused ({}): {}", code_word(e.code), e.message)
}

fn show_button(ui: &mut egui::Ui, r: &Row, pressed: &mut Pressed) {
    if ui
        .add_enabled(r.showable(), egui::Button::new("Show"))
        .on_disabled_hover_text("nothing to show")
        .clicked()
    {
        pressed.show = Some((r.clone(), None));
    }
}

/// A block's layout areas: a table with what each takes, and one Apply.
fn areas(
    ui: &mut egui::Ui,
    g: &Group,
    m: &Merge,
    busy: bool,
    (stamp, table): (u64, &mut Kept<u64>),
    (picks, open): (&mut BTreeMap<String, Pick>, &mut usize),
    pressed: &mut Pressed,
) {
    let icon = Some(Icon::Glyph(Glyph::SchematicSheet));
    let count = match g.areas.len() {
        1 => "1 area".to_owned(),
        n => format!("{n} areas, settled together"),
    };
    panel::strip(ui, icon, &format!("Layout of {}", g.block), &count);
    table.keep(stamp, || {
        (g.areas.iter())
            .map(|a| Line::new([a.message.as_str(), ""]))
            .collect()
    });
    let columns = [
        Column::new("Area", Kind::Name),
        Column::new("Settle it by", Kind::Field(100.0)),
    ];
    let actions = [Action {
        icon: Icon::EYE,
        name: &|_| "Show".into(),
        note: "",
    }];
    let acts = |k: usize, _: usize| match g.areas[k].showable() {
        true => Act::Do(Icon::EYE),
        false => Act::Not(Icon::EYE, "nothing to show".into()),
    };
    let typed = |k: usize| {
        (m.refused_for(&g.areas[k].id)).map_or(Typed::Same, |e| Typed::Wrong(refusal(e)))
    };
    let mut settle = |ui: &mut egui::Ui, k: usize, _: usize| {
        let pick = picks.entry(g.areas[k].id.clone()).or_default();
        let name = |p: Pick| match p {
            Pick::Relayout => "Relay out",
            Pick::Ours => "Ours",
            Pick::Theirs => "Theirs",
        };
        let r = egui::ComboBox::from_id_salt(("settle", k))
            .width(ui.available_width())
            .selected_text(name(*pick))
            .show_ui(ui, |ui| {
                for p in [Pick::Relayout, Pick::Ours, Pick::Theirs] {
                    ui.selectable_value(pick, p, name(p));
                }
            })
            .response;
        let said = format!("Settle by: {}", name(*pick));
        r.accessible_name(said);
    };
    let at = (*open).min(g.areas.len() - 1);
    let seen = Table::new("areas", &columns)
        .pick(Some(at))
        .actions(&actions)
        .acts(&acts)
        .typed(&typed)
        .fields(&mut settle)
        .show(ui, table);
    if let Some((k, _)) = seen.action {
        pressed.show = Some((g.areas[k].clone(), None));
    }
    if let Some(k) = seen.action.map(|(k, _)| k).or(seen.picked) {
        *open = k;
    }
    // The picked area in full, and its two sides.
    let a = &g.areas[at];
    let mut words = vec![(Tone::Plain, a.message.clone())];
    words.extend(m.refused_for(&a.id).map(|e| (Tone::Bad, refusal(e))));
    panel::words(ui, &words);
    panel::buttons(ui, |ui| {
        for (side, _, label) in SIDES {
            if ui.button(label).on_hover_text(READ_ONLY).clicked() {
                pressed.show = Some((a.clone(), Some(side)));
            }
        }
    });
    panel::buttons(ui, |ui| {
        let all = buttons::main(!busy, "Relay out every area (recommended)");
        if ui
            .add_enabled(!busy, all)
            .on_hover_text("Laying an area out again keeps both sides' parts")
            .clicked()
        {
            pressed.send = Some(Batch::relayout_all(g));
        }
        if ui.add_enabled(!busy, egui::Button::new("Apply")).clicked() {
            pressed.send = Some(Batch::areas(g, picks));
        }
    });
}

fn answer(ui: &mut egui::Ui, r: &Row, a: &Answer, busy: bool, pressed: &mut Pressed) {
    let button = match a.recommended {
        true => buttons::main(!busy, format!("{} (recommended)", a.label)),
        false => egui::Button::new(a.label.as_str()),
    };
    if ui.add_enabled(!busy, button).clicked() {
        pressed.send = Some(Batch::one(r, a));
    }
}

/// One item: what it is, its words, its sides, and its answers.
fn single(ui: &mut egui::Ui, r: &Row, m: &Merge, busy: bool, pressed: &mut Pressed) {
    let icon = match (&r.board, &r.block) {
        (Some(_), _) => Some(Icon::Glyph(Glyph::Board)),
        (None, Some(_)) => Some(Icon::Glyph(Glyph::SchematicSheet)),
        _ => None,
    };
    panel::strip(ui, icon, &r.title, "");
    let mut words = vec![(Tone::Plain, r.message.clone())];
    let cause = format!("cause: {} · {}", r.cause, r.files.join(", "));
    words.push((Tone::Weak, cause));
    if !r.refs.is_empty() {
        words.push((Tone::Weak, format!("concerns {}", r.refs.join(", "))));
    }
    panel::words(ui, &words);
    // Before, ours and theirs; a side that can be drawn is there with or
    // without a value.
    let drawn = r.block.is_some() || r.board.is_some();
    let value = |side: &str| r.values.iter().find(|(s, ..)| *s == side);
    let mut lines: Vec<(Line, Option<usize>)> = Vec::new();
    let line = |title: &str, side: &str| {
        let cell = value(side).map_or(Cell::default(), |(_, short, full)| {
            Cell::from(short.as_str()).full(full.as_str()).mono()
        });
        Line::new([Cell::from(title), cell])
    };
    if value("base").is_some() {
        lines.push((line("Before", "base"), None));
    }
    for (k, (side, title, _)) in SIDES.into_iter().enumerate() {
        if drawn || value(side).is_some() {
            lines.push((line(title, side), drawn.then_some(k)));
        }
    }
    if !lines.is_empty() {
        let columns = [
            Column::new("Side", Kind::Text),
            Column::new("Value", Kind::Name),
        ];
        let name = |k: usize| lines[k].1.map_or(String::new(), |s| SIDES[s].2.to_owned());
        let actions = [Action {
            icon: Icon::EYE,
            name: &name,
            note: READ_ONLY,
        }];
        let acts = |k: usize, _: usize| Act::from(lines[k].1.map(|_| Icon::EYE));
        let mut table = Kept::default();
        table.keep((), || lines.iter().map(|(l, _)| l.clone()).collect());
        let mut t = Table::new("sides", &columns);
        if drawn {
            t = t.actions(&actions).acts(&acts);
        }
        if let Some((k, _)) = t.show(ui, &mut table).action
            && let Some(s) = lines[k].1
        {
            pressed.show = Some((r.clone(), Some(SIDES[s].0)));
        }
    }
    panel::buttons(ui, |ui| {
        for a in r.actions.iter().filter(|a| a.plan.is_empty()) {
            answer(ui, r, a, busy, pressed);
        }
        show_button(ui, r, pressed);
    });
    let planned: Vec<&Answer> = r.actions.iter().filter(|a| !a.plan.is_empty()).collect();
    if !planned.is_empty() {
        panel::section(ui, |ui| {
            for a in planned {
                ui.horizontal_wrapped(|ui| {
                    answer(ui, r, a, busy, pressed);
                    ui.weak(&a.plan[0]);
                });
                for l in &a.plan[1..] {
                    ui.weak(format!("    {l}"));
                }
            }
        });
    }
    if let Some(t) = &r.typed {
        // The command on a wrapped line of its own: a long token after
        // the lead in a wrapped row is laid out left of the tile (#1104).
        panel::section(ui, |ui| command(ui, "A value of your own:", t, pressed));
    }
    let mut after = Vec::new();
    after.extend(r.hint.iter().map(|h| (Tone::Weak, h.clone())));
    after.extend(m.refused_for(&r.id).map(|e| (Tone::Bad, refusal(e))));
    panel::words(ui, &after);
}

/// A command to run in a terminal, under what it does, with an icon that
/// copies it.
fn command(ui: &mut egui::Ui, lead: &str, line: &str, pressed: &mut Pressed) {
    ui.horizontal(|ui| {
        ui.weak(lead);
        if icon::button(ui, Icon::COPY, 14.0, "Copy", "Copy", false, Ok(())).clicked() {
            pressed.copy = Some(line.to_owned());
        }
    });
    let text = egui::RichText::new(line).monospace().size(12.0);
    ui.add(egui::Label::new(text).wrap());
}

/// What waits for `git add`, what failed already, the warnings, and the
/// commands that finish the merge.
fn finish(ui: &mut egui::Ui, stamp: u64, f: &mut Finish, pressed: &mut Pressed) {
    for ((title, code, list), table) in f.lists.iter().zip(&mut f.tables) {
        panel::strip(ui, None, title, &list.len().to_string());
        table.keep(stamp, || {
            (list.iter())
                .map(|l| {
                    let cell = Cell::from(l.as_str());
                    Line::new([if *code { cell.mono() } else { cell }])
                })
                .collect()
        });
        let heading = if *code { "File" } else { "What" };
        Table::new(title, &[Column::new(heading, Kind::Name)]).show(ui, table);
    }
    panel::strip(ui, None, "To finish", "");
    panel::section(ui, |ui| {
        ui.add(
            egui::Label::new(egui::RichText::new("ryueda never stages or commits. Once everything is settled, in the project folder:").weak())
                .wrap(),
        );
        if let Some(add) = &f.add {
            command(ui, "Stage them:", add, pressed);
        }
        command(ui, "Commit them:", "git commit", pressed);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    /// #2610: a merge with thousands of conflicts, and as many areas of
    /// one sheet, draws those in view.
    #[test]
    fn thousands_of_conflicts_draw_those_in_view() {
        let one = |k: usize| {
            json!({"id": format!("boards/b/placements/a.r{k}.json#/at"), "kind": "value",
                   "cause": "both", "message": format!("moved {k}"), "pointer": "/at",
                   "files": [format!("boards/b/placements/a.r{k}.json")],
                   "ours": [1_000_000, k], "theirs": [2_000_000, k],
                   "choices": ["ours", "theirs"], "repairs": [],
                   "concerns": {"board": "b", "refs": [format!("b:R{k}")]}})
        };
        let mut w = Window::for_test_as("me");
        let all: Vec<_> = (0..3_000).map(one).collect();
        w.merge = Some(Merge::of(json!({"step": "merge", "conflicts": all}))).into();
        let mut h = Harness::builder()
            .with_size(egui::vec2(300.0, 500.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, kept): &mut (Window, Items)| {
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| panel::stack(ui, |ui| show(ui, w, kept, &mut None)));
                },
                (w, Items::default()),
            );
        h.run_steps(8);
        let shows = h.query_all_by_label("Show").count();
        assert!((1..15).contains(&shows), "{shows} conflicts drawn");
        assert_eq!(h.query_all_by_label_contains("b:R2999").count(), 0);
    }
}
