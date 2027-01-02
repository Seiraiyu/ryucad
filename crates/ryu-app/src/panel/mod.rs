//! The pieces a side panel is built from (design 1835, The shared panel
//! pieces): a section's heading ([`strip`]), one of a list ([`choice`]),
//! labels and values ([`Pairs`]), a [`table`], a [`slider`] with its ends named, the
//! [`buttons`] at a section's foot, and what an [`empty`] panel says.
//! They hold the design's rules: plain text is never clickable, text too
//! long for its place ends in `…` and shows in full on hover, and every
//! control has a spoken name and works from the keyboard. Nothing here
//! names a product.

use crate::icon::{self, Icon, Ink};
use crate::style::{ON_BACKGROUND, Palette, held, palette, rgb};
use egui::text::{LayoutJob, TextWrapping};
use egui::{
    Color32, FontId, Galley, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2,
};
use std::sync::Arc;

pub mod entries;
pub mod path;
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
    laid(ui, text, format, width)
}

/// [`line`] in the monospace font: a commit, a setting's name.
fn code(ui: &Ui, text: &str, colour: Color32, width: f32) -> Arc<Galley> {
    let format = egui::TextFormat::simple(FontId::monospace(TEXT), colour);
    laid(ui, text, format, width)
}

fn laid(ui: &Ui, text: &str, format: egui::TextFormat, width: f32) -> Arc<Galley> {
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

/// What a heading starts with, before its title.
enum Lead<'a> {
    None,
    Icon(Icon),
    Badge(Badge<'a>),
    Person(Color32, Icon),
}

/// A small sign at the start of a heading: an annotation's number in its
/// author's colour, an assumption's `?`. High contrast draws it as an
/// outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Badge<'a> {
    pub text: &'a str,
    pub fill: Color32,
    /// Its text's colour on `fill`.
    pub ink: Color32,
}

/// A section's heading across the panel: an icon, `title`, and a count or
/// a name at the right, which is shortened before the title is. Pressing
/// it does nothing.
pub fn strip(ui: &mut Ui, icon: Option<Icon>, title: &str, right: &str) -> Response {
    heading(ui, icon.map_or(Lead::None, Lead::Icon), title, right, 0.0)
}

/// A [`strip`] that starts with a badge.
pub fn badged(ui: &mut Ui, badge: Badge, title: &str, right: &str) -> Response {
    heading(ui, Lead::Badge(badge), title, right, 0.0)
}

/// A [`strip`] for someone's turn: a dot in their colour, and whether they
/// are a person or an agent.
pub fn person(ui: &mut Ui, colour: Color32, icon: Icon, name: &str, right: &str) -> Response {
    heading(ui, Lead::Person(colour, icon), name, right, 0.0)
}

/// A section that can be put away: a [`strip`] with a small arrow at its
/// right, and `add` below it while it is open. Only the arrow is pressed.
/// Whether it is open is kept, by `id`, while the window is.
pub fn fold<R>(
    ui: &mut Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    icon: Option<Icon>,
    (title, right): (&str, &str),
    open: bool,
    add: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    let id = ui.scope_id().with(("fold", id));
    let mut open = ui.data_mut(|d| *d.get_temp_mut_or(id, open));
    let (glyph, verb) = match open {
        true => (Icon::CARET_DOWN, "Close"),
        false => (Icon::CARET_RIGHT, "Open"),
    };
    let name = format!("{verb} {title}");
    if acting(ui, icon, (title, right), glyph, &name, &name) {
        open = !open;
        ui.data_mut(|d| d.insert_temp(id, open));
    }
    open.then(|| add(ui))
}

/// A [`strip`] with one small button at its right, `name` said for it:
/// whether it was pressed.
pub fn acting(
    ui: &mut Ui,
    icon: Option<Icon>,
    (title, right): (&str, &str),
    glyph: Icon,
    name: &str,
    tip: &str,
) -> bool {
    let id = ui.scope_id().with(("strip", title));
    let size = icon::button_size(14.0);
    let lead = icon.map_or(Lead::None, Lead::Icon);
    let rect = heading(ui, lead, title, right, size.x + 4.0).rect;
    let after = ui.cursor();
    let at = pos2(rect.right() - SIDE - size.x, rect.center().y - size.y / 2.0);
    let b = egui::UiBuilder::new().scope_id(id);
    let pressed = ui
        .scope_builder(b.max_rect(Rect::from_min_size(at, size)), |ui| {
            icon::button(ui, glyph, 14.0, name, tip, false, Ok(())).clicked()
        })
        .inner;
    ui.advance_cursor_after_rect(rect);
    debug_assert_eq!(ui.cursor().top(), after.top());
    pressed
}

