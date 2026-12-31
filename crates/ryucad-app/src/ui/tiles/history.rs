//! The History tile: the project's Git commits, each compared with by its
//! icon.

use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::Icon;
use crate::ui::panels::ago;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use serde_json::Value;

/// The table's lines, kept while the history and the times it shows stay
/// the same.
pub type Lines = Kept<(u64, Vec<String>)>;

/// As many digits of a commit as the table shows.
fn short(id: &str) -> &str {
    &id[..id.len().min(10)]
}

pub fn history(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    // Commits made in a terminal change no project file: while the tab
    // shows, it reads the history again now and then.
    let next = ws.history_shown(std::time::Instant::now());
    ui.ctx().request_repaint_after(next);
    let h = ws.activity.history.as_ref();
    let changes = h.and_then(|h| h["uncommitted"].as_array());
    let right = match changes.map_or(0, Vec::len) {
        0 => String::new(),
        1 => "1 uncommitted change".to_owned(),
        n => format!("{n} uncommitted changes"),
    };
    let again = panel::acting(
        ui,
        Some(Icon::CLOCK_COUNTER_CLOCKWISE),
        ("History", &right),
        Icon::ARROWS_CLOCKWISE,
        "Refresh history",
        "Read the history again",
    );
    let compared = ws.comparing.compare.as_ref().map(|c| c.named().to_owned());
    let mut pick = None;
    match h {
        None => {
            panel::section(ui, |ui| ui.spinner());
        }
        Some(h) if h["error"].is_string() => {
            let e = h["error"].as_str().unwrap_or_default();
            form::words(ui, &[(Tone::Bad, format!("Can't read the history: {e}"))]);
        }
        Some(h) if h["repository"] == false => panel::empty(
            ui,
            Icon::CLOCK_COUNTER_CLOCKWISE,
            "Not a Git repository",
            "This project's history is Git's: make its folder a repository, and commits show here.",
            Some("git init"),
            |_| {},
        ),
        Some(h) => {
            let commits = h["commits"].as_array().map_or(&[][..], Vec::as_slice);
            pick = table(
                ui,
                commits,
                ws.activity.history_rev,
                compared.as_deref(),
                kept,
            );
        }
    }
    if again {
        ws.load_history();
    }
    if let Some(rev) = pick {
        ws.set_compare(rev);
    }
}

/// The table of `commits`: the revision to compare with, or none to stop,
/// when one's icon was pressed.
fn table(
    ui: &mut egui::Ui,
    commits: &[Value],
    rev: u64,
    compared: Option<&str>,
    kept: &mut Lines,
) -> Option<Option<String>> {
    let id = |k: usize| commits[k]["id"].as_str().unwrap_or_default();
    let when: Vec<String> = (commits.iter())
        .map(|c| ago(c["time"].as_u64().unwrap_or_default() * 1000))
        .collect();
    kept.keep((rev, when.clone()), || {
        (commits.iter().zip(&when).enumerate())
            .map(|(k, (c, when))| {
                let text = |key: &str| c[key].as_str().unwrap_or_default();
                Line::new([
                    Cell::from(short(id(k))).full(id(k)).mono(),
                    Cell::from(text("author")),
                    Cell::from(when.as_str()),
                    Cell::from(text("subject")),
                ])
            })
            .collect()
    });
    let columns = [
        Column::new("Commit", Kind::Text),
        Column::new("Who", Kind::Text),
        Column::new("When", Kind::Text),
        Column::new("What", Kind::Name),
    ];
    let on = (compared).and_then(|c| (0..commits.len()).find(|k| id(*k) == c));
    let name = |k: usize| match on == Some(k) {
        true => format!("Stop comparing with {}", short(id(k))),
        false => format!("Compare with {}", short(id(k))),
    };
    let actions = [Action {
        icon: Icon::GIT_DIFF,
        name: &name,
        note: "Compares the working files with it",
    }];
    let acts = |k: usize, _: usize| match on == Some(k) {
        true => Act::On(Icon::GIT_DIFF),
        false => Act::Do(Icon::GIT_DIFF),
    };
    let seen = Table::new("history", &columns)
        .chosen(on)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    let (k, _) = seen.action?;
    Some((on != Some(k)).then(|| id(k).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    type State = (Option<String>, Vec<Option<String>>, u64);

    #[test]
    fn a_commits_icon_starts_and_stops_a_compare_and_its_lines_are_kept() {
        let day = 86_400;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let commit = |id: &str, days: u64| {
            json!({"id": id.repeat(20), "author": "dana", "time": now - days * day - 60,
                   "subject": format!("the {id} one")})
        };
        let commits = [commit("ab", 1), commit("cd", 2)];
        let mut kept = Lines::default();
        let mut h = Harness::builder()
            .with_size(egui::vec2(600.0, 120.0))
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                move |ui, (on, asked, built): &mut State| {
                    if let Some(rev) = table(ui, &commits, 1, on.as_deref(), &mut kept) {
                        *on = rev.clone();
                        asked.push(rev);
                    }
                    *built = kept.built;
                },
                (None, Vec::new(), 0),
            );
        h.run();
        h.get_by_label("ababababab, dana, 1 d ago, the ab one");
        h.get_by_label("Compare with cdcdcdcdcd").click();
        h.run();
        h.get_by_label("Stop comparing with cdcdcdcdcd").click();
        h.run();
        h.get_by_label("Compare with cdcdcdcdcd");
        let (_, asked, built) = h.state();
        assert_eq!(asked[..], [Some("cd".repeat(20)), None]);
        assert_eq!(*built, 1, "drawn many times, built once");
    }
}
