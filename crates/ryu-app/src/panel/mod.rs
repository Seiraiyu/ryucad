//! The pieces a side panel is built from (design 1835, The shared panel
//! pieces): a section's heading ([`strip`]), one of a list ([`choice`]),
//! labels and values ([`Pairs`]), a [`table`], a [`slider`] with its ends named, the
//! [`buttons`] at a section's foot, and what an [`empty`] panel says.
//! They hold the design's rules: plain text is never clickable, text too
//! long for its place ends in `…` and shows in full on hover, and every
//! control has a spoken name and works from the keyboard. Nothing here
//! names a product.

use crate::icon::{self, Icon, Ink};
use crate::style::{Palette, palette, rgb};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, FontId, Galley, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, vec2,
};
use std::sync::Arc;

pub mod table;

/// How high every row is, in points.
pub const ROW: f32 = 24.0;
/// The room beside a panel's contents.
pub const SIDE: f32 = 10.0;
/// The size of a panel's text.
const TEXT: f32 = 12.0;

/// `text` on one line at most `width` wide, ending in `…` if it had to be
/// shortened (`Galley::elided`).
fn line(ui: &Ui, text: &str, bold: bool, colour: Color32, width: f32) -> Arc<Galley> {
    let font = FontId::proportional(TEXT);
    let format = if bold {
        crate::fonts::bold(font, colour)
    } else {
        egui::TextFormat::simple(font, colour)
    };
    let mut job = LayoutJob::single_section(text.to_owned(), format);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Paints `g` from `x`, in the middle of `rect`'s height.
fn put(ui: &Ui, rect: Rect, x: f32, g: Arc<Galley>) {
    let at = egui::pos2(x, rect.center().y - g.size().y / 2.0);
    ui.painter().galley(at, g, Color32::PLACEHOLDER);
}

/// The ring round what has the keyboard.
fn ring(ui: &Ui, r: &Response, rect: Rect, p: &Palette) {
    if r.has_focus() {
        ui.painter().rect_stroke(
            rect,
            3.0,
            Stroke::new(1.5, rgb(p.focus)),
            StrokeKind::Inside,
        );
    }
}

/// A section's heading across the panel: an icon, `title`, and a count or
/// a name at the right, which is shortened before the title is. Pressing
/// it does nothing.
pub fn strip(ui: &mut Ui, icon: Option<Icon>, title: &str, right: &str) -> Response {
    let p = palette(ui);
    let said = match right {
        "" => title.to_owned(),
        _ => format!("{title}, {right}"),
    };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, &said));
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let edge = Stroke::new(1.0, rgb(p.strip_border));
    ui.painter().rect_filled(rect, 0.0, rgb(p.strip));
    ui.painter().hline(rect.x_range(), rect.top() + 0.5, edge);
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, edge);
    let ink = rgb(p.strip_text);
    let (mut x, end) = (rect.left() + SIDE, rect.right() - SIDE);
    if let Some(i) = icon {
        let at = egui::pos2(x + 8.0, rect.center().y);
        let at = Rect::from_center_size(at, egui::Vec2::splat(16.0));
        icon::paint(ui.painter(), at, i, &p, ink);
        x += 22.0;
    }
    let title = line(ui, title, true, ink, end - x);
    let after = x + title.size().x + 8.0;
    let mut short = title.elided;
    put(ui, rect, x, title);
    if !right.is_empty() {
        let g = line(ui, right, false, ink, end - after);
        short |= g.elided;
        put(ui, rect, end - g.size().x, g);
    }
    if short { r.on_hover_text(said) } else { r }
}

/// Strips and sections one under another, with nothing between them.
pub fn stack<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.spacing_mut().item_spacing.y = 0.0;
    add(ui)
}

/// What a section holds between its strip and the next: `add`, with room
/// round it.
pub fn section<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(SIDE as i8, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            // The look's own spacing again, inside a [`stack`].
            ui.spacing_mut().item_spacing = ui.ctx().global_style().spacing.item_spacing;
            add(ui)
        })
        .inner
}

/// The row of buttons at a section's foot, on more lines in a narrow
/// panel.
pub fn buttons<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    section(ui, |ui| ui.horizontal_wrapped(add).inner)
}

/// One of a [`choice`]'s rows.
#[derive(Clone, Copy, Debug, Default)]
pub struct Item<'a> {
    pub name: &'a str,
    pub on: bool,
    /// Why it can't be chosen: greyed, and said on hover.
    pub refused: Option<&'a str>,
}

