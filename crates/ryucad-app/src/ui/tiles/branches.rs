//! The Branches tile: the repository's branches, checked out, compared
//! or opened where another worktree has them, and its other worktrees,
//! one per agent's branch, each previewed and compared.

use crate::core::branches::{
    Branches, branch_label, branch_rev, compare_rev, last_change, name, standing, summary, who,
};
use crate::core::merge;
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::Icon;
use crate::ui::modes::{allowed, note};
use eframe::egui;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Pairs};
use serde_json::Value;

/// The two tables' lines, kept while the lists, the previews and the times
/// shown stay the same.
#[derive(Debug, Default)]
pub struct Lines {
    branches: Kept<u64>,
    worktrees: Kept<(u64, Vec<Option<String>>)>,
}

/// What a row's icon asked for.
#[derive(Clone, Debug, PartialEq)]
enum Ask {
    /// Check a branch out: its dialog first.
    CheckOut(String),
    /// Open the worktree at a path in a window of its own.
    Open(String),
    /// Compare with a revision, or stop.
    Compare(Option<String>),
    /// List a worktree's preview, or put it away.
    Preview(Option<String>),
}

/// The repository's branches (design 447): Check out (a dialog first,
/// also by a double-click on its row), Compare (with the branch) and Open
/// where another worktree has it. Below, every other worktree, one per
/// agent's branch: who works there, how it stands against this one, its
/// last change, and whether merging it in would be clean, with Open (a
/// window on it), Compare (with its working files) and Show preview (the
/// conflicts it would leave, read only).
pub fn branches(ui: &mut egui::Ui, ws: &mut Workspace, kept: &mut Lines) {
    // Other agents' work changes no file of this project: while the tab
    // shows, it reads the branches and worktrees again now and then.
    let next = ws.branches_shown(std::time::Instant::now());
    ui.ctx().request_repaint_after(next);
    let gate = ws.control("branch.switch");
    let compared = ws.comparing.compare.as_ref().map(|c| c.named().to_owned());
    let compared = compared.as_deref();
    let b = &ws.branches;
    let mut ask = None;
    let count = b.branch_list.as_ref().map(|_| b.branches().len());
    let again = panel::acting(
        ui,
        Some(Icon::GIT_BRANCH),
        ("Branches", &count.map_or(String::new(), |n| n.to_string())),
        Icon::ARROWS_CLOCKWISE,
        "Refresh branches",
        "Read the branches and worktrees again",
    );
    match (&b.branch_error, count) {
        (Some(e), _) => {
            let why = format!("No branches to show: {}", e.message);
            form::words(ui, &[(Tone::Weak, why)]);
        }
        (None, None) => {
            panel::section(ui, |ui| ui.spinner());
        }
        (None, Some(_)) => {
            let gate = allowed(&gate).then(|| note(&gate));
            ask = rows(ui, b, gate, compared, &mut kept.branches);
        }
    }
    let others = b.others().count();
    let right = b
        .list
        .as_ref()
        .map_or(String::new(), |_| others.to_string());
    panel::strip(ui, None, "Other worktrees", &right);
    if let Some(e) = &b.error {
        let why = format!("No worktrees to show: {}", e.message);
        form::words(ui, &[(Tone::Weak, why)]);
    } else if b.list.is_none() {
        panel::section(ui, |ui| ui.spinner());
    } else if others == 0 {
        let none = "None: `ryucad worktree add <folder> -b <branch>` makes one for an agent";
        form::words(ui, &[(Tone::Weak, none.to_owned())]);
    } else {
        ask = worktrees(ui, b, compared, &mut kept.worktrees).or(ask);
    }
    if let (Some(path), Some(v)) = (&b.shown, b.shown_preview()) {
        let theirs =
            (b.others().find(|w| w["path"] == path.as_str())).map_or_else(|| path.clone(), name);
        let count = v["conflicts"].as_array().map_or(0, Vec::len).to_string();
        panel::strip(
            ui,
            None,
            &format!("Merging {theirs} in would leave"),
            &count,
        );
        preview(ui, v);
    }
    if again {
        ws.load_branches();
    }
    match ask {
        Some(Ask::CheckOut(branch)) => ws.ask_checkout(&branch),
        Some(Ask::Open(path)) => ws.open_worktree(&path),
        Some(Ask::Compare(rev)) => ws.set_compare(rev),
        Some(Ask::Preview(path)) => ws.branches.shown = path,
        None => {}
    }
}

