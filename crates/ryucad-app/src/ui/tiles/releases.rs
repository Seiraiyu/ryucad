//! The Releases tile: the part's release records and findings, and the
//! dialogs that propose, obsolete and sync tags.

use crate::core::workspace::Workspace;
use crate::ui::panels::message;
use eframe::egui;

/// `part`'s release records, the checks' findings about it, and Propose…,
/// Obsolete… and Sync tags…, each opening a dialog to confirm.
pub fn releases(ui: &mut egui::Ui, ws: &mut Workspace, part: Option<&str>) {
    use crate::core::releases::{Confirm, approval_hover, approval_line, record_line};
    let pdm_gate = ws.control("pdm.init");
    let propose_gate = ws.control("release.propose");
    let obsolete_gate = ws.control("release.obsolete");
    let sync_gate = ws.control("release.sync");
    let Some(part) = part else {
        // No parts yet: an agent makes one, then proposes its release;
        // without PDM the tile offers it here too (#559).
        let ready = ws.pdm_ready();
        let mut set_up = false;
        crate::ui::tiles::empty(
            ui,
            crate::ui::icon::Icon::PACKAGE,
            "No parts to release yet",
            if ready {
                "An agent makes a part, then proposes its release:"
            } else {
                "An agent makes a part; releases also need PDM set up:"
            },
            Some("ryucad part create bracket"),
            |ui| {
                if !ready
                    && crate::ui::modes::gated(ui, &pdm_gate, egui::Button::new("Set up PDM"))
                        .clicked()
                {
                    set_up = true;
                }
            },
        );
        if set_up {
            ws.pdm_init();
        }
        return;
    };
    let badge = ws.pdm.states.badge(part);
    // Without PDM nothing can be proposed: the empty state offers it.
    let ready = ws.pdm_ready();
    let mut set_up = false;
    let t = &mut ws.pdm.releases;
    if t.list.is_none() {
        ui.spinner();
        return;
    }
    let mut dry = false;
    egui::ScrollArea::vertical()
        .auto_shrink(false)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!("Releases of {part}"));
                if let Some(b) = &badge {
                    ui.weak(b);
                }
            });
            if !t.in_repository() {
                ui.weak("This project isn't in a Git repository: no record can become official.");
            }
            let records = t.records(part);
            if records.is_empty() {
                let pdm = ready;
                crate::ui::tiles::empty(
                    ui,
                    crate::ui::icon::Icon::PACKAGE,
                    "No release records yet",
                    if pdm {
                        "Propose a release below, or have an agent propose one:"
                    } else {
                        "Releases need PDM set up: it gives the project the ID records name."
                    },
                    pdm.then(|| format!("ryucad release propose {part}"))
                        .as_deref(),
                    |ui| {
                        if !pdm
                            && crate::ui::modes::gated(
                                ui,
                                &pdm_gate,
                                egui::Button::new("Set up PDM"),
                            )
                            .clicked()
                        {
                            set_up = true;
                        }
                    },
                );
            }
            for r in records {
                ui.horizontal_wrapped(|ui| {
                    ui.label(record_line(r));
                    if let Some(a) = approval_line(r) {
                        let shown = ui.weak(a);
                        if let Some(h) = approval_hover(r) {
                            shown.on_hover_text(h);
                        }
                    }
                });
            }
            let obsoletable = t.obsoletable(part);
            ui.horizontal(|ui| {
                let idle = !t.busy;
                if crate::ui::modes::gated_if(
                    ui,
                    &propose_gate,
                    idle,
                    egui::Button::new("Propose…"),
                )
                .on_hover_text("Write the record of this part's next revision")
                .clicked()
                {
                    dry = true;
                }
                let obsolete = egui::Button::new("Obsolete…");
                if crate::ui::modes::gated_if(
                    ui,
                    &obsolete_gate,
                    idle && obsoletable.is_some(),
                    obsolete,
                )
                .on_hover_text("Make this part's latest official revision obsolete")
                .clicked()
                    && let Some(label) = obsoletable.clone()
                {
                    t.note.clear();
                    t.confirm = Some(Confirm::Obsolete {
                        part: part.to_owned(),
                        label,
                    });
                }
                if crate::ui::modes::gated_if(ui, &sync_gate, idle, egui::Button::new("Sync tags…"))
                    .on_hover_text("Create and move the local ryupdm/ tags to match the records")
                    .clicked()
                {
                    t.confirm = Some(Confirm::Sync);
                }
                if t.busy {
                    ui.spinner();
                }
            });
            if let Some(d) = &t.done {
                ui.label(d);
            }
            if let Some(e) = &t.error {
                ui.colored_label(ui.visuals().error_fg_color, &e.message);
            }
            let findings = t.findings_of(part);
            if !findings.is_empty() {
                ui.strong("Checks");
                for f in findings {
                    ui.label(format!(
                        "{} {}: {}",
                        f["severity"].as_str().unwrap_or_default(),
                        f["code"].as_str().unwrap_or_default(),
                        f["message"].as_str().unwrap_or_default()
                    ));
                }
            }
        });
    if dry {
        ws.pdm.releases.note.clear();
        ws.propose_dry(part);
    }
    if set_up {
        ws.pdm_init();
    }
}

/// The Releases tab's dialogs, placed at the top of `view`: Propose
/// (the label it takes, every reason it can't yet, a note), Obsolete
/// and Sync tags (what it will write), each confirmed or cancelled.
pub fn release_dialogs(ctx: &egui::Context, ws: &mut Workspace, view: egui::Rect) {
    use crate::core::releases::{Confirm, note};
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
