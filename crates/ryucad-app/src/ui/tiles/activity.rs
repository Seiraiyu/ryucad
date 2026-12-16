//! The Activity tile: the live activity feed (design 199), drawn as
//! `design/app/layout.html`'s bottom tab: runs of one participant's
//! changes, newest first, each headed by who (in their colour), what they
//! say they are doing and their long request's progress; each change its
//! time, what it did, the features it touched as chips with Show, and
//! Undo or Redo where the log allows.

use crate::core::feed::{self, Who};
use crate::ui::app::Opened;
use crate::ui::icon::{self, Icon};
use crate::ui::panels::ago;
use crate::ui::style;
use eframe::egui::{self, RichText};

/// A line's height: a run's header or one entry, at `ui.scale` 1.0.
pub const LINE: f32 = 22.0;

pub fn activity(ui: &mut egui::Ui, o: &mut Opened) {
    let (mut undo, mut redo, mut show) = (None, None, None);
    let now = std::time::Instant::now();
    // The filter: everyone, or one participant (or outside changes).
    let mut only = o.ws.activity.feed_only.clone();
    ui.horizontal(|ui| {
        egui::ComboBox::from_label("Who")
            .selected_text(match &only {
                None => "everyone".to_owned(),
                Some(id) if id == "external" => "outside ryucad".to_owned(),
                Some(id) => {
                    o.ws.session
                        .people
                        .get(id)
                        .map_or(id.clone(), |p| p.name.clone())
                }
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut only, None, "everyone");
                for p in o.ws.session.people.all.values() {
                    ui.selectable_value(&mut only, Some(p.id.clone()), &p.name);
                }
                ui.selectable_value(&mut only, Some("external".to_owned()), "outside ryucad");
            });
    });
    o.ws.activity.feed_only = only;
    // Kept while nothing arrives (#1504).
    let feed = o.ws.activity.feed();
    let (undo_gate, redo_gate) = (o.ws.control("undo"), o.ws.control("redo"));
    if feed.runs.is_empty() {
        crate::ui::tiles::empty(
            ui,
            crate::ui::icon::Icon::CLOCK,
            "No changes yet",
            "What agents and people change in this project shows here as they do it, \
             each with Undo.",
            None,
            |_| {},
        );
        return;
    }
    // Every line is `LINE` high, so only those in view are laid out.
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        LINE,
        feed.lines.len(),
        |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for line in &feed.lines[range] {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), LINE),
                    egui::Sense::hover(),
                );
                let mut ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                ui.set_clip_rect(rect.intersect(ui.clip_rect()));
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                match *line {
                    feed::Line::Who(i) => {
                        let run = &feed.runs[i];
                        // Runs are set apart by a line above each but the
                        // first.
                        if i > 0 {
                            ui.painter().hline(
                                rect.x_range(),
                                rect.top() + 0.5,
                                ui.visuals().widgets.noninteractive.bg_stroke,
                            );
                        }
                        who(&mut ui, o, run, now);
                    }
                    feed::Line::Entry(i, j) => {
                        let row = &feed.runs[i].rows[j];
                        ui.add_sized(
                            [58.0, 18.0],
                            egui::Label::new(RichText::new(ago(row.time_ms)).weak().size(12.0)),
                        );
                        ui.label(&row.what);
                        let (chips, more) = row.shown_chips();
                        for c in chips {
                            if chip(&mut ui, c, row.features) {
                                show = Some(c.clone());
                            }
                        }
                        if more > 0 {
                            let r = ui.add(egui::Button::new(format!("+ {more} more")).small());
                            egui::Popup::menu(&r).show(|ui| {
                                egui::ScrollArea::vertical()
                                    .max_height(300.0)
                                    .show(ui, |ui| {
                                        for c in &row.chips {
                                            if chip(ui, c, row.features) {
                                                show = Some(c.clone());
                                                ui.close();
                                            }
                                        }
                                    });
                            });
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let small = |t| egui::Button::new(t).small();
                            if row.undo
                                && crate::ui::modes::gated(ui, &undo_gate, small("Undo")).clicked()
                            {
                                undo = Some(row.seq);
                            } else if row.redo
                                && crate::ui::modes::gated(ui, &redo_gate, small("Redo")).clicked()
                            {
                                redo = Some(row.seq);
                            }
                        });
                    }
                }
            }
        },
    );
    if let Some(s) = undo {
        o.ws.undo(Some(s));
    }
    if let Some(s) = redo {
        o.ws.redo(Some(s));
    }
    if let Some(c) = show {
        crate::ui::feedback::show(o, &[c]);
    }
}

/// A run's header: who (in their colour), what they say they are doing
/// and their long request's progress.
fn who(ui: &mut egui::Ui, o: &Opened, run: &feed::Run, now: std::time::Instant) {
    let (glyph, colour) = match &run.who {
        Who::Agent { id, .. } => (Icon::ROBOT, style::color32(style::participant(id))),
        Who::Human { id, .. } => (Icon::USER, style::color32(style::participant(id))),
        Who::External => (Icon::TERMINAL_WINDOW, ui.visuals().weak_text_color()),
    };
    let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
    ui.painter().circle_filled(dot.center(), 4.0, colour);
    icon::show(ui, glyph, 14.0, ui.visuals().text_color());
    ui.label(RichText::new(run.who.name()).strong());
    if let Some(id) = run.who.id() {
        let said =
            o.ws.session
                .people
                .get(id)
                .and_then(|p| p.status.as_ref().map(|(s, _)| s.clone()));
        let running =
            o.ws.progress
                .of(id, now)
                .map(|r| format!("running {}", r.short()));
        let words: Vec<String> = [said, running].into_iter().flatten().collect();
        if !words.is_empty() {
            ui.weak(words.join(" · "));
        }
    }
}

/// One chip; a feature's is clicked to show it. Whether it was.
fn chip(ui: &mut egui::Ui, c: &str, feature: bool) -> bool {
    let r = crate::ui::feedback::chip(ui, c);
    feature
        && r.interact(egui::Sense::click())
            .on_hover_text(format!("Show {c}"))
            .clicked()
}