/// Starts a compare with `rev`, or stops it where it is `on`.
fn toggled(on: bool, rev: String) -> Option<String> {
    (!on).then_some(rev)
}

fn compare_act(on: bool) -> Act {
    match on {
        true => Act::On(Icon::GIT_DIFF),
        false => Act::Do(Icon::GIT_DIFF),
    }
}

fn compare_name(on: bool, with: &str) -> String {
    match on {
        true => format!("Stop comparing with {with}"),
        false => format!("Compare with {with}"),
    }
}

/// The table of branches; `check_out` is what its icon says more of
/// itself, none where the mode doesn't let this window switch.
fn rows(
    ui: &mut egui::Ui,
    b: &Branches,
    check_out: Option<&str>,
    compared: Option<&str>,
    kept: &mut Kept<u64>,
) -> Option<Ask> {
    let all = b.branches();
    let here = |k: usize| all[k]["current"] == true;
    kept.keep(b.rev, || {
        (all.iter().enumerate())
            .map(|(k, row)| {
                let label = branch_label(row);
                let title = match here(k) {
                    true => format!("{label} (checked out)"),
                    false => label,
                };
                // This one's own changes are its worktree's.
                let stands = b.current().filter(|_| here(k)).unwrap_or(row);
                let mut l = Line::new([
                    Cell::from(title.as_str()),
                    Cell::from(standing(stands)),
                    Cell::from(row["upstream"].as_str().unwrap_or_default()),
                ]);
                l.said = Some(format!("Branch {title}"));
                l.strong = here(k);
                l
            })
            .collect()
    });
    let rev = |k: usize| branch_rev(&all[k]);
    let on = compared.and_then(|c| (0..all.len()).find(|k| !here(*k) && rev(*k) == c));
    let elsewhere = |k: usize| all[k]["worktree"].as_str();
    let first = |k: usize| match elsewhere(k) {
        Some(w) => format!("Open {w} in a new window"),
        None => format!("Check out {}", branch_label(&all[k])),
    };
    let second = |k: usize| compare_name(on == Some(k), &rev(k));
    let actions = [
        Action {
            icon: Icon::GIT_BRANCH,
            name: &first,
            note: check_out.unwrap_or_default(),
        },
        Action {
            icon: Icon::GIT_DIFF,
            name: &second,
            note: "",
        },
    ];
    // A branch another worktree has is compared with in that one's row,
    // with its working files; checking it out here would be refused.
    let acts = |k: usize, n: usize| match (n, elsewhere(k)) {
        _ if here(k) => Act::No,
        (0, Some(_)) => Act::Do(Icon::ARROW_SQUARE_OUT),
        (0, None) if check_out.is_some() => Act::Do(Icon::GIT_BRANCH),
        (1, None) => compare_act(on == Some(k)),
        _ => Act::No,
    };
    let columns = [
        Column::new("Branch", Kind::Text),
        Column::new("Against this one", Kind::Text),
        Column::new("Tracks", Kind::Name),
    ];
    let seen = Table::new("branches", &columns)
        .readable()
        .pick(on)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    let branch = |k: usize| all[k]["name"].as_str().unwrap_or_default().to_owned();
    if let Some((k, n)) = seen.action {
        return Some(match (n, elsewhere(k)) {
            (0, Some(w)) => Ask::Open(w.to_owned()),
            (0, None) => Ask::CheckOut(branch(k)),
            _ => Ask::Compare(toggled(on == Some(k), rev(k))),
        });
    }
    // A double-click is Check out (#671), in every mode: its dialog says
    // when Direct edit is needed.
    (seen.opened.filter(|k| !here(*k) && elsewhere(*k).is_none())).map(|k| Ask::CheckOut(branch(k)))
}

