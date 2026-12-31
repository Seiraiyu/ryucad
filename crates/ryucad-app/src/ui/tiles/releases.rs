//! The Releases tile: the part's release records, what the checks found,
//! and the dialogs that propose, obsolete and sync tags.

use crate::core::modes::Gate;
use crate::core::releases::{Confirm, approval_hover, approval_line, record_line, short, shown};
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::{self, Icon};
use crate::ui::modes::{allowed, gated, note};
use crate::ui::panels::message;
use eframe::egui;
use ryu_app::panel;
use ryu_app::panel::table::{Cell, Column, Kept, Kind, Line, Table, Tone};
use serde_json::Value;

/// The table's lines, kept while the records and the part stay the same.
pub type Lines = Kept<(u64, String)>;

/// `part`'s release records, the checks' findings about it, and Propose…,
/// Obsolete… and Sync tags…, each opening a dialog to confirm.
pub fn releases(ui: &mut egui::Ui, ws: &mut Workspace, part: Option<&str>, kept: &mut Lines) {
    let pdm_gate = ws.control("pdm.init");
    let gates = [
        ws.control("release.propose"),
        ws.control("release.obsolete"),
        ws.control("release.sync"),
    ];
    // Without PDM nothing can be proposed: the empty state offers it.
    let ready = ws.pdm_ready();
    let mut set_up = false;
    let mut offer = |ui: &mut egui::Ui| {
        if !ready {
            let button = egui::Button::new("Set up PDM");
            set_up |= gated(ui, &pdm_gate, button).clicked();
        }
    };
    let Some(part) = part else {
        // No parts yet: an agent makes one, then proposes its release;
        // without PDM the tile offers it here too (#559).
        panel::empty(
            ui,
            Icon::PACKAGE,
            "No parts to release yet",
            if ready {
                "An agent makes a part, then proposes its release:"
            } else {
                "An agent makes a part; releases also need PDM set up:"
            },
            Some("ryucad part create bracket"),
            &mut offer,
        );
        if set_up {
            ws.pdm_init();
        }
        return;
    };
    let badge = ws.pdm.states.badge(part).unwrap_or_default();
    panel::strip(ui, Some(Icon::PACKAGE), part, &badge);
    let t = &mut ws.pdm.releases;
    if t.list.is_none() {
        panel::section(ui, |ui| ui.spinner());
        return;
    }
    if !t.in_repository() {
        let none = "This project isn't in a Git repository: no record can become official.";
        form::words(ui, &[(Tone::Warning, none.to_owned())]);
    }
    let records = t.records(part);
    if records.is_empty() {
        panel::empty(
            ui,
            Icon::PACKAGE,
            "No release records yet",
            if ready {
                "Propose a release below, or have an agent propose one:"
            } else {
                "Releases need PDM set up: it gives the project the ID records name."
            },
            ready
                .then(|| format!("ryucad release propose {part}"))
                .as_deref(),
            &mut offer,
        );
    } else {
        table(ui, &records, (t.rev, part.to_owned()), kept);
    }
    let findings = t.findings_of(part);
    if !findings.is_empty() {
        panel::strip(ui, None, "Checks", &findings.len().to_string());
        panel::section(ui, |ui| findings.iter().for_each(|f| finding(ui, f)));
    }
    let mut words = Vec::new();
    words.extend(t.done.iter().map(|d| (Tone::Plain, d.clone())));
    words.extend(t.error.iter().map(|e| (Tone::Bad, e.message.clone())));
    form::words(ui, &words);
    let asked = buttons(ui, &gates, t.busy, &t.obsoletable(part));
    if set_up {
        ws.pdm_init();
    }
    match asked {
        Some(Asked::Propose) => {
            ws.pdm.releases.note.clear();
            ws.propose_dry(part);
        }
        Some(Asked::Obsolete(label)) => {
            let part = part.to_owned();
            let t = &mut ws.pdm.releases;
            t.note.clear();
            t.confirm = Some(Confirm::Obsolete { part, label });
        }
        Some(Asked::Sync) => ws.pdm.releases.confirm = Some(Confirm::Sync),
        None => {}
    }
}

/// The table of a part's records, the newest first.
fn table(ui: &mut egui::Ui, records: &[&Value], key: (u64, String), kept: &mut Lines) {
    kept.keep(key, || records.iter().rev().map(|r| line(r)).collect());
    let columns = [
        Column::new("Revision", Kind::Text),
        Column::new("State", Kind::Text),
        Column::new("Commit", Kind::Text),
        Column::new("Approval", Kind::Text),
        Column::new("Note", Kind::Name),
    ];
    Table::new("releases", &columns).marks(1).show(ui, kept);
}

