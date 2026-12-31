//! The Annotations tile (design 374, In the app): the project's
//! annotations, open ones first, each with its author's colour, number,
//! comment, what it pins and its marks touch, status, outdated and stale
//! marks, replies and resolution; filtered by status, mine and part. Show
//! restores its view and compares against its change. Reply in Annotate or
//! Direct edit; Edit and Delete for its author while it is open and
//! unclaimed; Apply change in Direct edit. What the window's mode refuses
//! isn't drawn, and what was typed is kept.

use crate::core::annotations::{Entry, Show};
use crate::core::modes::Mode;
use crate::core::workspace::Workspace;
use crate::ui::icon::Icon;
use crate::ui::modes::{self, allowed};
use crate::ui::style;
use crate::ui::view::View;
use eframe::egui::{self, RichText};
use ryu_app::panel::entries::Entries;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::panel::{self, Badge};
use std::collections::BTreeMap;

/// What the tile keeps between frames: its entries' heights, and the pins'
/// table of each one drawn, for the annotations' and the model's counters.
#[derive(Debug, Default)]
pub struct Lines {
    pub entries: Entries,
    pins: BTreeMap<String, Kept<(u64, u64)>>,
}

pub fn annotations(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Lines) {
    panel::section(ui, |ui| filters(ui, ws));
    let me = ws.my_name().to_owned();
    let a = &ws.annotations;
    let shown = a.shown(&a.annotation_filter, &me);
    let ids: Vec<String> = shown.iter().map(|e| e.id.clone()).collect();
    if ids.is_empty() {
        panel::empty(
            ui,
            Icon::CHAT_CIRCLE_TEXT,
            "No annotations",
            "In Annotate, right-click the model and choose Annotate… to ask the agent for a change.",
            Some("ryucad annotations list --open"),
            |_| {},
        );
        return;
    }
    let numbers = a.numbers();
    let chosen = a.chosen_annotation.clone();
    let Lines { entries, pins } = kept;
    pins.retain(|id, _| ws.annotations.all.contains_key(id));
    entries.show(ui, &ids, chosen.as_deref(), |ui, id| {
        // The one drawn: a thousand aren't copied for the few in view.
        let Some(e) = ws.annotations.all.get(id).cloned() else {
            return;
        };
        let pins = pins.entry(e.id.clone()).or_default();
        one(ui, ws, view, &e, numbers.get(id).copied(), &me, pins);
    });
}

fn filters(ui: &mut egui::Ui, ws: &mut Workspace) {
    ui.horizontal_wrapped(|ui| {
        let f = &mut ws.annotations.annotation_filter;
        let shows = [
            (Show::Open, "Open"),
            (Show::All, "All"),
            (Show::Done, "Done"),
            (Show::Rejected, "Rejected"),
        ];
        let now = shows.iter().find(|(s, _)| *s == f.show);
        let name = ui.label("Show").id;
        egui::ComboBox::from_id_salt("show")
            .selected_text(now.map_or("", |(_, t)| t))
            .width(74.0)
            .show_ui(ui, |ui| {
                for (s, t) in shows {
                    ui.selectable_value(&mut f.show, s, t);
                }
            })
            .response
            .labelled_by(name);
        ui.checkbox(&mut f.mine, "Mine");
        let parts: Vec<String> = ws.model.listed.keys().cloned().collect();
        egui::ComboBox::from_id_salt("part")
            .selected_text(f.part.clone().unwrap_or_else(|| "Any part".into()))
            .width(86.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut f.part, None, "Any part");
                for p in parts {
                    ui.selectable_value(&mut f.part, Some(p.clone()), p);
                }
            })
            .response
            .on_hover_text("Only those on this part");
    });
}

/// A button of an entry's, not drawn where the mode refuses it; whether it
/// was pressed.
fn offered(ui: &mut egui::Ui, ws: &Workspace, method: &str, text: &str) -> bool {
    allowed(&ws.control(method)) && modes::button(ui, ws, method, text).clicked()
}

/// A short line about an entry, what more there is to say on hover.
fn told(ui: &mut egui::Ui, tone: Tone, text: impl Into<String>, more: &str) {
    let v = ui.visuals();
    let colour = match tone {
        Tone::Warning => v.warn_fg_color,
        _ => v.weak_text_color(),
    };
    let r = ui.add(egui::Label::new(RichText::new(text).color(colour)).wrap());
    if !more.is_empty() {
        r.on_hover_text(more);
    }
}