fn heading(ui: &mut Ui, lead: Lead, title: &str, right: &str, room: f32) -> Response {
    let p = palette(ui);
    let badge = match lead {
        Lead::Badge(b) => format!("{} ", b.text),
        _ => String::new(),
    };
    let said = match right {
        "" => format!("{badge}{title}"),
        _ => format!("{badge}{title}, {right}"),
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
    let (mut x, end) = (rect.left() + SIDE, rect.right() - SIDE - room);
    let at = egui::pos2(x + 8.0, rect.center().y);
    match lead {
        Lead::None => {}
        Lead::Icon(i) => {
            let at = Rect::from_center_size(at, egui::Vec2::splat(16.0));
            icon::paint(ui.painter(), at, i, &p, ink);
            x += 22.0;
        }
        Lead::Person(colour, i) => {
            let dot = egui::pos2(x + 4.0, at.y);
            // Someone's colour may be too near the strip's, as olive on black.
            let colour = held(colour, rgb(p.strip), ON_BACKGROUND);
            ui.painter().circle_filled(dot, 4.0, colour);
            let sign = Rect::from_center_size(egui::pos2(x + 22.0, at.y), egui::Vec2::splat(14.0));
            icon::paint(ui.painter(), sign, i, &p, ink);
            x += 36.0;
        }
        Lead::Badge(b) => {
            let (fill, edge, ink) = match p.icon {
                Some(_) => (b.fill, Stroke::NONE, b.ink),
                None => (rgb(p.strip), Stroke::new(1.0, ink), ink),
            };
            let g = line(ui, b.text, true, ink, 60.0);
            let w = (g.size().x + 8.0).max(16.0);
            let at = Rect::from_min_size(pos2(x, at.y - 8.0), vec2(w, 16.0));
            ui.painter().rect(at, 8.0, fill, edge, StrokeKind::Inside);
            put(ui, rect, at.center().x - g.size().x / 2.0, g);
            x += w + 6.0;
        }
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

/// The edge round a field: the accent where what is typed in it isn't
/// applied, red where it can't be.
pub fn edge(ui: &Ui, field: &Response, typed: &table::Typed) {
    let p = palette(ui);
    let colour = match typed {
        table::Typed::Same => return,
        table::Typed::Changed => rgb(p.accent),
        table::Typed::Wrong(_) => rgb(p.danger),
    };
    let round = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_stroke(
        field.rect,
        round,
        Stroke::new(1.5, colour),
        StrokeKind::Inside,
    );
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
        self.row(ui, label, false, |ui, _| {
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
        let r = self.row(ui, label, changed, |ui, _| add(ui));
        if changed {
            edge(ui, &r, &table::Typed::Changed);
        }
        r
    }

    /// Where the values start, from the panel's text.
    pub fn values(&self, ui: &Ui) -> f32 {
        self.label + ui.spacing().item_spacing.x
    }

    /// `label`, with a dot when what it names was changed, and beside it
    /// whatever `add` draws; it is given the label's id to be labelled by.
    /// Labels are drawn with a capital and spaces for underscores, and said
    /// as they are.
    pub fn row<R>(
        &self,
        ui: &mut Ui,
        label: &str,
        dot: bool,
        add: impl FnOnce(&mut Ui, egui::Id) -> R,
    ) -> R {
        let p = palette(ui);
        ui.horizontal(|ui| {
            let (rect, r) = ui.allocate_exact_size(vec2(self.label, ROW), Sense::hover());
            let x = changed_dot(ui, &p, rect, dot);
            let g = line(
                ui,
                &capital(&label.replace('_', " ")),
                false,
                rgb(p.text_weak),
                rect.right() - x,
            );
            let short = g.elided;
            put(ui, rect, x, g);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, label));
            let id = r.id;
            if short {
                r.on_hover_text(label);
            }
            add(ui, id)
        })
        .inner
    }
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// The dot before what was changed and not applied, at `rect`'s left.
/// Returns where what follows it starts.
fn changed_dot(ui: &Ui, p: &Palette, rect: Rect, dot: bool) -> f32 {
    if !dot {
        return rect.left();
    }
    let at = pos2(rect.left() + 2.5, rect.center().y);
    ui.painter().circle_filled(at, 2.5, rgb(p.accent));
    rect.left() + 9.0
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

/// The lines under a table: each what is wrong with a row or worth
/// knowing about it, beginning with its name.
pub fn words(ui: &mut Ui, words: &[(table::Tone, String)]) {
    if words.is_empty() {
        return;
    }
    section(ui, |ui| {
        for (tone, w) in words {
            let v = ui.visuals();
            let colour = match tone {
                table::Tone::Bad => v.error_fg_color,
                table::Tone::Warning => v.warn_fg_color,
                table::Tone::Plain => v.text_color(),
                _ => v.weak_text_color(),
            };
            ui.add(egui::Label::new(RichText::new(w).color(colour)).wrap());
        }
    });
}

/// The fill of the `k`th row of a list that isn't a [`table`]: as the
/// table's own rows are filled, lit where it is `pointed` at.
pub fn row_fill(ui: &Ui, k: usize, pointed: bool) -> Color32 {
    let p = palette(ui);
    match pointed {
        true => rgb(p.hover),
        false if k.is_multiple_of(2) => table::shade(&p),
        false => Color32::TRANSPARENT,
    }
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
