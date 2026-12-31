//! The Assumptions tile (design 1087, ryucad 35.F): uncertainty marks,
//! filtered by status (open by default), newest first, each with what
//! was assumed, what would confirm it, what it is about, its trail and its
//! verdict; Show frames its pins, Previous and Next walk the open ones.
//! Claim, Confirm, Correct and Reject are annotation writes, not drawn in
//! View; what was typed is kept.

use crate::core::annotations::{Entry, MarkShow, Pin};
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::Icon;
use crate::ui::modes::{self, allowed};
use crate::ui::style;
use crate::ui::view::{View, feature_body};
use eframe::egui::{self, RichText};
use ryu_app::panel::entries::Entries;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Badge, Pairs};
use std::collections::BTreeMap;

/// What the tile keeps between frames: its entries' heights, and the table
/// of what each one drawn is about, for the annotations' and the model's
/// counters.
#[derive(Debug, Default)]
pub struct Lines {
    pub entries: Entries,
    about: BTreeMap<String, Kept<(u64, u64)>>,
}

/// A trail longer than this is folded away.
const TRAIL: usize = 3;

pub fn assumptions(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Lines) {
    if let Some(step) = panel::section(ui, |ui| top(ui, ws))
        && let Some(id) = ws.annotations.walk(step)
    {
        view.show_assumption(ws, &id);
    }
    let a = &ws.annotations;
    let shown = a.assumptions(a.assumption_show);
    let ids: Vec<String> = shown.iter().map(|e| e.id.clone()).collect();
    if ids.is_empty() {
        panel::empty(
            ui,
            Icon::QUESTION,
            "No uncertainty marks",
            "Agents mark what they haven't confirmed: --assume on a write, or ryucad assume.",
            Some("ryucad annotations list --kind assumption --open"),
            |_| {},
        );
        return;
    }
    let chosen = a.chosen_assumption.clone();
    let Lines { entries, about } = kept;
    about.retain(|id, _| ws.annotations.all.contains_key(id));
    entries.show(ui, &ids, chosen.as_deref(), |ui, id| {
        if let Some(e) = ws.annotations.all.get(id).cloned() {
            one(ui, ws, view, &e, about.entry(e.id.clone()).or_default());
        }
    });
}

/// Which marks to list, and Previous and Next: the step asked for.
fn top(ui: &mut egui::Ui, ws: &mut Workspace) -> Option<i64> {
    let open = ws.annotations.open_assumptions().len();
    let mut walk = None;
    ui.horizontal_wrapped(|ui| {
        let show = &mut ws.annotations.assumption_show;
        let name = ui.label("Show").id;
        egui::ComboBox::from_id_salt("status")
            .selected_text(show.title())
            .width(100.0)
            .show_ui(ui, |ui| {
                for s in MarkShow::EVERY {
                    ui.selectable_value(show, s, s.title());
                }
            })
            .response
            .labelled_by(name);
        for (label, step) in [("Previous", -1), ("Next", 1)] {
            if (ui.add_enabled(open > 0, egui::Button::new(label))).clicked() {
                walk = Some(step);
            }
        }
        ui.weak(format!("{open} open"));
    });
    walk
}

fn pin_words(ws: &Workspace, p: &Pin) -> String {
    match (&p.reference, &p.feature, &p.param) {
        (Some(r), _, _) => ws.model.said(r),
        (None, Some(f), _) => match &p.field {
            Some(x) => format!("feature {f} {x}"),
            None => format!("feature {f}"),
        },
        (None, None, Some(n)) if p.part.is_empty() => format!("parameter {n}"),
        (None, None, Some(n)) => format!("parameter {n} of {}", p.part),
        (None, None, None) => format!("a point on {}", p.part),
    }
}

fn one(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    view: &mut View,
    e: &Entry,
    kept: &mut Kept<(u64, u64)>,
) {
    let Some(m) = &e.assumption else {
        return;
    };
    let state = match (e.status.as_str(), m.verdict.as_deref(), &e.claimed_by) {
        ("done", Some(v), _) => v.to_owned(),
        ("in_progress", _, Some(c)) => format!("claimed by {c}"),
        (s, _, _) => s.replace('_', " "),
    };
    let badge = Badge {
        text: "?",
        fill: style::color32(style::ASSUMPTION),
        ink: egui::Color32::BLACK,
    };
    panel::badged(ui, badge, &e.by, &state);
    panel::section(ui, |ui| {
        ui.add(egui::Label::new(RichText::new(&e.comment).strong()).wrap());
        let pairs = Pairs::new(ui);
        pairs.text(ui, "Would confirm", &m.confirm);
        if let Some(ev) = &m.evidence {
            pairs.text(ui, "Evidence", ev);
        }
        let mut warn = |text: &str, why: String| {
            let colour = ui.visuals().warn_fg_color;
            ui.colored_label(colour, text).on_hover_text(why);
        };
        if m.evidence_failing {
            let why = "The saved measurement that confirmed it doesn't pass now.";
            warn("Evidence failing", why.to_owned());
        }
        if !e.outdated.is_empty() {
            warn("Outdated", e.outdated.join("\n"));
        }
    });
    about(ui, ws, view, e, kept);
    let trail: Vec<(Tone, String)> = (m.trail.iter())
        .map(|s| {
            let words = match s.words.as_str() {
                "" => String::new(),
                w => format!(": {w}"),
            };
            let what = s.status.replace('_', " ");
            (Tone::Weak, format!("{what} by {} at {}{words}", s.by, s.at))
        })
        .collect();
    match trail.len() {
        0..=TRAIL => form::words(ui, &trail),
        n => {
            let title = ("Trail", n.to_string());
            let title = (title.0, title.1.as_str());
            panel::fold(ui, "trail", None, title, false, |ui| {
                form::words(ui, &trail)
            });
        }
    }
    settle(ui, ws, view, e);
}