fn one(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    view: &mut View,
    e: &Entry,
    number: Option<usize>,
    me: &str,
    pins: &mut Kept<(u64, u64)>,
) {
    let chosen = ws.annotations.chosen_annotation.as_deref() == Some(e.id.as_str());
    let tag = number.map_or_else(|| "·".to_owned(), |n| format!("#{n}"));
    let badge = Badge {
        text: &tag,
        fill: style::color32(style::participant(&e.by)),
        ink: egui::Color32::WHITE,
    };
    let state = match &e.claimed_by {
        Some(c) if e.status == "in_progress" => format!("claimed by {c}"),
        _ => e.status.replace('_', " "),
    };
    let r = panel::badged(ui, badge, &e.by, &state);
    // Named for a screen reader: who, its state and what (#749).
    let spoken = e.spoken(number);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, &spoken));
    panel::section(ui, |ui| {
        words(ui, ws, e);
        facts(ui, e);
    });
    pinned(ui, ws, view, e, pins);
    if !e.replies.is_empty() || e.resolution.is_some() {
        panel::section(ui, |ui| said(ui, e));
    }
    let reply = e.is_open() && allowed(&ws.control("annotation.reply"));
    if reply {
        panel::section(ui, |ui| {
            let typed = &mut ws.annotations.annotation_ui.replies;
            // Named for a screen reader (#781): a hint is only a
            // placeholder.
            let name = number.map_or_else(
                || "Reply to this annotation".to_owned(),
                |n| format!("Reply to #{n}"),
            );
            ui.add(
                egui::TextEdit::singleline(typed.entry(e.id.clone()).or_default())
                    .hint_text("Reply")
                    .desired_width(f32::INFINITY),
            )
            .accessible_name(name);
        });
    }
    panel::buttons(ui, |ui| buttons(ui, ws, e, &tag, chosen, me));
}

/// Its comment, or the box it is edited in.
fn words(ui: &mut egui::Ui, ws: &mut Workspace, e: &Entry) {
    let editing = ws.annotations.annotation_ui.editing.clone();
    let editing = editing.filter(|(id, _)| *id == e.id);
    match editing.filter(|_| allowed(&ws.control("annotation.edit"))) {
        Some((id, mut text)) => {
            ui.add(egui::TextEdit::multiline(&mut text).desired_width(f32::INFINITY));
            ui.horizontal(|ui| {
                let now = if modes::button(ui, ws, "annotation.edit", "Save").clicked() {
                    ws.edit_annotation(&id, text);
                    None
                } else if ui.button("Cancel").clicked() {
                    None
                } else {
                    Some((id, text))
                };
                ws.annotations.annotation_ui.editing = now;
            });
        }
        None => {
            ui.add(egui::Label::new(&e.comment).wrap());
        }
    }
}

/// What is known of it, a short line each.
fn facts(ui: &mut egui::Ui, e: &Entry) {
    if let Some(c) = &e.claimed_by
        && e.status != "in_progress"
    {
        told(ui, Tone::Weak, format!("Claimed by {c}"), "");
    }
    let why: Vec<String> = (e.outdated.iter().chain(&e.outdated_marks))
        .cloned()
        .collect();
    if !why.is_empty() {
        told(ui, Tone::Warning, "Outdated", &why.join("\n"));
    }
    if e.stale {
        let why = "A file its change touches has moved since it was suggested.";
        told(ui, Tone::Warning, "Stale", why);
    }
    // Redline marks (design 423).
    let marks = match e.mark_count() {
        0 => None,
        1 => Some("1 redline mark".to_owned()),
        n => Some(format!("{n} redline marks")),
    };
    if let Some(m) = marks {
        told(
            ui,
            Tone::Weak,
            m,
            "Show restores its view and draws its marks.",
        );
    }
    if let Some(m) = &e.change {
        let applied = if e.applied { " (applied)" } else { "" };
        told(ui, Tone::Weak, format!("Suggests {m}{applied}"), "");
    }
}

/// What it pins, then what its marks touch, a row each: pointed at, it is
/// lit in the model, and its eye selects and frames it. One that no longer
/// resolves has an amber mark and says why.
fn pinned(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    view: &mut View,
    e: &Entry,
    kept: &mut Kept<(u64, u64)>,
) {
    let rows = e.touches();
    if rows.is_empty() {
        return;
    }
    kept.keep((ws.annotations.generation, ws.model.generation), || {
        let line = |t: &crate::core::annotations::Touch| {
            let text = match &t.reference {
                Some(r) => Cell::from(ws.model.said(r)).full(r),
                None => Cell::from(format!("a point on {}", t.part)),
            };
            let by = if t.mark { "a mark" } else { "a pin" };
            let mut l = Line::new([text, Cell::from(by).tone(Tone::Weak)]);
            l.said = Some(
                t.reference
                    .clone()
                    .unwrap_or_else(|| l.cells[0].text.clone()),
            );
            l.mark = t.why.clone().map(|w| (Tone::Warning, w));
            l
        };
        rows.iter().map(line).collect()
    });
    let marked = rows.iter().any(|t| t.mark);
    let columns = [
        Column::new("Pins", Kind::Name),
        Column::new("By", Kind::Text),
    ];
    let columns = if marked { &columns[..] } else { &columns[..1] };
    let name = |k: usize| format!("Show {}", rows[k].reference.as_deref().unwrap_or_default());
    let eye = [Action {
        icon: Icon::EYE,
        name: &name,
        note: "Selects and frames it",
    }];
    let acts = |k: usize, _: usize| rows[k].reference.as_ref().map(|_| Icon::EYE).into();
    let table = Table::new("pins", columns).actions(&eye).acts(&acts);
    let seen = table.show(ui, kept);
    if let Some(r) = seen.pointed.and_then(|k| rows[k].reference.as_ref()) {
        (ws.hover).point(&ws.model, "annotations", r.as_str(), 0, || vec![r.clone()]);
    }
    if let Some(r) = seen.action.and_then(|(k, _)| rows[k].reference.as_ref()) {
        ws.select(vec![r.clone()], ryucad::live::SelectMode::Replace);
        view.fit_entities(ws, std::slice::from_ref(r));
    }
}