/// The table of the other worktrees.
fn worktrees(
    ui: &mut egui::Ui,
    b: &Branches,
    compared: Option<&str>,
    kept: &mut Kept<(u64, Vec<Option<String>>)>,
) -> Option<Ask> {
    let all: Vec<&Value> = b.others().collect();
    let path = |k: usize| all[k]["path"].as_str().unwrap_or_default();
    let changes: Vec<Option<String>> = all.iter().map(|w| last_change(w)).collect();
    let conflicts = |k: usize| {
        let p = b.previews.get(path(k));
        p.is_some_and(|p| p.answer.as_ref().is_ok_and(|v| v["clean"] == false))
    };
    kept.keep((b.rev, changes.clone()), || {
        (all.iter().zip(&changes).enumerate())
            .map(|(k, (w, change))| {
                let merging = match b.previews.get(path(k)) {
                    Some(p) if b.key(w).as_ref() == Some(&p.key) => summary(p),
                    Some(p) => format!("{} (checking again)", summary(p)),
                    None => "checking…".to_owned(),
                };
                let mut l = Line::new([
                    Cell::from(name(w)).full(path(k)),
                    Cell::from(who(w)),
                    Cell::from(standing(w)),
                    Cell::from(change.as_deref().unwrap_or_default()),
                    Cell::from(merging),
                ]);
                l.said = Some(format!("Worktree {}", name(w)));
                l.mark = conflicts(k).then(|| (Tone::Warning, String::new()));
                l
            })
            .collect()
    });
    let on = compared.and_then(|c| (0..all.len()).find(|k| compare_rev(path(*k)) == c));
    let shown = |k: usize| b.shown.as_deref() == Some(path(k));
    let (open, compare, show) = (
        |k: usize| format!("Open {} in a new window", path(k)),
        |k: usize| compare_name(on == Some(k), &format!("{}'s working files", name(all[k]))),
        |k: usize| match shown(k) {
            true => format!("Hide what merging {} in would leave", name(all[k])),
            false => format!("Show what merging {} in would leave", name(all[k])),
        },
    );
    let actions = [
        Action {
            icon: Icon::ARROW_SQUARE_OUT,
            name: &open,
            note: "",
        },
        Action {
            icon: Icon::GIT_DIFF,
            name: &compare,
            note: "",
        },
        Action {
            icon: Icon::LIST_MAGNIFYING_GLASS,
            name: &show,
            note: "",
        },
    ];
    let acts = |k: usize, n: usize| match n {
        0 => Act::Do(Icon::ARROW_SQUARE_OUT),
        1 => compare_act(on == Some(k)),
        _ if shown(k) => Act::On(Icon::LIST_MAGNIFYING_GLASS),
        _ => conflicts(k).then_some(Icon::LIST_MAGNIFYING_GLASS).into(),
    };
    let columns = [
        Column::new("Worktree", Kind::Text),
        Column::new("Who", Kind::Text),
        Column::new("Against this one", Kind::Text),
        Column::new("Last change", Kind::Text),
        Column::new("Merging it in", Kind::Name),
    ];
    let seen = Table::new("worktrees", &columns)
        .readable()
        .marks(4)
        .chosen(on)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    let (k, n) = seen.action?;
    Some(match n {
        0 => Ask::Open(path(k).to_owned()),
        1 => Ask::Compare(toggled(on == Some(k), compare_rev(path(k)))),
        _ => Ask::Preview(toggled(shown(k), path(k).to_owned())),
    })
}

