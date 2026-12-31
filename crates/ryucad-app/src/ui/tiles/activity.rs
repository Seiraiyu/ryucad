//! The Activity tile: the live activity feed (design 199):
//! runs of one participant's changes, newest first, each headed by who (a
//! dot in their colour), what they say they are doing and their long
//! request's progress; each change its time, what it did, the features it
//! touched as small buttons that show them, and an arrow that undoes or
//! redoes it where the log and the mode allow.

use crate::core::feed::{self, Who};
use crate::core::modes::Gate;
use crate::ui::app::Opened;
use crate::ui::icon::{self, Icon};
use crate::ui::modes::{allowed, note};
use crate::ui::panels::ago;
use crate::ui::style;
use eframe::egui::{self, RichText};
use ryu_app::panel::{self, ROW, SIDE};

pub fn activity(ui: &mut egui::Ui, o: &mut Opened) {
    let (mut undo, mut redo, mut show) = (None, None, None);
    let now = std::time::Instant::now();
    // The filter: everyone, or one participant (or outside changes).
    let mut only = o.ws.activity.feed_only.clone();
    panel::section(ui, |ui| {
        ui.horizontal(|ui| {
            let who = ui.label("Who");
            let shown = match &only {
                None => "Everyone".to_owned(),
                Some(id) if id == "external" => "outside ryucad".to_owned(),
                Some(id) => {
                    let p = o.ws.session.people.get(id);
                    p.map_or(id.clone(), |p| p.name.clone())
                }
            };
            egui::ComboBox::from_id_salt("activity who")
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut only, None, "Everyone");
                    for p in o.ws.session.people.all.values() {
                        ui.selectable_value(&mut only, Some(p.id.clone()), &p.name);
                    }
                    ui.selectable_value(&mut only, Some("external".to_owned()), "outside ryucad");
                })
                .response
                .labelled_by(who.id);
        });
    });
    o.ws.activity.feed_only = only;
    // Kept while nothing arrives (#1504).
    let feed = o.ws.activity.feed();
    if feed.runs.is_empty() {
        ryu_app::panel::empty(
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
    let gates = (o.ws.control("undo"), o.ws.control("redo"));
    // Every line is `ROW` high, so only those in view are laid out.
    ui.spacing_mut().item_spacing.y = 0.0;
    egui::ScrollArea::vertical().auto_shrink(false).show_rows(
        ui,
        ROW,
        feed.lines.len(),
        |ui, range| {
            for line in &feed.lines[range] {
                match *line {
                    feed::Line::Who(i) => who(ui, o, &feed.runs[i], now),
                    feed::Line::Entry(i, j) => {
                        let row = &feed.runs[i].rows[j];
                        match entry(ui, row, j, &gates) {
                            Some(Asked::Undo) => undo = Some(row.seq),
                            Some(Asked::Redo) => redo = Some(row.seq),
                            Some(Asked::Show(c)) => show = Some(c),
                            None => {}
                        }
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

/// What was asked of an entry.
#[derive(Clone, Debug, PartialEq)]
enum Asked {
    Undo,
    Redo,
    Show(String),
}

/// The `k`th entry of a run, `gates` those of undo and redo.
fn entry(ui: &mut egui::Ui, row: &feed::Row, k: usize, gates: &(Gate, Gate)) -> Option<Asked> {
    let mut asked = None;
    let size = egui::vec2(ui.available_width(), ROW);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let fill = panel::row_fill(ui, k, ui.rect_contains_pointer(rect));
    ui.painter().rect_filled(rect, 0.0, fill);
    let inner = rect.shrink2(egui::vec2(SIDE, 0.0));
    let end = icon::button_size(14.0);
    // Its arrow keeps its room, so what it did never runs under it.
    let left = egui::Rect::from_min_max(
        inner.min,
        egui::pos2(inner.right() - end.x - 4.0, inner.bottom()),
    );
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    let mut at = ui.new_child(egui::UiBuilder::new().max_rect(left).layout(layout));
    at.set_clip_rect(left.intersect(ui.clip_rect()));
    at.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
    let when = RichText::new(ago(row.time_ms)).weak().size(12.0);
    at.add_sized(
        [64.0, 18.0],
        egui::Label::new(when).halign(egui::Align::LEFT),
    );
    at.label(&row.what);
    let (chips, more) = row.shown_chips();
    for c in chips {
        if chip(&mut at, c, row.features) {
            asked = Some(Asked::Show(c.clone()));
        }
    }
    if more > 0 {
        let r = at.add(egui::Button::new(format!("+ {more} more")).small());
        egui::Popup::menu(&r).show(|ui| {
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    for c in &row.chips {
                        if chip(ui, c, row.features) {
                            asked = Some(Asked::Show(c.clone()));
                            ui.close();
                        }
                    }
                });
        });
    }
    if row.undone {
        at.weak("(undone)");
    }
    let (gate, glyph, verb, what) = match (row.undo, row.redo) {
        (true, _) => (&gates.0, Icon::ARROW_U_UP_LEFT, "Undo", Asked::Undo),
        (_, true) => (&gates.1, Icon::ARROW_U_UP_RIGHT, "Redo", Asked::Redo),
        _ => return asked,
    };
    if allowed(gate) {
        let name = format!("{verb}: {}", row.said());
        let tip = match note(gate) {
            "" => name.clone(),
            n => format!("{name}\n{n}"),
        };
        let min = egui::pos2(inner.right() - end.x, inner.center().y - end.y / 2.0);
        let b = egui::UiBuilder::new().max_rect(egui::Rect::from_min_size(min, end));
        let r =
            (ui.new_child(b)).scope(|ui| icon::button(ui, glyph, 14.0, &name, &tip, false, Ok(())));
        if r.inner.clicked() {
            asked = Some(what);
        }
    }
    asked
}

/// A run's header: who (in their colour), what they say they are doing
/// and their long request's progress.
fn who(ui: &mut egui::Ui, o: &Opened, run: &feed::Run, now: std::time::Instant) {
    let (glyph, colour) = match &run.who {
        Who::Agent { id, .. } => (Icon::ROBOT, style::color32(style::participant(id))),
        Who::Human { id, .. } => (Icon::USER, style::color32(style::participant(id))),
        Who::External => (Icon::TERMINAL_WINDOW, ui.visuals().weak_text_color()),
    };
    let words = run.who.id().map_or(String::new(), |id| {
        let person = o.ws.session.people.get(id);
        let said = person.and_then(|p| p.status.as_ref().map(|(s, _)| s.clone()));
        let running = o.ws.progress.of(id, now);
        let running = running.map(|r| format!("running {}", r.short()));
        let words: Vec<String> = [said, running].into_iter().flatten().collect();
        words.join(" · ")
    });
    panel::person(ui, colour, glyph, run.who.name(), &words);
}

/// One chip; a feature's is a button that shows it. Whether it was
/// pressed.
fn chip(ui: &mut egui::Ui, c: &str, feature: bool) -> bool {
    if !feature {
        panel::chip(ui, c);
        return false;
    }
    ui.add(egui::Button::new(c).small())
        .on_hover_text(format!("Show {c}"))
        .clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::modes::{Mode, control};
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn an_entrys_arrow_undoes_it_and_view_has_none() {
        let row = feed::Row {
            seq: 1,
            time_ms: 0,
            what: "edited".into(),
            chips: vec!["p/base".into()],
            features: true,
            undo: true,
            redo: false,
            undone: false,
        };
        let redo = feed::Row {
            undo: false,
            redo: true,
            undone: true,
            ..row.clone()
        };
        for mode in [Mode::View, Mode::Edit] {
            let gates = (control(mode, "undo"), control(mode, "redo"));
            let rows = [row.clone(), redo.clone()];
            let mut h = Harness::builder()
                .with_size(egui::vec2(400.0, 80.0))
                .with_context_setup(crate::ui::fonts::install)
                .build_ui_state(
                    move |ui, asked: &mut Vec<Asked>| {
                        for (k, r) in rows.iter().enumerate() {
                            asked.extend(ui.push_id(k, |ui| entry(ui, r, k, &gates)).inner);
                        }
                    },
                    Vec::new(),
                );
            h.run();
            h.get_by_label("(undone)");
            if mode == Mode::View {
                assert!(h.query_by_label("Undo: edited p/base").is_none());
                assert!(h.query_by_label("Redo: edited p/base").is_none());
                continue;
            }
            for name in ["Undo: edited p/base", "Redo: edited p/base"] {
                h.get_by_label(name).click();
                h.run();
            }
            h.get_all_by_label("p/base").next().unwrap().click();
            h.run();
            let show = Asked::Show("p/base".into());
            assert_eq!(h.state()[..], [Asked::Undo, Asked::Redo, show]);
        }
    }
}
