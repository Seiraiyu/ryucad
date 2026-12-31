//! A panel's table: aligned columns, numbers to the right, alternate rows
//! shaded, and row actions in one fixed last column. Its lines are kept
//! ([`Kept`]) until the caller's data changes, and only those in view are
//! drawn, so ten thousand cost what thirty do. The table takes its whole
//! height in the panel, whose scroll area it is in; one with a
//! [`Table::least`] width scrolls sideways in a panel narrower than it.

use super::{ROW, SIDE, changed_dot, code, line, put, ring};
use crate::icon::{self, Icon};
use crate::style::{Palette, palette, rgb};
use egui::{Color32, FontId, Rangef, Rect, Sense, Ui, pos2, vec2};
use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The room between two columns.
const GAP: f32 = 10.0;
/// The size of a row action's icon.
const ACTION: f32 = 14.0;
/// The least a column that is shortened keeps while another can give.
const LEAST: f32 = 40.0;
/// The room a status mark takes before its line's first cell.
const MARK: f32 = 18.0;
/// How far each of a line's levels moves its first cell in.
const LEVEL: f32 = 14.0;
/// The most a column asks for in a [`Table::readable`] table.
const MOST: f32 = 280.0;
/// The room a sideways bar takes under a table.
const BAR: f32 = 10.0;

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
    /// A compare's: only this side has it, both have it and it differs,
    /// or only the other side has it.
    New,
    Changed,
    Removed,
}

impl Tone {
    fn colour(self, p: &Palette) -> Color32 {
        rgb(match self {
            Tone::Plain => p.text,
            Tone::Weak => p.text_weak,
            Tone::Good | Tone::New => p.ok,
            Tone::Warning | Tone::Changed => p.warning,
            Tone::Bad | Tone::Removed => p.danger,
        })
    }

    /// The sign a line marked so has.
    fn sign(self) -> Icon {
        match self {
            Tone::Good => Icon::SEAL_CHECK,
            Tone::Bad => Icon::X_CIRCLE,
            Tone::New => Icon::PLUS,
            Tone::Changed => Icon::PENCIL_SIMPLE,
            Tone::Removed => Icon::MINUS,
            _ => Icon::WARNING,
        }
    }

    /// What a compare's sign says to a screen reader.
    fn said(self) -> Option<&'static str> {
        match self {
            Tone::New => Some("new"),
            Tone::Changed => Some("changed"),
            Tone::Removed => Some("removed"),
            _ => None,
        }
    }
}

/// One cell: its text, and what hovering it says where that is more.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Cell {
    pub text: String,
    pub full: Option<String>,
    pub tone: Tone,
    /// Only read, in a column of fields ([`Kind::Field`]).
    pub fixed: bool,
    /// In the monospace font.
    pub mono: bool,
}

impl Cell {
    pub fn mono(mut self) -> Cell {
        self.mono = true;
        self
    }

    pub fn fixed(mut self) -> Cell {
        self.fixed = true;
        self
    }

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
    /// How deep it is in a tree: its first cell is moved in.
    pub level: usize,
    /// Its first cell is bold: the one checked out, a BOM's own assembly.
    pub strong: bool,
    /// Drawn weak, with no actions.
    pub greyed: bool,
    /// Taken out and not yet written: weak and crossed out, its actions
    /// kept, so it can be put back. One marked [`Tone::Removed`] is
    /// crossed out in its own colours, with no actions.
    pub struck: bool,
}

impl Line {
    pub fn new<C: Into<Cell>>(cells: impl IntoIterator<Item = C>) -> Line {
        Line {
            cells: cells.into_iter().map(Into::into).collect(),
            ..Line::default()
        }
    }

    fn texts(&self) -> String {
        let cells: Vec<&str> = (self.cells.iter().map(|c| c.text.as_str()))
            .filter(|t| !t.is_empty() || self.said.is_none())
            .collect();
        cells.join(", ")
    }

    fn spoken(&self) -> String {
        let said = self.said.clone().unwrap_or_else(|| self.texts());
        match (self.mark.as_ref().and_then(|(t, _)| t.said()), self.struck) {
            (Some(sign), _) => format!("{said}, {sign}"),
            (None, true) => format!("{said}, taken out"),
            (None, false) => said,
        }
    }