/// Picks one of a list: a row each, with a round marker, the chosen one
/// filled. Returns the one just picked.
pub fn choice<'a>(ui: &mut Ui, items: impl IntoIterator<Item = Item<'a>>) -> Option<usize> {
    let p = palette(ui);
    let mut picked = None;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        for (k, i) in items.into_iter().enumerate() {
            if one(ui, &p, i).clicked() && i.refused.is_none() {
                picked = Some(k);
            }
        }
    });
    picked
}

fn one(ui: &mut Ui, p: &Palette, i: Item) -> Response {
    let ok = i.refused.is_none();
    let sense = if ok { Sense::click() } else { Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), sense);
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::Role::RadioButton, ok && ui.is_enabled(), i.on, i.name)
    });
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let (fill, ink) = match (i.on, ok) {
        (true, _) => (Some(p.select_bg), p.select_fg),
        (false, true) if r.hovered() => (Some(p.hover), p.text),
        (false, true) => (None, p.text),
        (false, false) => (None, p.text_weak),
    };
    if let Some(f) = fill {
        ui.painter().rect_filled(rect, 3.0, rgb(f));
    }
    let at = egui::pos2(rect.left() + 14.0, rect.center().y);
    if i.on {
        // High contrast's chosen fill is its accent: the marker takes the
        // text's colour there.
        let dot = if p.accent == p.select_bg {
            p.select_fg
        } else {
            p.accent
        };
        let paint = ui.painter();
        paint.circle_stroke(at, 4.5, Stroke::new(4.0, rgb(dot)));
    } else {
        let edge = Stroke::new(1.5, rgb(p.text_weak));
        ui.painter().circle_stroke(at, 5.75, edge);
    }
    let x = at.x + 14.0;
    let g = line(ui, i.name, i.on, rgb(ink), rect.right() - 8.0 - x);
    let short = g.elided;
    put(ui, rect, x, g);
    ring(ui, &r, rect, p);
    match i.refused {
        Some(why) => r.on_hover_text(why),
        None if short => r.on_hover_text(i.name),
        None => r,
    }
}

/// Labels and values in two columns, each a call.
pub struct Pairs {
    /// How wide the labels' column is.
    label: f32,
}

impl Pairs {
    /// As wide as `ui`: the labels take at most two fifths of it.
    pub fn new(ui: &Ui) -> Pairs {
        Pairs {
            label: (ui.available_width() * 0.4).min(104.0),
        }
    }

    /// A value that is only read.
    pub fn text(&self, ui: &mut Ui, label: &str, value: &str) -> Response {
        self.row(ui, label, false, |ui| {
            let value = RichText::new(value).monospace().size(TEXT);
            ui.add(egui::Label::new(value).truncate())
        })
    }

    /// A value to edit: `add` draws its field and names it. One `changed`
    /// but not applied has a dot by its label and an edge in the accent.
    pub fn field(
        &self,
        ui: &mut Ui,
        label: &str,
        changed: bool,
        add: impl FnOnce(&mut Ui) -> Response,
    ) -> Response {
        let r = self.row(ui, label, changed, add);
        if changed {
            let edge = Stroke::new(1.5, rgb(palette(ui).accent));
            let round = ui.visuals().widgets.inactive.corner_radius;
            ui.painter()
                .rect_stroke(r.rect, round, edge, StrokeKind::Inside);
        }
        r
    }

    fn row(
        &self,
        ui: &mut Ui,
        label: &str,
        dot: bool,
        add: impl FnOnce(&mut Ui) -> Response,
    ) -> Response {
        let p = palette(ui);
        ui.horizontal(|ui| {
            let (rect, r) = ui.allocate_exact_size(vec2(self.label, ROW), Sense::hover());
            let mut x = rect.left();
            if dot {
                let at = egui::pos2(x + 2.5, rect.center().y);
                ui.painter().circle_filled(at, 2.5, rgb(p.accent));
                x += 9.0;
            }
            let g = line(ui, label, false, rgb(p.text_weak), rect.right() - x);
            let short = g.elided;
            put(ui, rect, x, g);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
            if short {
                r.on_hover_text(label);
            }
            add(ui)
        })
        .inner
    }
}

/// A mark over a [`slider`]'s track, where it is and how it is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub at: f64,
    pub colour: Color32,
    pub width: f32,
}

/// A slider's words and marks.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ends<'a> {
    pub from: &'a str,
    pub to: &'a str,
    /// Its value as it is read, at the right.
    pub value: &'a str,
    /// Its name for screen readers and tests.
    pub spoken: &'a str,
    pub marks: &'a [Mark],
}

/// Where fraction `f` sits across a slider that fills `rect`, as
/// [`slider`] draws it.
fn along(rect: Rect, f: f64) -> f32 {
    let half = rect.height() / 2.5;
    let (a, b) = (rect.left() + half, rect.right() - half);
    a + (b - a) * f.clamp(0.0, 1.0) as f32
}

