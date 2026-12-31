//! A panel's table: aligned columns, numbers to the right, alternate rows
//! shaded, and row actions in one fixed last column. Its lines are kept
//! ([`Kept`]) until the caller's data changes, and only those in view are
//! drawn, so ten thousand cost what thirty do. The table takes its whole
//! height in the panel, whose scroll area it is in.

use super::{ROW, SIDE, changed_dot, line, put, ring};
use crate::icon::{self, Icon};
use crate::style::{Palette, palette, rgb};
use egui::{Color32, FontId, Rangef, Rect, Sense, Ui, pos2, vec2};
use std::sync::Arc;

/// The room between two columns.
const GAP: f32 = 10.0;
/// The size of a row action's icon.
const ACTION: f32 = 14.0;
/// The least a column that is shortened keeps while another can give.
const LEAST: f32 = 40.0;
/// The room a status mark takes before its line's first cell.
const MARK: f32 = 18.0;

/// How a column is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Shortened first in a narrow panel; takes the room left in a wide
    /// one.
    Name,
    /// As wide as its longest text; shortened once the names are.
    Text,
    /// To the right, and never shortened.
    Number,
    /// This wide, drawn by the caller ([`Table::fields`]).
    Field(f32),
}

/// A column and its heading.
#[derive(Clone, Debug, PartialEq)]
pub struct Column<'a> {
    pub title: &'a str,
    pub kind: Kind,
}

impl<'a> Column<'a> {
    pub fn new(title: &'a str, kind: Kind) -> Column<'a> {
        Column { title, kind }
    }
}

/// What a cell's colour says.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tone {
    #[default]
    Plain,
    Weak,
    Good,
    Warning,
    Bad,
}

impl Tone {
    fn colour(self, p: &Palette) -> Color32 {
        rgb(match self {
            Tone::Plain => p.text,
            Tone::Weak => p.text_weak,
            Tone::Good => p.ok,
            Tone::Warning => p.warning,
            Tone::Bad => p.danger,
        })
    }
}

/// One cell: its text, and what hovering it says where that is more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    pub full: Option<String>,
    pub tone: Tone,
}

impl Cell {
    pub fn full(mut self, full: impl Into<String>) -> Cell {
        self.full = Some(full.into());
        self
    }

    pub fn tone(mut self, tone: Tone) -> Cell {
        self.tone = tone;
        self
    }
}

impl<T: Into<String>> From<T> for Cell {
    fn from(text: T) -> Cell {
        Cell {
            text: text.into(),
            ..Cell::default()
        }
    }
}

/// One line of a table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub cells: Vec<Cell>,
    /// What it is to a screen reader and a test; its cells if none.
    pub said: Option<String>,
    /// A sign before its first cell and why, said on hover.
    pub mark: Option<(Tone, String)>,
    /// Drawn weak, with no actions.
    pub greyed: bool,
    /// Taken out and not yet written: weak and crossed out, its actions
    /// kept, so it can be put back.
    pub struck: bool,
}

impl Line {
    pub fn new<C: Into<Cell>>(cells: impl IntoIterator<Item = C>) -> Line {
        Line {
            cells: cells.into_iter().map(Into::into).collect(),
            ..Line::default()
        }
    }

    fn spoken(&self) -> String {
        let said = self.said.clone().unwrap_or_else(|| {
            let cells: Vec<&str> = self.cells.iter().map(|c| c.text.as_str()).collect();
            cells.join(", ")
        });
        match self.struck {
            true => format!("{said}, taken out"),
            false => said,
        }
    }
}

/// A table's lines, kept while `K` (the data's change counters) stays the
/// same. Debug builds build them again each time and compare, so data
/// changed without its counter fails a test.
#[derive(Clone, Debug)]
pub struct Kept<K> {
    at: Option<K>,
    lines: Arc<Vec<Line>>,
    /// Each column's longest text, and the scale it was measured at.
    wide: Option<(u32, Vec<f32>)>,
    /// How many times the lines were built.
    pub built: u64,
}

impl<K> Default for Kept<K> {
    fn default() -> Kept<K> {
        Kept {
            at: None,
            lines: Arc::default(),
            wide: None,
            built: 0,
        }
    }
}

