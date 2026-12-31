//! The Assumptions tile (design 1087, ryucad 35.F): uncertainty marks,
//! filtered by status (open by default), newest first, each with what
//! was assumed, what would confirm it, its pins, its trail and its
//! verdict; Show frames its pins, Previous and Next walk the open ones.
//! Claim, Confirm, Correct and Reject are annotation writes: sent in
//! Annotate and Direct edit, disabled in View (`modes::button`).

use crate::core::annotations::{Entry, MarkShow, Pin};
use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::modes;
use crate::ui::view::View;
use eframe::egui::{self, RichText};

pub fn assumptions(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View) {
    let open = ws.annotations.open_assumptions().len();
    let mut walk = None;
    ui.horizontal_wrapped(|ui| {
        let show = &mut ws.annotations.assumption_show;
        egui::ComboBox::from_label("Status")
            .selected_text(show.title())
            .show_ui(ui, |ui| {
                for s in MarkShow::EVERY {
                    ui.selectable_value(show, s, s.title());
                }
            });
        if ui
            .add_enabled(open > 0, egui::Button::new("Previous"))
            .clicked()
        {
            walk = Some(-1);
        }
        if ui
            .add_enabled(open > 0, egui::Button::new("Next"))
            .clicked()
        {
            walk = Some(1);
        }
        ui.weak(format!("{open} open"));
    });
    if let Some(step) = walk
        && let Some(id) = ws.annotations.walk(step)
    {
        view.show_assumption(ws, &id);
    }
    ui.separator();
    let shown: Vec<Entry> = ws
        .annotations
        .assumptions(ws.annotations.assumption_show)
        .into_iter()
        .cloned()
        .collect();
    if shown.is_empty() {
        ryu_app::panel::empty(
            ui,
            Icon::QUESTION,
            "No uncertainty marks",
            "Agents mark what they haven't confirmed: --assume on a write, or ryucad assume.",
            Some("ryucad annotations list --kind assumption --open"),
            |_| {},
        );
    }
    for e in &shown {
        one(ui, ws, view, e);
        ui.separator();
    }
}

fn pin_words(p: &Pin) -> String {
    match (&p.reference, &p.feature, &p.param) {
        (Some(r), _, _) => r.clone(),
        (None, Some(f), _) => match &p.field {
            Some(x) => format!("feature {f} {x}"),
            None => format!("feature {f}"),
        },
        (None, None, Some(n)) if p.part.is_empty() => format!("parameter {n}"),
        (None, None, Some(n)) => format!("parameter {n} of {}", p.part),
        (None, None, None) => format!("a point on {}", p.part),
    }
}

fn one(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, e: &Entry) {
    let Some(m) = &e.assumption else {
        return;
    };
    let chosen = ws.annotations.chosen_assumption.as_deref() == Some(e.id.as_str());
    let mut show = false;
    ui.horizontal_wrapped(|ui| {
        show |= ui
            .selectable_label(chosen, RichText::new(&e.comment).strong())
            .clicked();
        let state = match (e.status.as_str(), m.verdict.as_deref()) {
            ("done", Some(v)) => v.to_owned(),
            (s, _) => s.replace('_', " "),
        };
        ui.weak(state);
        if let Some(c) = &e.claimed_by {
            ui.weak(format!("claimed by {c}"));
        }
        if m.evidence_failing {
            ui.colored_label(ui.visuals().warn_fg_color, "evidence failing")
                .on_hover_text("The saved measurement that confirmed it doesn't pass now.");
        }
        if !e.outdated.is_empty() {
            ui.colored_label(ui.visuals().warn_fg_color, "outdated")
                .on_hover_text(e.outdated.join("\n"));
        }
        show |= ui.small_button("Show").clicked();
    });
    if show {
        view.show_assumption(ws, &e.id);
    }
    ui.label(format!("Would confirm it: {}", m.confirm));
    for p in &e.pins {
        ui.weak(pin_words(p));
    }
    if let Some(ev) = &m.evidence {
        ui.weak(format!("Evidence: {ev}"));
    }
    egui::CollapsingHeader::new(format!("Trail ({})", m.trail.len()))
        .id_salt(("trail", &e.id))
        .show(ui, |ui| {
            for s in &m.trail {
                let words = if s.words.is_empty() {
                    String::new()
                } else {
                    format!(": {}", s.words)
                };
                ui.weak(format!(
                    "{} by {} at {}{words}",
                    s.status.replace('_', " "),
                    s.by,
                    s.at
                ));
            }
        });
    if !e.is_open() {
        return;
    }
    let typed = ws
        .annotations
        .assumption_ui
        .entry(e.id.clone())
        .or_default();
    ui.add(
        egui::TextEdit::singleline(typed)
            .hint_text("Evidence or reason: measure:<id>, commit:<sha>, a URL or words")
            .desired_width(f32::INFINITY),
    )
    .accessible_name(format!("Evidence for {}", e.comment));
    let text = typed.trim().to_owned();
    ui.horizontal_wrapped(|ui| {
        if e.claimed_by.is_none() && modes::button(ui, ws, "annotation.claim", "Claim").clicked() {
            ws.claim_annotation(&e.id);
        }
        let gate = ws.control("annotation.resolve");
        let some = !text.is_empty();
        if modes::gated_if(ui, &gate, some, egui::Button::new("Confirm"))
            .on_hover_text("Done, confirmed by what is typed (a saved measurement must pass)")
            .clicked()
        {
            ws.resolve_assumption(&e.id, "confirmed", &text);
        }
        let corrects = text.starts_with("activity:") || text.starts_with("commit:");
        if modes::gated_if(ui, &gate, corrects, egui::Button::new("Correct"))
            .on_hover_text("Done, corrected by the activity:<n> or commit:<sha> typed")
            .clicked()
        {
            ws.resolve_assumption(&e.id, "corrected", &text);
        }
        let reject = ws.control("annotation.reject");
        if modes::gated_if(ui, &reject, some, egui::Button::new("Reject"))
            .on_hover_text("Wrong, and not corrected: the reason is what is typed")
            .clicked()
        {
            ws.reject_annotation(&e.id, text.clone());
        }
    });
}