/// Its replies, each by a dot in its author's colour, and how it ended.
fn said(ui: &mut egui::Ui, e: &Entry) {
    for r in &e.replies {
        ui.horizontal_wrapped(|ui| {
            let (dot, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
            let colour = style::color32(style::participant(&r.by));
            ui.painter().circle_filled(dot.center(), 4.0, colour);
            ui.strong(&r.by);
            ui.label(&r.text);
        });
    }
    if let Some(r) = &e.resolution {
        let what = match e.status.as_str() {
            "done" => "Resolved",
            _ => "Rejected",
        };
        let note = r.note.as_ref().map(|n| format!(": {n}"));
        let note = note.unwrap_or_default();
        told(ui, Tone::Weak, format!("{what} by {}{note}", r.by), "");
    }
}

fn buttons(ui: &mut egui::Ui, ws: &mut Workspace, e: &Entry, tag: &str, chosen: bool, me: &str) {
    if ws.session.mode == Mode::Edit && e.change.is_some() && !e.applied && e.is_open() {
        let apply = ryu_app::buttons::main(true, "Apply change");
        if ui.add(apply).clicked() {
            ws.apply_annotation(&e.id);
        }
    }
    if e.is_open() && offered(ui, ws, "annotation.reply", "Reply") {
        let typed = &mut ws.annotations.annotation_ui.replies;
        let text = typed.get(&e.id).cloned().unwrap_or_default();
        if !text.trim().is_empty() {
            typed.remove(&e.id);
            ws.reply_annotation(&e.id, text);
        }
    }
    let (verb, tip) = match chosen {
        true => ("Stop showing", "Leaves its view and its change"),
        false => ("Show", "Restores its view, and compares with its change"),
    };
    let r = ui.button(verb).on_hover_text(tip);
    if r.accessible_name(format!("{verb} {tag}")).clicked() {
        ws.choose_annotation((!chosen).then_some(e.id.as_str()));
    }
    let open_mine = e.is_open() && e.by == me && e.claimed_by.is_none();
    if open_mine
        && ws.annotations.annotation_ui.editing.is_none()
        && offered(ui, ws, "annotation.edit", "Edit")
    {
        // With marks, the Markup bar reopens at its view with them.
        if e.mark_count() > 0 {
            if let Err(why) = ws.edit_markup(&e.id) {
                ws.assembly.drag_note = Some(why);
            }
        } else {
            ws.annotations.annotation_ui.editing = Some((e.id.clone(), e.comment.clone()));
        }
    }
    if (open_mine || !e.is_open()) && offered(ui, ws, "annotation.delete", "Delete") {
        ws.delete_annotation(&e.id);
    }
}

#[cfg(test)]
mod tests {
    use crate::ui::style::{Contrast, Look};
    use crate::ui::tiles::tree::mark_colours;
    use eframe::egui::Color32;

    /// WCAG 2.1's contrast ratio of two colours.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let ch = |c: u8| {
                let c = f32::from(c) / 255.0;
                if c <= 0.04045 {
                    c / 12.92
                } else {
                    ((c + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
        };
        let (la, lb) = (lum(a), lum(b));
        (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
    }

    /// #868: a tree's find match is read on the selection's fill, at least 4.5:1, in every look; the
    /// participant colour on studio dark's fill wasn't (1.03:1).
    #[test]
    fn text_on_the_selection_fill_is_the_selections_own() {
        let teal = Color32::from_rgb(71, 161, 156);
        for look in [Look::Drafting, Look::Graphite, Look::Studio] {
            for level in [Contrast::Normal, Contrast::High] {
                for dark in [false, true] {
                    let v = look.style_with(dark, level).visuals;
                    let bg = v.selection.bg_fill;
                    let (text, fill) = mark_colours(true, teal, &v);
                    assert_eq!(fill, bg);
                    assert!(
                        contrast(text, fill) >= 4.5,
                        "{look:?} {level:?} dark={dark}: find match"
                    );
                    assert_eq!(mark_colours(false, teal, &v), (teal, Color32::TRANSPARENT));
                }
            }
        }
        // What the issue measured: teal on studio dark's fill.
        let v = Look::Studio.style_with(true, Contrast::Normal).visuals;
        assert!(contrast(teal, v.selection.bg_fill) < 4.5);
    }
}