/// The Check out dialog, placed at the top of `view`: the branch and how
/// it stands, each other participant attached (question 436), why a
/// switch was refused, and Switch to <branch> (needs Direct edit, and the
/// working files in front) or Cancel.
pub fn branch_dialogs(ctx: &egui::Context, ws: &mut Workspace, view: egui::Rect) {
    use crate::core::branches::{attached_lines, refusal};
    use crate::core::modes::Gate;
    let Some(c) = ws.branches.checkout.clone() else {
        return;
    };
    let gate = ws.control("branch.switch");
    let (mut go, mut cancel, mut open) = (false, false, true);
    crate::ui::dialogs::window(&format!("Check out {}", c.branch), view)
        .open(&mut open)
        .collapsible(false)
        .show(ctx, |ui| {
            ui.label(format!(
                "Switch this folder to {} ({}). Git rewrites the project's files; nothing is committed or stashed.",
                c.branch, c.standing
            ));
            for line in attached_lines(&c) {
                ui.colored_label(ui.visuals().warn_fg_color, line);
            }
            if let Some(e) = &c.refused {
                for line in refusal(e) {
                    ui.colored_label(ui.visuals().error_fg_color, line);
                }
            }
            ui.horizontal(|ui| {
                let can = !c.busy && gate == Gate::Send;
                let r = ui.add_enabled(can, egui::Button::new(format!("Switch to {}", c.branch)));
                let r = match &gate {
                    Gate::Refuse(why) => r.on_disabled_hover_text(*why),
                    _ => r,
                };
                if r.clicked() {
                    go = true;
                }
                if ui.button("Cancel").clicked() {
                    cancel = true;
                }
                // Last, so it comes and goes without moving Cancel from
                // under a press (#2195).
                if c.busy {
                    ui.spinner();
                }
            });
        });
    if go {
        ws.confirm_checkout();
    }
    if cancel || !open {
        ws.branches.checkout = None;
    }
}

/// A merge preview's conflicts, all of them open and read only: there is
/// no merge to settle yet.
fn preview(ui: &mut egui::Ui, v: &Value) {
    for c in v["conflicts"].as_array().into_iter().flatten() {
        panel::section(ui, |ui| {
            ui.strong(merge::title(c));
            let message = c["message"].as_str().unwrap_or_default();
            ui.add(egui::Label::new(message).wrap());
            let pairs = Pairs::new(ui);
            for (what, text) in merge::facts(c) {
                pairs.text(ui, what, &text);
            }
            for r in c["repairs"].as_array().into_iter().flatten() {
                let repair = r["summary"].as_str().unwrap_or_default();
                pairs.text(ui, "After it", repair);
            }
        });
    }
    let mut words = Vec::new();
    for f in v["already_failing"].as_array().into_iter().flatten() {
        let text = |k: &str| f[k].as_str().unwrap_or_default();
        words.push((
            Tone::Weak,
            format!(
                "{}/{} already fails on a side ({})",
                text("part"),
                text("feature"),
                text("error")
            ),
        ));
    }
    for w in v["warnings"].as_array().into_iter().flatten() {
        let message = w["message"].as_str().unwrap_or_default();
        words.push((Tone::Warning, message.to_owned()));
    }
    form::words(ui, &words);
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    /// Each row has the icons that apply to it; View has no check out.
    #[test]
    fn a_branchs_icons_are_those_that_apply_to_it() {
        let row = |name: &str, current: bool, worktree: Value| json!({"name": name, "ahead": 1, "current": current, "worktree": worktree});
        let b = Branches {
            branch_list: Some(json!({"branches": [
                row("arm", false, Value::Null), row("leg", false, json!("/r/leg")),
                row("main", true, json!("/r/main"))]})),
            ..Default::default()
        };
        for edit in [Some(""), None] {
            let (b, mut kept) = (b.clone(), Kept::default());
            let mut h = Harness::builder()
                .with_size(egui::vec2(600.0, 200.0))
                .with_context_setup(crate::ui::fonts::install)
                .build_ui_state(
                    move |ui, asked: &mut Vec<Ask>| {
                        asked.extend(rows(ui, &b, edit, Some("arm"), &mut kept));
                    },
                    Vec::new(),
                );
            h.run();
            h.get_by_label("Branch main (checked out)");
            assert_eq!(h.query_by_label("Check out arm").is_some(), edit.is_some());
            for none in ["Check out leg", "Compare with leg", "Compare with main"] {
                assert!(h.query_by_label(none).is_none(), "{none}");
            }
            h.get_by_label("Stop comparing with arm").click();
            h.run();
            h.get_by_label("Open /r/leg in a new window").click();
            h.run();
            let leg = Ask::Open("/r/leg".into());
            assert_eq!(h.state()[..], [Ask::Compare(None), leg]);
        }
    }
}