/// What it is about, a row each: pointed at, a face, an edge or a
/// feature's body is lit; its eye selects and frames it, or chooses the
/// feature. A parameter has nothing to show.
fn about(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    view: &mut View,
    e: &Entry,
    kept: &mut Kept<(u64, u64)>,
) {
    if e.pins.is_empty() {
        return;
    }
    kept.keep((ws.annotations.generation, ws.model.generation), || {
        let line = |p: &Pin| {
            let mut c = Cell::from(pin_words(ws, p));
            c.full = p.reference.clone();
            let mut l = Line::new([c]);
            // The reasons are `<ref>: why`.
            let at = p.reference.as_ref().map(|r| format!("{r}: "));
            let why = at.and_then(|at| e.outdated.iter().find(|o| o.starts_with(&at)));
            l.mark = why.map(|w| (Tone::Warning, w.clone()));
            l
        };
        e.pins.iter().map(line).collect()
    });
    let lights = |k: usize| {
        let p = &e.pins[k];
        p.reference.as_ref().or(p.feature.as_ref())
    };
    let columns = [Column::new("About", Kind::Name)];
    let eye = [Action {
        icon: Icon::EYE,
        name: &|k| format!("Show {}", pin_words(ws, &e.pins[k])),
        note: "Selects and frames it",
    }];
    let acts = |k: usize, _: usize| lights(k).map(|_| Icon::EYE).into();
    let table = Table::new("about", &columns).actions(&eye).acts(&acts);
    let seen = table.show(ui, kept);
    if let Some(r) = seen.pointed.and_then(lights) {
        (ws.hover).point(&ws.model, "assumptions", r.as_str(), 0, || vec![r.clone()]);
    }
    if let Some((k, _)) = seen.action {
        let p = &e.pins[k];
        if let Some(r) = &p.reference {
            ws.select(vec![r.clone()], ryucad::live::SelectMode::Replace);
            view.fit_entities(ws, std::slice::from_ref(r));
        } else if let Some(key) = p.feature.as_ref().and_then(|f| feature_body(ws, f)) {
            view.chosen = Some(key.clone());
            view.fit(ws, Some(&key));
        }
    }
}

/// The evidence typed, and the buttons that settle an open mark.
fn settle(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, e: &Entry) {
    let gates = ["annotation.resolve", "annotation.reject"].map(|m| ws.control(m));
    let edit = e.is_open() && gates.iter().all(allowed);
    let mut text = String::new();
    if edit {
        let typed = &mut ws.annotations.assumption_ui;
        let typed = typed.entry(e.id.clone()).or_default();
        panel::section(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(typed)
                    .hint_text("Evidence or reason: measure:<id>, commit:<sha>, a URL or words")
                    .desired_width(f32::INFINITY),
            )
            .accessible_name(format!("Evidence for {}", e.comment));
        });
        text = typed.trim().to_owned();
    }
    panel::buttons(ui, |ui| {
        if edit {
            let some = !text.is_empty();
            let corrects = text.starts_with("activity:") || text.starts_with("commit:");
            let [resolve, reject] = &gates;
            let mut press = |gate, ok, button, does: &str, needs: &str| {
                modes::gated_if(ui, gate, ok, button)
                    .on_hover_text(does)
                    .on_disabled_hover_text(needs)
                    .clicked()
            };
            if press(
                resolve,
                some,
                ryu_app::buttons::main(some, "Confirm"),
                "Done, confirmed by what is typed (a saved measurement must pass)",
                "Type what confirms it: measure:<id>, commit:<sha>, a URL or words",
            ) {
                ws.resolve_assumption(&e.id, "confirmed", &text);
            }
            if press(
                resolve,
                corrects,
                egui::Button::new("Correct"),
                "Done, corrected by the activity:<n> or commit:<sha> typed",
                "Type what corrected it: activity:<n> or commit:<sha>",
            ) {
                ws.resolve_assumption(&e.id, "corrected", &text);
            }
            if press(
                reject,
                some,
                egui::Button::new("Reject"),
                "Wrong, and not corrected: the reason is what is typed",
                "Type why it is wrong",
            ) {
                ws.reject_annotation(&e.id, text.clone());
            }
        }
        let claim = ws.control("annotation.claim");
        if e.is_open()
            && e.claimed_by.is_none()
            && allowed(&claim)
            && modes::button(ui, ws, "annotation.claim", "Claim").clicked()
        {
            ws.claim_annotation(&e.id);
        }
        let show = ui.button("Show").on_hover_text("Frames what it is about");
        if show
            .accessible_name(format!("Show {}", e.comment))
            .clicked()
        {
            view.show_assumption(ws, &e.id);
        }
    });
}