    fn removed(&self) -> bool {
        matches!(self.mark, Some((Tone::Removed, _)))
    }
}

/// Data with a number of its own, new each time it is changed or could
/// have been: what a table's lines are kept by ([`Kept`]) where the data
/// itself counts nothing. No two changes share a number, so another
/// window's or another board's data never passes for this one's.
#[derive(Clone, Debug, Default)]
pub struct Counted<T> {
    data: T,
    stamp: u64,
}

impl<T> Counted<T> {
    pub fn stamp(&self) -> u64 {
        self.stamp
    }
}

fn next_stamp() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    LAST.fetch_add(1, Ordering::Relaxed) + 1
}

impl<T> From<T> for Counted<T> {
    fn from(data: T) -> Counted<T> {
        Counted {
            data,
            stamp: next_stamp(),
        }
    }
}

impl<A, T: FromIterator<A>> FromIterator<A> for Counted<T> {
    fn from_iter<I: IntoIterator<Item = A>>(items: I) -> Counted<T> {
        items.into_iter().collect::<T>().into()
    }
}

/// By the data alone.
impl<T: PartialEq> PartialEq for Counted<T> {
    fn eq(&self, other: &Counted<T>) -> bool {
        self.data == other.data
    }
}

impl<T> Deref for Counted<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.data
    }
}

