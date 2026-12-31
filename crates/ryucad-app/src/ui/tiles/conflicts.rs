//! The Conflicts tile: a merge's conflicts, each with its sides and
//! repairs.

use crate::core::merge;
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::modes::allowed;
use crate::ui::view::View;
use eframe::egui;
use ryu_app::panel::table::Tone;
use ryu_app::panel::{self, Pairs};

/// The merge Git is in the middle of: a strip for each conflict, with what
/// it concerns, its sides and who caused it, and a button per choice and
/// planned repair (`merge.resolve`), where the window's mode allows them;
/// `merge_broke` conflicts are fixed in the model. "Show" chooses the
/// feature and marks the entities it concerns.
pub fn merge(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View) {
    let gate = ws.control("merge.resolve");
    let Some(m) = &ws.branches.merge else { return };
    let left = match (m.error.is_some(), m.conflicts().len()) {
        (true, _) => String::new(),
        (false, 0) => "settled".to_owned(),
        (false, n) => format!("{n} left"),
    };
    let title = super::capital(&format!("{} in progress", m.step()));
    panel::strip(ui, None, &title, &left);
    let mut words = Vec::new();
    if let Some(e) = m.error.as_ref().or(m.failed.as_ref()) {
        words.push((Tone::Bad, e.message.clone()));
    }
    if m.error.is_some() || m.conflicts().is_empty() {
        words.push((Tone::Weak, m.summary()));
    }
    let reminder =
        "ryucad never stages or commits: once everything is settled, git add the files and commit.";
    words.push((Tone::Weak, reminder.to_owned()));
    form::words(ui, &words);
    if m.resolving {
        panel::section(ui, |ui| ui.spinner());
    }
    let mut act: Option<(String, merge::Button)> = None;
    let mut show: Option<serde_json::Value> = None;
    for c in m.conflicts() {
        let id = c["id"].as_str().unwrap_or_default();
        let concerns = &c["concerns"];
        let feature = concerns["feature"].as_str();
        let icon = (concerns["part"].as_str().zip(feature))
            .and_then(|(p, f)| super::feature_icon(ws, p, f));
        panel::strip(ui, icon, &merge::concerned(c), merge::kind(c));
        panel::section(ui, |ui| {
            let message = c["message"].as_str().unwrap_or_default();
            ui.add(egui::Label::new(message).wrap());
            let pairs = Pairs::new(ui);
            for (what, text) in merge::facts(c) {
                pairs.text(ui, what, &text);
            }
            if let Some(h) = merge::hint(c) {
                ui.add(egui::Label::new(egui::RichText::new(h).weak()).wrap());
            }
        });
        let buttons = match allowed(&gate) {
            true => merge::buttons(c),
            false => Vec::new(),
        };
        if buttons.is_empty() && feature.is_none() {
            continue;
        }
        panel::buttons(ui, |ui| {
            for b in buttons {
                let button = egui::Button::new(&b.0);
                if crate::ui::modes::gated_if(ui, &gate, !m.resolving, button).clicked() {
                    act = Some((id.to_owned(), b));
                }
            }
            if feature.is_some() && ui.button("Show").clicked() {
                show = Some(concerns.clone());
            }
        });
    }
    let owned = |l: Vec<&str>| l.into_iter().map(str::to_owned).collect::<Vec<_>>();
    let failing = m.status["already_failing"].as_array();
    let failing: Vec<String> = (failing.into_iter().flatten())
        .map(|f| {
            format!(
                "{}/{} ({})",
                f["part"].as_str().unwrap_or_default(),
                f["feature"].as_str().unwrap_or_default(),
                f["error"].as_str().unwrap_or_default()
            )
        })
        .collect();
    for (title, what, list) in [
        ("Settled", "Waiting for git add:", owned(m.settled())),
        (
            "Not in Git yet",
            "Add them, or move them out, before committing:",
            owned(m.untracked()),
        ),
        (
            "Failed before the merge",
            "The merge didn't break these:",
            failing,
        ),
    ] {
        if list.is_empty() {
            continue;
        }
        panel::strip(ui, None, title, &list.len().to_string());
        let mut words = vec![(Tone::Weak, what.to_owned())];
        words.extend(list.into_iter().map(|l| (Tone::Plain, l)));
        form::words(ui, &words);
    }
    if let Some((id, (_, choice, repair))) = act {
        ws.resolve(&id, &choice, repair.as_deref());
    }
    if let Some(c) = show {
        let part = c["part"].as_str().unwrap_or_default().to_owned();
        let feature = c["feature"].as_str().unwrap_or_default().to_owned();
        view.marked = c["entities"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| Some(format!("{part}/{feature}/{}", e.as_str()?)))
            .collect();
        let key = (part, feature);
        view.chosen = Some(key.clone());
        ws.open_form(Some(key.clone()));
        view.fit(ws, Some(&key));
    }
}
