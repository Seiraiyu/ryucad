//! The Dependencies tile: each dependency and each project the lock
//! reaches through one, what the lock holds of it and which instances
//! are outdated, with Fetch, Update, Remove and Add a dependency, each the
//! request an agent sends (design 233, The app).

use crate::core::deps::{Row, code};
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::Icon;
use crate::ui::modes::{allowed, gated_if, note};
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};

/// The table's lines, kept until the dependencies are read again.
pub type Lines = Kept<u64>;

/// What a row's icons do, in their order.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Do {
    Fetch,
    Update,
    Remove,
}

const DO: [Do; 3] = [Do::Fetch, Do::Update, Do::Remove];

pub fn deps(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    let (add_gate, move_gate, remove_gate) = (
        ws.control("deps.add"),
        ws.control("deps.update"),
        ws.control("deps.remove"),
    );
    let d = &mut ws.deps;
    let count = d.rows.len().to_string();
    panel::strip(ui, Some(Icon::LINK_SIMPLE), "Dependencies", &count);
    if let Some(e) = &d.error {
        form::words(ui, &[(Tone::Bad, e.message.clone())]);
        return;
    }
    let mut asked = None;
    if d.rows.is_empty() {
        panel::section(ui, |ui| {
            ui.weak("No dependencies: add another ryucad project's repository below.")
        });
    } else {
        kept.keep(d.rev, || d.rows.iter().map(line).collect());
        let writes = allowed(&remove_gate);
        asked = table(ui, &d.rows, d.busy, writes, note(&remove_gate), kept);
    }
    let mut words: Vec<(Tone, String)> = Vec::new();
    for r in &d.rows {
        let faults = r.faults.iter();
        words.extend(faults.map(|f| (Tone::Bad, format!("{}: {f}", r.title()))));
    }
    if let Some(e) = &d.failed {
        words.push((Tone::Bad, format!("{} ({})", e.message, code(e))));
    }
    if let Some(f) = &d.lock_fault {
        words.push((Tone::Warning, format!("ryucad.lock: {f}")));
    }
    form::words(ui, &words);
    let (mut fetch, mut update) = (false, false);
    panel::buttons(ui, |ui| {
        let ready = !d.busy && !d.rows.is_empty();
        fetch = ui
            .add_enabled(ready, egui::Button::new("Fetch all"))
            .on_hover_text("Fetch every dependency's release branch and tags")
            .clicked();
        update = ui
            .add_enabled(ready, egui::Button::new("Update all"))
            .on_hover_text("Move every instance to its part's latest release, after a dry run")
            .clicked();
        if d.busy {
            ui.spinner();
        }
        if let Some(f) = &d.fetched {
            ui.weak(f);
        }
    });
    let (mut confirm, mut cancel) = (false, false);
    if let Some(u) = &mut d.update {
        let count = u.moved.len().to_string();
        let top = panel::strip(ui, None, "Update would move", &count).rect;
        let mut words: Vec<(Tone, String)> = Vec::new();
        if u.is_empty() {
            let none = "Everything is at its part's latest release.";
            words.push((Tone::Weak, none.to_owned()));
        }
        words.extend(u.moved.iter().map(|m| (Tone::Plain, m.clone())));
        words.extend(u.failing.iter().map(|f| (Tone::Warning, f.clone())));
        form::words(ui, &words);
        panel::buttons(ui, |ui| {
            if allowed(&move_gate) {
                let able = !u.is_empty() && !d.busy;
                let button = ryu_app::buttons::main(able, "Move them");
                confirm = gated_if(ui, &move_gate, able, button).clicked();
            }
            cancel = ui.button("Cancel").clicked();
        });
        // Asked for from a button above it: what it answers is brought
        // into view, once.
        if !std::mem::replace(&mut u.seen, true) {
            ui.scroll_to_rect(top.union(ui.min_rect()), Some(egui::Align::BOTTOM));
        }
    }
    let mut add = false;
    if allowed(&add_gate) {
        panel::strip(ui, None, "Add a dependency", "");
        panel::buttons(ui, |ui| {
            for (text, width, hint, said) in [
                (&mut d.add_url, 260.0_f32, "Git URL", "Git URL"),
                (
                    &mut d.add_path,
                    150.0,
                    "folder, if not the root",
                    "Folder in the repository",
                ),
                (&mut d.add_name, 100.0, "name", "Name"),
            ] {
                // Narrower where the tile is (#387).
                let width = width.min((ui.max_rect().width() - 16.0).max(60.0));
                let edit = egui::TextEdit::singleline(text)
                    .hint_text(hint)
                    .desired_width(width);
                let r = ui.add(edit);
                ui.ctx().accesskit_node_builder(r.id, |b| b.set_label(said));
            }
            let ready = !d.busy && !d.add_url.trim().is_empty();
            add = gated_if(ui, &add_gate, ready, egui::Button::new("Add")).clicked();
        });
    }
    if fetch {
        ws.fetch_deps(Vec::new());
    } else if update {
        ws.plan_update(Vec::new(), None);
    } else if add {
        ws.add_dep();
    } else if confirm {
        ws.run_update();
    } else if cancel {
        ws.deps.update = None;
    } else if let Some((what, name)) = asked {
        match what {
            Do::Fetch => ws.fetch_deps(vec![name]),
            Do::Update => ws.plan_update(vec![name], None),
            Do::Remove => ws.remove_dep(&name),
        }
    }
}