impl<K: PartialEq> Kept<K> {
    /// The lines `build` gives, built only when `key` isn't the last one.
    pub fn keep(&mut self, key: K, build: impl Fn() -> Vec<Line>) -> &mut Kept<K> {
        if self.at.as_ref() != Some(&key) {
            self.lines = Arc::new(build());
            self.at = Some(key);
            self.wide = None;
            self.built += 1;
        } else if cfg!(debug_assertions) {
            let now = build();
            if let Some(k) =
                (0..now.len().max(self.lines.len())).find(|k| now.get(*k) != self.lines.get(*k))
            {
                panic!(
                    "a table's row {k} changed without its counter: kept {:?}, now {:?}",
                    self.lines.get(k),
                    now.get(k)
                );
            }
        }
        self
    }

    pub fn lines(&self) -> &[Line] {
        &self.lines
    }

    /// The room each column's texts want. Widths add up from the font's
    /// own, without laying ten thousand texts out.
    fn wants(&mut self, ui: &Ui, columns: &[Column], marks: usize) -> Vec<f32> {
        let scale = ui.pixels_per_point().to_bits();
        if let Some((s, w)) = &self.wide
            && *s == scale
            && w.len() == columns.len()
        {
            return w.clone();
        }
        let font = FontId::proportional(super::TEXT);
        let w = ui.fonts_mut(|f| {
            let mut of = |t: &str| t.chars().map(|c| f.glyph_width(&font, c)).sum::<f32>();
            (0..columns.len())
                .map(|k| {
                    let title = of(columns[k].title) * 1.08;
                    (self.lines.iter())
                        .filter_map(|l| {
                            let mark = if k == marks && l.mark.is_some() {
                                MARK
                            } else {
                                0.0
                            };
                            l.cells.get(k).map(|c| of(&c.text) + mark)
                        })
                        .fold(title, f32::max)
                        .ceil()
                        + 2.0
                })
                .collect::<Vec<f32>>()
        });
        self.wide = Some((scale, w.clone()));
        w
    }
}

/// A small icon at a row's end ([`Table::icons`] for one that differs by
/// row).
pub struct Action<'a> {
    pub icon: Icon,
    /// Its spoken name and tooltip for a row, such as `Remove step 3`.
    pub name: &'a dyn Fn(usize) -> String,
    /// More for the tooltip, such as that Annotate only suggests.
    pub note: &'a str,
}

/// What is typed in a row's field, which its kept line doesn't know.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Typed {
    /// What the file says.
    #[default]
    Same,
    /// Changed and not applied: a dot before the row's name.
    Changed,
    /// It can't be written, and why: a red cross instead.
    Wrong(String),
}

/// What one frame of a table saw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Seen {
    /// The row under the pointer, else the one whose control has the
    /// keyboard.
    pub pointed: Option<usize>,
    /// The row just picked, where rows can be.
    pub picked: Option<usize>,
    /// The action just pressed: its row, and which it is.
    pub action: Option<(usize, usize)>,
}

type Fields<'a> = &'a mut dyn FnMut(&mut Ui, usize, usize);

/// A table to draw.
pub struct Table<'a> {
    id: &'a str,
    columns: &'a [Column<'a>],
    actions: &'a [Action<'a>],
    pick: bool,
    chosen: Option<usize>,
    fields: Option<Fields<'a>>,
    icons: Option<&'a dyn Fn(usize, usize) -> Option<Icon>>,
    marks: usize,
    typed: Option<&'a dyn Fn(usize) -> Typed>,
}

/// Each column's room, given what its texts want: numbers and fields get
/// theirs, the rest share what is left, names giving way first.
fn share(columns: &[Column], wants: &[f32], room: f32) -> Vec<f32> {
    let mut out: Vec<f32> = (columns.iter().zip(wants))
        .map(|(c, w)| match c.kind {
            Kind::Field(f) => f,
            _ => *w,
        })
        .collect();
    let gaps = GAP * columns.len().saturating_sub(1) as f32;
    let mut over = out.iter().sum::<f32>() + gaps - room;
    if over <= 0.0 {
        // The room left goes to the first name, else the first text.
        let first = |k: Kind| columns.iter().position(|c| c.kind == k);
        if let Some(k) = first(Kind::Name).or(first(Kind::Text)) {
            out[k] -= over;
        }
        return out;
    }
    for (kind, least) in [
        (Kind::Name, LEAST),
        (Kind::Text, LEAST),
        (Kind::Name, 0.0),
        (Kind::Text, 0.0),
    ] {
        for (c, w) in columns.iter().zip(&mut out) {
            if c.kind == kind {
                let give = (*w - least).clamp(0.0, over.max(0.0));
                *w -= give;
                over -= give;
            }
        }
    }
    out
}