impl<T> DerefMut for Counted<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.stamp = next_stamp();
        &mut self.data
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
            let code = FontId::monospace(super::TEXT);
            let mut of = |t: &str, mono: bool| {
                let font = if mono { &code } else { &font };
                t.chars().map(|c| f.glyph_width(font, c)).sum::<f32>()
            };
            (0..columns.len())
                .map(|k| {
                    let title = of(columns[k].title, false) * 1.08;
                    (self.lines.iter())
                        .filter_map(|l| {
                            let mark = if k == marks && l.mark.is_some() {
                                MARK
                            } else {
                                0.0
                            };
                            let level = match k == marks {
                                true => l.level as f32 * LEVEL,
                                false => 0.0,
                            };
                            let bold = if k == 0 && l.strong { 1.08 } else { 1.0 };
                            (l.cells.get(k)).map(|c| of(&c.text, c.mono) * bold + mark + level)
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

/// A small icon at a row's end ([`Table::acts`] for one that differs by
/// row).
pub struct Action<'a> {
    pub icon: Icon,
    /// Its spoken name and tooltip for a row, such as `Remove step 3`.
    pub name: &'a dyn Fn(usize) -> String,
    /// More for the tooltip, such as that Annotate only suggests.
    pub note: &'a str,
}

/// A row's own state of an [`Action`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Act {
    /// The row hasn't got it.
    #[default]
    No,
    Do(Icon),
    /// It is on, such as the compare with this commit: filled.
    On(Icon),
    /// Greyed, and why.
    Not(Icon, String),
}

impl From<Option<Icon>> for Act {
    fn from(icon: Option<Icon>) -> Act {
        icon.map_or(Act::No, Act::Do)
    }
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
    /// The row just double-clicked, where rows can be picked.
    pub opened: Option<usize>,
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
    acts: Option<&'a dyn Fn(usize, usize) -> Act>,
    marks: usize,
    signs: bool,
    least: f32,
    most: bool,
    room: &'a [f32],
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
pub(super) fn shade(p: &Palette) -> Color32 {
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
            acts: None,
            marks: 0,
            signs: false,
            least: 0.0,
            most: false,
            room: &[],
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

    /// `chosen` is drawn chosen, though rows can't be picked: what one of
    /// its actions did.
    pub fn chosen(mut self, chosen: Option<usize>) -> Table<'a> {
        self.chosen = chosen;
        self
    }

    /// Actions that differ by row: given the row and which action, its
    /// state there.
    pub fn acts(mut self, acts: &'a dyn Fn(usize, usize) -> Act) -> Table<'a> {
        self.acts = Some(acts);
        self
    }

    /// Every line keeps the room of a mark, and they stand in a column of
    /// their own before the levels, as a compare's signs do.
    pub fn signs(mut self) -> Table<'a> {
        self.signs = true;
        self
    }

    /// In a panel narrower than this the table keeps this width and
    /// scrolls sideways, its first column staying in view.
    pub fn least(mut self, width: f32) -> Table<'a> {
        self.least = width;
        self
    }

    /// [`Table::least`], as wide as every text needs; one longer than
    /// [`MOST`] is shortened, unless there is room.
    pub fn readable(self) -> Table<'a> {
        self.least(f32::INFINITY)
    }

    /// Each column wants at least so much room: what the tables of one
    /// panel agree on, so their columns line up.
    pub fn room(mut self, room: &'a [f32]) -> Table<'a> {
        self.room = room;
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

    /// What each column's texts want, with the room of its marks.
    fn wants<K: PartialEq>(&self, ui: &Ui, kept: &mut Kept<K>) -> Vec<f32> {
        let mut wants = kept.wants(ui, self.columns, self.marks);
        if (self.typed.is_some() || self.signs)
            && let Some(w) = wants.get_mut(self.marks)
        {
            // Room for a mark that comes with typing, so nothing moves.
            *w += MARK;
        }
        for (w, room) in wants.iter_mut().zip(self.room) {
            *w = w.max(*room);
        }
        if self.most {
            wants.iter_mut().for_each(|w| *w = w.min(MOST));
        }
        wants
    }

    /// The room of the row actions.
    fn ends(&self) -> f32 {
        icon::button_size(ACTION).x * self.actions.len() as f32
    }

    pub fn show<K: PartialEq>(mut self, ui: &mut Ui, kept: &mut Kept<K>) -> Seen {
        let shown = ui.available_width();
        if self.least.is_infinite() {
            self.most = true;
            let texts: f32 = (self.columns.iter().zip(self.wants(ui, kept)))
                .map(|(c, w)| match c.kind {
                    Kind::Field(f) => f + GAP,
                    _ => w + GAP,
                })
                .sum();
            let gap = if self.actions.is_empty() { GAP } else { 0.0 };
            self.least = (texts - gap + self.ends() + 2.0 * SIDE).ceil();
        }
        if shown >= self.least {
            return self.draw(ui, kept, 0.0).0;
        }
        // The bar stays in view while the table's own foot isn't.
        let rows = ROW * (kept.lines.len() + 1) as f32;
        let at = ui.cursor().left_top();
        let foot = (at.y + rows + BAR).min(ui.clip_rect().bottom());
        let bar = Rect::from_min_max(at, pos2(at.x + shown, foot.max(at.y + BAR)));
        let least = self.least;
        let id = ui.scope_id().with(("sideways", self.id));
        // Where the keyboard last asked it to be.
        let to = ui.data_mut(|d| d.remove_temp::<f32>(id));
        let mut area = egui::ScrollArea::horizontal();
        if let Some(to) = to {
            area = area.horizontal_scroll_offset(to);
        }
        let out = area
            .id_salt(("sideways", self.id))
            .auto_shrink([false, true])
            .scroll_bar_rect(bar)
            .show_viewport(ui, |ui, view| {
                ui.set_width(least);
                let drawn = self.draw(ui, kept, view.left());
                ui.add_space(BAR);
                drawn
            });
        let ((seen, held), view) = (out.inner, out.inner_rect);
        // The keyboard reaches what is out of view, and brings it in.
        let focused = ui.memory(|m| m.focused());
        let last = ui.data(|d| d.get_temp::<Option<egui::Id>>(id)).flatten();
        if focused != last {
            ui.data_mut(|d| {
                d.insert_temp(id, focused);
            });
            let r = focused.and_then(|f| ui.ctx().read_response(f));
            // A row is as wide as the view; what is in one is narrower.
            if let Some(r) = r.map(|r| r.rect)
                && view.y_range().contains(r.center().y)
                && r.width() < view.right() - held
            {
                let by = (r.right() + SIDE - view.right()).max(0.0) - (held - r.left()).max(0.0);
                if by != 0.0 {
                    let to = (out.state.clamped_offset().x + by).clamp(0.0, least - view.width());
                    ui.data_mut(|d| {
                        d.insert_temp(id, to);
                    });
                    ui.ctx().request_repaint();
                }
            }
        }
        seen
    }

    /// The table, `off` of it scrolled out to the left, and where the column
    /// that stays ends.
    fn draw<K: PartialEq>(mut self, ui: &mut Ui, kept: &mut Kept<K>, off: f32) -> (Seen, f32) {
        let p = palette(ui);
        let mut seen = Seen::default();
        let wants = self.wants(ui, kept);
        let lines = Arc::clone(&kept.lines);
        let each = icon::button_size(ACTION).x;
        let ends = self.ends();
        let height = ROW * (lines.len() + 1) as f32;
        let (all, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        // What is in view of each row, sideways too.
        let clip = ui.clip_rect();
        let wide = match self.least > 0.0 {
            true => all.x_range().intersection(clip.x_range()),
            false => all.x_range(),
        };
        // The actions sit where a panel's text ends.
        let inner = all.x_range().shrink(SIDE);
        let room = inner.span() - if ends > 0.0 { ends + GAP } else { 0.0 };
        let mut x = inner.min;
        let mut spans: Vec<Rangef> = share(self.columns, &wants, room)
            .into_iter()
            .map(|w| {
                let s = Rangef::new(x, x + w);
                x += w + GAP;
                s
            })
            .collect();
        // The first column stays, in half the panel at most.
        let sideways = wide.span() < all.width() - 0.5;
        let mut held = f32::NEG_INFINITY;
        if sideways && let Some(s) = spans.first_mut() {
            let most = wide.span() / 2.0;
            *s = Rangef::new(s.min + off, s.min + off + s.span().min(most));
            held = s.max + GAP / 2.0;
        }
        let row = |k: usize| {
            let y = all.top() + ROW * k as f32;
            Rect::from_x_y_ranges(wide, y..=y + ROW)
        };
        // Where a column is drawn: past the one that stays.
        let part = |c: usize| match c {
            0 => clip,
            _ => Rect::from_min_max(pos2(clip.left().max(held), clip.top()), clip.max),
        };
        let id = ui.scope_id().with(("table", self.id));
        for (c, (col, s)) in self.columns.iter().zip(&spans).enumerate() {
            let g = line(ui, col.title, true, rgb(p.text_weak), s.span());
            let x = match col.kind {
                Kind::Number => s.max - g.size().x,
                _ => s.min,
            };
            within(ui, part(c), |ui| put(ui, row(0), x, g));
        }
        // The rows the panel shows.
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
            if l.said.is_some() {
                // Its cells after its name.
                ui.ctx()
                    .accesskit_node_builder(r.id, |b| b.set_description(l.texts()));
            }
            let pointed = ui.is_enabled() && ui.rect_contains_pointer(rect);
            if pointed {
                seen.pointed = Some(k);
            } else if r.has_focus() {
                seen.pointed = seen.pointed.or(Some(k));
            }
            if r.clicked() {
                seen.picked = Some(k);
            }
            if r.double_clicked() {
                seen.opened = Some(k);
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
                if let Kind::Field(_) = kind
                    && !cell.fixed
                {
                    if let Some(f) = &mut self.fields {
                        let at = Rect::from_x_y_ranges(*s, rect.y_range().shrink(1.0));
                        let salt = id.with((k, c));
                        let b = egui::UiBuilder::new().id_salt(salt).max_rect(at);
                        within(ui, part(c), |ui| ui.scope_builder(b, |ui| f(ui, k, c)));
                    }
                    continue;
                }
                let weak = l.greyed || (l.struck && !l.removed());
                let colour = match (on, weak) {
                    (true, _) => rgb(p.select_fg),
                    (_, true) => rgb(p.text_weak),
                    _ => cell.tone.colour(&p),
                };
                let mut x = s.min;
                if c == self.marks {
                    let level = l.level as f32 * LEVEL;
                    if !self.signs {
                        x += level;
                    }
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
                        icon::paint(ui.painter(), at, tone.sign(), &p, ink);
                        x += MARK;
                    } else {
                        let at = Rect::from_x_y_ranges(x..=s.max, rect.y_range());
                        let after = changed_dot(ui, &p, at, typed == Typed::Changed);
                        x = if self.signs { x + MARK } else { after };
                    }
                    if self.signs {
                        x += level;
                    }
                }
                let room = match kind {
                    Kind::Number => f32::INFINITY,
                    _ => (s.max - x).max(0.0),
                };
                let strong = l.strong && c == 0;
                let g = match cell.mono {
                    true => code(ui, &cell.text, colour, room),
                    false => line(ui, &cell.text, strong, colour, room),
                };
                if kind == Kind::Number {
                    x = s.max - g.size().x;
                }
                let over = ui.pointer_latest_pos().is_some_and(|q| {
                    pointed && s.expand(GAP / 2.0).contains(q.x) && (c == 0 || q.x > held)
                });
                if over {
                    match &cell.full {
                        Some(f) => hover.push(f),
                        None if g.elided => hover.push(&cell.text),
                        None => {}
                    }
                }
                within(ui, part(c), |ui| {
                    if l.struck && !g.is_empty() {
                        let across = Rangef::new(x, x + g.size().x);
                        let y = rect.center().y + 0.5;
                        ui.painter()
                            .hline(across, y, egui::Stroke::new(1.0, colour));
                    }
                    put(ui, rect, x, g);
                });
            }
            if let Typed::Wrong(why) = &typed {
                hover.push(why);
            }
            if let Some((_, why)) = &l.mark
                && !why.is_empty()
            {
                hover.push(why);
            }
            ring(ui, &r, rect, &p);
            if !hover.is_empty() {
                r.on_hover_text(hover.join("\n"));
            }
            if l.greyed || l.removed() {
                continue;
            }
            for (n, a) in self.actions.iter().enumerate() {
                let (glyph, lit, able) = match self.acts.map_or(Act::Do(a.icon), |f| f(k, n)) {
                    Act::No => continue,
                    Act::Do(i) => (i, false, Ok(())),
                    Act::On(i) => (i, true, Ok(())),
                    Act::Not(i, why) => (i, false, Err(why)),
                };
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
                let r = within(ui, part(1), |ui| {
                    ui.scope_builder(b.max_rect(at), |ui| {
                        let v = ui.visuals_mut();
                        if on {
                            // In the row's own ink, on the row's fill.
                            v.hyperlink_color = rgb(p.select_fg);
                        }
                        let (fill, ink) = filled(&p, on);
                        v.selection.bg_fill = fill;
                        v.selection.stroke.color = ink;
                        let able = able.as_ref().map(|_| ()).map_err(String::as_str);
                        icon::button(ui, glyph, ACTION, &name, &tip, lit, able)
                    })
                    .inner
                });
                if r.has_focus() && seen.pointed.is_none() {
                    seen.pointed = Some(k);
                }
                if r.clicked() {
                    seen.action = Some((k, n));
                }
            }
        }
        if sideways && off > 0.0 {
            let edge = egui::Stroke::new(1.0, rgb(p.border));
            ui.painter().vline(held, all.y_range(), edge);
        }
        // The rows' own controls moved it to where the last of them is.
        ui.advance_cursor_after_rect(all);
        (seen, held)
    }
}

/// An action that is on: the accent, or the chosen row's colours turned
/// round where that is the row's own fill (high contrast).
fn filled(p: &Palette, on: bool) -> (Color32, Color32) {
    let (accent, row) = (rgb(p.accent), rgb(p.select_bg));
    match on && crate::style::contrast(accent, row) < 1.5 {
        true => (rgb(p.select_fg), row),
        false => (accent, rgb(p.on_accent)),
    }
}

/// The fill and the ink of what is on, or waits for an answer, in the
/// chosen row: a button of the caller's as the table's own icons.
pub fn lit(ui: &Ui) -> (Color32, Color32) {
    filled(&palette(ui), true)
}

/// `add`, drawn and pointed at only inside `clip`.
fn within<R>(ui: &mut Ui, clip: Rect, add: impl FnOnce(&mut Ui) -> R) -> R {
    let was = ui.clip_rect();
    ui.set_clip_rect(clip);
    let out = add(ui);
    ui.set_clip_rect(was);
    out
}