/// A row: its name, where it comes from, whether it was fetched and the
/// labels the lock holds.
fn line(r: &Row) -> Line {
    let locked = match r.labels.as_slice() {
        [] => Cell::from("no label locked").tone(Tone::Weak),
        labels => {
            let short: Vec<String> = labels.iter().map(|l| l.short()).collect();
            let full: Vec<String> = labels.iter().map(|l| l.text()).collect();
            Cell::from(short.join("; ")).full(full.join("\n"))
        }
    };
    let state = match r.fetched {
        true => "fetched",
        false => "not fetched",
    };
    let source = r.source();
    let mut l = Line::new([
        Cell::from(r.title()).full(r.project.as_str()),
        Cell::from(source.as_str()).full(source.as_str()),
        Cell::from(state).full(r.state()),
        locked,
    ]);
    l.strong = r.name.is_some();
    l.greyed = r.name.is_none();
    if !r.faults.is_empty() {
        l.mark = Some((Tone::Bad, r.faults.join("\n")));
    } else if r.labels.iter().any(|l| l.outdated.is_some()) {
        l.mark = Some((Tone::Warning, String::new()));
    }
    l
}

/// The table: what was asked, and of which dependency.
fn table(
    ui: &mut egui::Ui,
    rows: &[Row],
    busy: bool,
    writes: bool,
    note: &str,
    kept: &mut Lines,
) -> Option<(Do, String)> {
    let columns = [
        Column::new("Project", Kind::Text),
        Column::new("From", Kind::Text),
        Column::new("State", Kind::Text),
        Column::new("Locked", Kind::Name),
    ];
    let name = |k: usize| rows[k].title();
    let take_out = match note {
        "" => "Takes it out of the manifest and the lock".to_owned(),
        n => format!("Takes it out of the manifest and the lock\n{n}"),
    };
    let (fetch, update, remove) = (
        |k| format!("Fetch {}", name(k)),
        |k| format!("Update {}", name(k)),
        |k| format!("Remove {}", name(k)),
    );
    let all = [
        Action {
            icon: Icon::ARROWS_CLOCKWISE,
            name: &fetch,
            note: "Reads its release branch and tags",
        },
        Action {
            icon: Icon::ARROW_FAT_LINE_UP,
            name: &update,
            note: "Moves its instances to their latest releases, after a dry run",
        },
        Action {
            icon: Icon::X,
            name: &remove,
            note: &take_out,
        },
    ];
    let actions = &all[..if writes { 3 } else { 2 }];
    let acts = |k: usize, n: usize| match (busy, DO[n]) {
        (_, Do::Remove) if !rows[k].removable() => Act::No,
        (true, _) => Act::Not(actions[n].icon, "Wait for what was asked before".into()),
        (false, _) => Act::Do(actions[n].icon),
    };
    let seen = Table::new("deps", &columns)
        .marks(3)
        .readable()
        .actions(actions)
        .acts(&acts)
        .show(ui, kept);
    (seen.action).map(|(k, n)| (DO[n], name(k).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::deps::Deps;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    fn rows() -> Deps {
        let mut d = Deps::default();
        d.listed(&json!({"project_revision": "r", "dependencies": [
            {"name": "fasteners", "project": "aa", "url": "git@example.com:f", "fetched": true,
             "tip": "0123456789abcdef", "labels": [
                {"part": "bolt", "label": "A", "instances": [{"assembly": "frame", "instance": "b1"}]},
                {"part": "nut", "label": "C", "instances": []}]},
            {"project": "bb", "url": "git@example.com:b", "via": ["aa"], "fetched": false,
             "labels": []}]}));
        d.outdated(&json!({"outdated": [{"assembly": "frame", "instance": "b1", "latest": "B"}]}));
        d
    }

    #[test]
    fn a_line_says_what_is_locked_and_what_is_newer() {
        let d = rows();
        let l = line(&d.rows[0]);
        let cells: Vec<&str> = l.cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            cells,
            [
                "fasteners",
                "git@example.com:f",
                "fetched",
                "bolt A, B released; nut C"
            ]
        );
        assert_eq!(l.cells[2].full.as_deref(), Some("fetched at 0123456789"));
        let full = l.cells[3].full.as_deref();
        assert_eq!(full, Some("bolt A (frame/b1), B released\nnut C"));
        assert!(matches!(l.mark, Some((Tone::Warning, _))));
        let l = line(&d.rows[1]);
        assert_eq!(l.cells[1].text, "through fasteners");
        assert!(l.greyed && l.mark.is_none());
    }

    #[test]
    fn one_reached_through_another_has_no_icons_and_view_no_remove() {
        for writes in [true, false] {
            let mut kept = Lines::default();
            let d = rows();
            let mut h = Harness::builder()
                .with_size(egui::vec2(900.0, 200.0))
                .with_context_setup(crate::ui::fonts::install)
                .build_ui_state(
                    move |ui, asked: &mut Vec<(Do, String)>| {
                        kept.keep(d.rev, || d.rows.iter().map(line).collect());
                        asked.extend(table(ui, &d.rows, false, writes, "", &mut kept));
                    },
                    Vec::new(),
                );
            h.run();
            assert_eq!(h.query_by_label("Remove fasteners").is_some(), writes);
            for verb in ["Fetch", "Update", "Remove"] {
                assert!(h.query_by_label(&format!("{verb} bb")).is_none());
            }
            for (verb, what) in [("Fetch", Do::Fetch), ("Update", Do::Update)] {
                h.get_by_label(&format!("{verb} fasteners")).click();
                h.run();
                assert_eq!(h.state().last(), Some(&(what, "fasteners".to_owned())));
            }
        }
    }
}