/// An alternate row's shade: between the panel and its frame, none in
/// high contrast, where they are one.
fn shade(p: &Palette) -> Color32 {
    rgb(p.app).lerp_to_gamma(rgb(p.frame), 0.35)
}

impl<'a> Table<'a> {
    pub fn new(id: &'a str, columns: &'a [Column<'a>]) -> Table<'a> {
        Table {
            id,
            columns,
            actions: &[],
            pick: false,
            chosen: None,
            fields: None,
            icons: None,
            marks: 0,
            typed: None,
        }
    }

    pub fn actions(mut self, actions: &'a [Action<'a>]) -> Table<'a> {
        self.actions = actions;
        self
    }

    /// Rows can be picked, and `chosen` is the one that is.
    pub fn pick(mut self, chosen: Option<usize>) -> Table<'a> {
        self.pick = true;
        self.chosen = chosen;
        self
    }

    /// Actions that differ by row: given the row and which action, the icon
    /// it has there, or `None` where it has none.
    pub fn icons(mut self, icons: &'a dyn Fn(usize, usize) -> Option<Icon>) -> Table<'a> {
        self.icons = Some(icons);
        self
    }

    /// Marks stand before this column's text, not the first's.
    pub fn marks(mut self, column: usize) -> Table<'a> {
        self.marks = column;
        self
    }

    /// What is typed in each row's fields, marked before its name.
    pub fn typed(mut self, typed: &'a dyn Fn(usize) -> Typed) -> Table<'a> {
        self.typed = Some(typed);
        self
    }

    /// Draws the [`Kind::Field`] cells: given the cell's `Ui`, its row and
    /// its column.
    pub fn fields(mut self, fields: Fields<'a>) -> Table<'a> {
        self.fields = Some(fields);
        self
    }

    pub fn show<K: PartialEq>(mut self, ui: &mut Ui, kept: &mut Kept<K>) -> Seen {
        let p = palette(ui);
        let mut seen = Seen::default();
        let mut wants = kept.wants(ui, self.columns, self.marks);
        if self.typed.is_some()
            && let Some(w) = wants.get_mut(self.marks)
        {
            // Room for a mark that comes with typing, so nothing moves.
            *w += MARK;
        }
        let lines = Arc::clone(&kept.lines);
        let each = icon::button_size(ACTION).x;
        let ends = each * self.actions.len() as f32;
        let height = ROW * (lines.len() + 1) as f32;
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        // The actions sit where a panel's text ends.
        let inner = all.x_range().shrink(SIDE);
        let room = inner.span() - if ends > 0.0 { ends + GAP } else { 0.0 };
        let mut x = inner.min;
        let spans: Vec<Rangef> = share(self.columns, &wants, room)
            .into_iter()
            .map(|w| {
                let s = Rangef::new(x, x + w);
                x += w + GAP;
                s
            })
            .collect();
        let row = |k: usize| {
            Rect::from_min_size(
                pos2(all.left(), all.top() + ROW * k as f32),
                vec2(all.width(), ROW),
            )
        };
        let id = ui.scope_id().with(("table", self.id));
        for (c, s) in self.columns.iter().zip(&spans) {
            let g = line(ui, c.title, true, rgb(p.text_weak), s.span());
            let x = match c.kind {
                Kind::Number => s.max - g.size().x,
                _ => s.min,
            };
            put(ui, row(0), x, g);
        }
        // The rows the panel shows.
        let clip = ui.clip_rect();
        let from = ((clip.top() - all.top()) / ROW).floor().max(1.0) as usize - 1;
        let to = ((clip.bottom() - all.top()) / ROW).ceil().max(1.0) as usize - 1;
        for (k, l) in lines.iter().enumerate().take(to).skip(from) {
            let rect = row(k + 1);
            let sense = if self.pick {
                Sense::click()
            } else {
                Sense::hover()
            };
            let r = ui.interact(rect, id.with(k), sense);
            let on = self.chosen == Some(k);
            r.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Row, ui.is_enabled(), on, l.spoken())
            });
            let pointed = ui.is_enabled() && ui.rect_contains_pointer(rect);
            if pointed {
                seen.pointed = Some(k);
            } else if r.has_focus() {
                seen.pointed = seen.pointed.or(Some(k));
            }
            if r.clicked() {
                seen.picked = Some(k);
            }
            let fill = match (on, pointed) {
                (true, _) => rgb(p.select_bg),
                (_, true) => rgb(p.hover),
                _ if k % 2 == 0 => shade(&p),
                _ => Color32::TRANSPARENT,
            };
            ui.painter().rect_filled(rect, 0.0, fill);
            let typed = self.typed.map(|f| f(k)).unwrap_or_default();
            let tone = match typed {
                Typed::Wrong(_) => Some(Tone::Bad),
                _ => l.mark.as_ref().map(|(t, _)| *t),
            };
            let mut hover: Vec<&str> = Vec::new();
            for (c, (cell, s)) in l.cells.iter().zip(&spans).enumerate() {
                let kind = self.columns[c].kind;
                if let Kind::Field(_) = kind {
                    if let Some(f) = &mut self.fields {
                        let at = Rect::from_x_y_ranges(*s, rect.y_range().shrink(1.0));
                        let salt = id.with((k, c));
                        let b = egui::UiBuilder::new().id_salt(salt).max_rect(at);
                        ui.scope_builder(b, |ui| f(ui, k, c));
                    }
                    continue;
                }
                let colour = match (on, l.greyed || l.struck) {
                    (true, _) => rgb(p.select_fg),
                    (_, true) => rgb(p.text_weak),
                    _ => cell.tone.colour(&p),
                };
                let mut x = s.min;
                if c == self.marks {
                    if let Some(tone) = tone {
                        let at = Rect::from_center_size(
                            pos2(x + 7.0, rect.center().y),
                            egui::Vec2::splat(14.0),
                        );
                        let ink = if on {
                            rgb(p.select_fg)
                        } else {
                            tone.colour(&p)
                        };
                        let sign = match tone {
                            Tone::Bad => Icon::X_CIRCLE,
                            _ => Icon::WARNING,
                        };
                        icon::paint(ui.painter(), at, sign, &p, ink);
                        x += MARK;
                    } else {
                        let at = Rect::from_x_y_ranges(x..=s.max, rect.y_range());
                        x = changed_dot(ui, &p, at, typed == Typed::Changed);
                    }
                }
                let wide = match kind {
                    Kind::Number => f32::INFINITY,
                    _ => s.max - x,
                };
                let g = line(ui, &cell.text, false, colour, wide);
                if kind == Kind::Number {
                    x = s.max - g.size().x;
                }
                let over = ui
                    .pointer_latest_pos()
                    .is_some_and(|q| pointed && s.expand(GAP / 2.0).contains(q.x));
                if over {
                    match &cell.full {
                        Some(f) => hover.push(f),
                        None if g.elided => hover.push(&cell.text),
                        None => {}
                    }
                }
                if l.struck && !g.is_empty() {
                    let across = Rangef::new(x, x + g.size().x);
                    let y = rect.center().y + 0.5;
                    ui.painter()
                        .hline(across, y, egui::Stroke::new(1.0, colour));
                }
                put(ui, rect, x, g);
            }
            if let Typed::Wrong(why) = &typed {
                hover.push(why);
            }
            if let Some((_, why)) = &l.mark {
                hover.push(why);
            }
            ring(ui, &r, rect, &p);
            if !hover.is_empty() {
                r.on_hover_text(hover.join("\n"));
            }
            if l.greyed {
                continue;
            }
            for (n, a) in self.actions.iter().enumerate() {
                let glyph = self.icons.map_or(Some(a.icon), |f| f(k, n));
                let Some(glyph) = glyph else { continue };
                let x = inner.max - ends + each * n as f32;
                let size = icon::button_size(ACTION);
                let at = Rect::from_min_size(pos2(x, rect.center().y - size.y / 2.0), size);
                let name = (a.name)(k);
                let tip = match a.note {
                    "" => name.clone(),
                    n => format!("{name}\n{n}"),
                };
                // By its row and place, so it keeps the keyboard as the
                // rows scroll.
                let b = egui::UiBuilder::new().scope_id(id.with((k, "action", n)));
                let r = ui
                    .scope_builder(b.max_rect(at), |ui| {
                        if on {
                            // In the row's own ink, on the row's fill.
                            ui.visuals_mut().hyperlink_color = rgb(p.select_fg);
                        }
                        icon::button(ui, glyph, ACTION, &name, &tip, false, Ok(()))
                    })
                    .inner;
                if r.has_focus() && seen.pointed.is_none() {
                    seen.pointed = Some(k);
                }
                if r.clicked() {
                    seen.action = Some((k, n));
                }
            }
        }
        // The rows' own controls moved it to where the last of them is.
        ui.advance_cursor_after_rect(all);
        seen
    }
}