/// A slider from 0 to 1 across the panel, between its ends' names. The
/// response is the slider's own: `changed`, `dragged`, `drag_stopped`.
pub fn slider(ui: &mut Ui, f: &mut f64, ends: Ends) -> Response {
    let p = palette(ui);
    ui.horizontal(|ui| {
        let ink = rgb(p.text);
        let word = |ui: &mut Ui, text: &str, bold: bool, wide: f32| {
            let g = line(ui, text, bold, ink, f32::INFINITY);
            let (rect, r) = ui.allocate_exact_size(vec2(g.size().x.max(wide), ROW), Sense::hover());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
            put(ui, rect, rect.right() - g.size().x, g);
        };
        word(ui, ends.from, false, 0.0);
        // The value keeps the room its longest needs, so the track doesn't
        // move as it changes.
        let value = line(ui, "100%", true, ink, f32::INFINITY).size().x;
        let value = value.max(line(ui, ends.value, true, ink, f32::INFINITY).size().x);
        let to = line(ui, ends.to, false, ink, f32::INFINITY).size().x;
        let gaps = 2.0 * ui.spacing().item_spacing.x;
        let room = (ui.available_width() - to - value - gaps).max(40.0);
        let r = ui
            .scope(|ui| {
                // egui moves it; this draws it.
                let s = ui.spacing_mut();
                s.slider_width = room;
                let w = &mut ui.visuals_mut().widgets;
                for v in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                    v.bg_fill = Color32::TRANSPARENT;
                    v.fg_stroke = Stroke::NONE;
                    v.bg_stroke = Stroke::NONE;
                }
                ui.add(egui::Slider::new(f, 0.0..=1.0).show_value(false))
            })
            .inner;
        r.widget_info(|| {
            let mut i = egui::WidgetInfo::slider(ui.is_enabled(), *f, ends.spoken);
            i.current_text_value = Some(ends.value.to_owned());
            i
        });
        if ui.is_rect_visible(r.rect) {
            let (y, tool) = (r.rect.center().y, rgb(p.tool));
            let track = Rect::from_x_y_ranges(r.rect.x_range(), y - 2.5..=y + 2.5);
            ui.painter().rect_filled(track, 2.5, tool);
            for m in ends.marks {
                let x = along(r.rect, m.at);
                let edge = Stroke::new(m.width, m.colour);
                ui.painter().vline(x, r.rect.y_range(), edge);
            }
            let at = egui::pos2(along(r.rect, *f), y);
            let edge = match r.has_focus() {
                true => Stroke::new(3.0, rgb(p.focus)),
                false => Stroke::new(2.5, tool),
            };
            ui.painter().circle(at, 6.75, rgb(p.raised), edge);
        }
        word(ui, ends.to, false, 0.0);
        word(ui, ends.value, true, value);
        r
    })
    .inner
}

/// A monospace chip: a reference, a code.
pub fn chip(ui: &mut Ui, text: &str) -> Response {
    egui::Frame::new()
        .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
        .corner_radius(ui.visuals().widgets.inactive.corner_radius)
        .inner_margin(egui::Margin::symmetric(4, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).monospace().size(12.0))
        })
        .inner
}

/// What a panel with nothing to show says (design 199, Empty states):
/// what would fill it, how, and where an agent's CLI line fills it, that
/// line to copy. `more` adds a control (Releases' Set up PDM).
pub fn empty(
    ui: &mut Ui,
    glyph: Icon,
    what: &str,
    how: &str,
    cli: Option<&str>,
    more: impl FnOnce(&mut Ui),
) {
    ui.vertical_centered(|ui| {
        ui.add_space(16.0);
        // An outline: nothing is here yet.
        let weak = ui.visuals().weak_text_color();
        icon::show(ui, glyph, 28.0, Ink::Flat(weak));
        ui.add_space(4.0);
        ui.label(what);
        ui.weak(how);
        if let Some(cli) = cli {
            ui.horizontal(|ui| {
                // Centred as one: the line and its Copy.
                let w = ui.fonts_mut(|f| {
                    f.layout_no_wrap(cli.to_owned(), FontId::monospace(12.0), Color32::WHITE)
                        .size()
                        .x
                }) + 30.0;
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                chip(ui, cli);
                if icon::button(ui, Icon::COPY, 14.0, "Copy", "Copy", false, Ok(())).clicked() {
                    ui.ctx().copy_text(cli.to_owned());
                }
            });
        }
        more(ui);
    });
}

#[cfg(test)]
mod tests;