fn line(r: &Value) -> Line {
    let s = shown(r);
    let mut label = Cell::from(s.label.as_str());
    label.full = s.by.map(|by| format!("Released by {by}"));
    let approval = approval_line(r);
    let mut approved = Cell::from(approval.as_deref().unwrap_or_default());
    approved.full = approval_hover(r);
    let mut l = Line::new([
        label,
        Cell::from(s.state),
        Cell::from(short(&s.commit)).full(s.commit.as_str()).mono(),
        approved,
        Cell::from(s.note),
    ]);
    // A cell with nothing to say more has no hover.
    if s.commit.is_empty() {
        l.cells[2].full = None;
    }
    l.said = Some(match approval {
        Some(a) => format!("{}, {a}", record_line(r)),
        None => record_line(r),
    });
    l.mark = match s.error {
        Some(e) => Some((Tone::Bad, format!("It can't be read: {e}"))),
        None => s.official.then(|| (Tone::Good, String::new())),
    };
    l
}

/// A finding of the checks, whole: its severity's sign, its code and what
/// it says.
fn finding(ui: &mut egui::Ui, f: &Value) {
    let text = |k: &str| f[k].as_str().unwrap_or_default();
    let (glyph, ink) = match text("severity") {
        "error" => (Icon::X_CIRCLE, ui.visuals().error_fg_color),
        "warning" => (Icon::WARNING, ui.visuals().warn_fg_color),
        _ => (Icon::INFO, ui.visuals().weak_text_color()),
    };
    ui.horizontal_wrapped(|ui| {
        icon::show(ui, glyph, 14.0, ink).on_hover_text(text("severity"));
        ui.strong(text("code"));
        ui.label(text("message"));
    });
}

/// What a button asked for.
#[derive(Clone, Debug, PartialEq)]
enum Asked {
    Propose,
    Obsolete(String),
    Sync,
}

/// Propose…, Obsolete… and Sync tags…, those the mode allows.
fn buttons(
    ui: &mut egui::Ui,
    gates: &[Gate; 3],
    busy: bool,
    obsoletable: &Result<String, &'static str>,
) -> Option<Asked> {
    if !gates.iter().any(allowed) {
        return None;
    }
    let [propose, obsolete, sync] = gates;
    let tip = |gate: &Gate, what: &str| match note(gate) {
        "" => what.to_owned(),
        n => format!("{what}\n{n}"),
    };
    let mut asked = None;
    panel::buttons(ui, |ui| {
        if allowed(propose) {
            let what = "Write the record of this part's next revision";
            let button = ryu_app::buttons::main(!busy, "Propose…");
            let r = ui.add_enabled(!busy, button);
            if r.on_hover_text(tip(propose, what)).clicked() {
                asked = Some(Asked::Propose);
            }
        }
        if allowed(obsolete) {
            let what = "Make this part's latest official revision obsolete";
            let able = !busy && obsoletable.is_ok();
            let r = ui.add_enabled(able, egui::Button::new("Obsolete…"));
            let why = obsoletable.as_ref().err().copied().unwrap_or("Wait…");
            let r = r
                .on_hover_text(tip(obsolete, what))
                .on_disabled_hover_text(why);
            if r.clicked()
                && let Ok(label) = obsoletable
            {
                asked = Some(Asked::Obsolete(label.clone()));
            }
        }
        if allowed(sync) {
            let what = "Create and move the local ryupdm/ tags to match the records";
            let r = ui.add_enabled(!busy, egui::Button::new("Sync tags…"));
            if r.on_hover_text(tip(sync, what)).clicked() {
                asked = Some(Asked::Sync);
            }
        }
        if busy {
            ui.spinner();
        }
    });
    asked
}

/// The Releases tab's dialogs, placed at the top of `view`: Propose
/// (the label it takes, every reason it can't yet, a note), Obsolete
/// and Sync tags (what it will write), each confirmed or cancelled.
pub fn release_dialogs(ctx: &egui::Context, ws: &mut Workspace, view: egui::Rect) {
    use crate::core::releases::note;
    let t = &mut ws.pdm.releases;
    // What a dialog's button asks for: a proposal with its note, or a
    // confirmed obsolete record or sync.
    let mut act: Option<(Confirm, Option<String>)> = None;
    let mut propose: Option<(String, Option<String>)> = None;
    if let Some((part, dry)) = t.proposal.clone() {
        let mut open = true;
        crate::ui::dialogs::window(&format!("Propose {part}"), view)
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                let label = dry["label"].as_str().unwrap_or("?");
                ui.label(format!("It will be revision {label}."));
                let problems = dry["problems"].as_array().cloned().unwrap_or_default();
                if !problems.is_empty() {
                    ui.label("It can't be proposed yet:");
                    for p in &problems {
                        ui.colored_label(ui.visuals().error_fg_color, message(p));
                    }
                }
                let name = ui.label("Note");
                ui.add(egui::TextEdit::multiline(&mut t.note).desired_rows(2))
                    .labelled_by(name.id);
                ui.horizontal(|ui| {
                    let ready = dry["ready"] == true && !t.busy;
                    if ui
                        .add_enabled(ready, ryu_app::buttons::main(ready, "Propose"))
                        .clicked()
                    {
                        propose = Some((part.clone(), note(&t.note)));
                    }
                    if ui.button("Cancel").clicked() {
                        t.proposal = None;
                    }
                });
            });
        if !open {
            t.proposal = None;
        }
    }
    if let Some(c) = t.confirm.clone() {
        let title = match &c {
            Confirm::Obsolete { part, label } => format!("Make {part} {label} obsolete"),
            Confirm::Sync => "Sync tags".to_owned(),
        };
        let to_sync = t.to_sync();
        let mut open = true;
        crate::ui::dialogs::window(&title, view)
            .open(&mut open)
            .collapsible(false)
            .show(ctx, |ui| {
                let go = match &c {
                    Confirm::Obsolete { part, label } => {
                        ui.label(format!(
                            "This writes an obsolete record for {part} {label}; it becomes official when the release branch holds it."
                        ));
                        let name = ui.label("Note");
                        ui.add(egui::TextEdit::multiline(&mut t.note).desired_rows(2))
                            .labelled_by(name.id);
                        "Make obsolete"
                    }
                    Confirm::Sync => {
                        if to_sync.is_empty() {
                            ui.label("Every tag is where its release is: nothing to do.");
                        }
                        for (tag, what) in &to_sync {
                            ui.label(format!("{what} {tag}"));
                        }
                        ui.weak("Only local tags: nothing is pushed or deleted.");
                        "Sync"
                    }
                };
                ui.horizontal(|ui| {
                    let can = !t.busy && !(c == Confirm::Sync && to_sync.is_empty());
                    if ui.add_enabled(can, ryu_app::buttons::main(can, go)).clicked() {
                        act = Some((c.clone(), note(&t.note)));
                    }
                    if ui.button("Cancel").clicked() {
                        t.confirm = None;
                    }
                });
            });
        if !open {
            t.confirm = None;
        }
    }
    if let Some((part, n)) = propose {
        ws.propose(&part, n);
    }
    match act {
        Some((Confirm::Obsolete { part, label }, n)) => ws.obsolete(&part, &label, n),
        Some((Confirm::Sync, _)) => ws.sync_tags(),
        None => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::modes::{Mode, control};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    #[test]
    fn a_record_says_its_state_its_commit_and_its_approval() {
        let r = json!({"part": "p", "label": "B", "kind": "release", "status": "official",
            "commit": "4b1de77a02c4d5", "tag": {"status": "missing"}, "note": "Longer slot",
            "released_by": {"name": "dana"},
            "approval": {"status": "approved", "approvers": [{"login": "alice"}]}});
        let l = line(&r);
        let cells: Vec<&str> = l.cells.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            cells,
            [
                "B",
                "official, tag missing",
                "4b1de77a02",
                "Approved by alice",
                "Longer slot"
            ]
        );
        assert_eq!(l.cells[0].full.as_deref(), Some("Released by dana"));
        assert!(matches!(l.mark, Some((Tone::Good, _))));
        let r = json!({"part": "p", "label": "A", "kind": "obsolete", "status": "official"});
        assert_eq!(
            (&*line(&r).cells[1].text, line(&r).mark),
            ("obsolete", None)
        );
        let r = json!({"label": "C", "kind": "release", "status": "proposed",
            "error": {"message": "bad JSON"}});
        assert_eq!(line(&r).cells[1].text, "proposed");
        assert!(matches!(line(&r).mark, Some((Tone::Bad, _))));
    }

    #[test]
    fn view_has_none_of_the_buttons_and_obsolete_needs_an_official_revision() {
        for (mode, able) in [(Mode::View, false), (Mode::Edit, false), (Mode::Edit, true)] {
            let gates =
                ["release.propose", "release.obsolete", "release.sync"].map(|m| control(mode, m));
            let latest = match able {
                true => Ok("B".to_owned()),
                false => Err("No revision is official yet"),
            };
            let mut h = Harness::builder()
                .with_size(egui::vec2(500.0, 60.0))
                .with_context_setup(crate::ui::fonts::install)
                .build_ui_state(
                    move |ui, asked: &mut Vec<Asked>| {
                        asked.extend(buttons(ui, &gates, false, &latest));
                    },
                    Vec::new(),
                );
            h.run();
            for name in ["Propose…", "Obsolete…", "Sync tags…"] {
                let there = h.query_by_label(name).is_some();
                assert_eq!(there, mode == Mode::Edit, "{name} in {mode:?}");
            }
            if mode == Mode::Edit {
                h.get_by_label("Obsolete…").click();
                h.run();
                let want = able.then(|| Asked::Obsolete("B".into()));
                assert_eq!(h.state().last(), want.as_ref());
            }
        }
    }
}
