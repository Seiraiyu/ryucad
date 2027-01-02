//! The path over a view (ryucad 60.A, #2403): Back, Recent and the whole
//! project, then the steps down to what is open, its name in bold, and at
//! the right a notice when someone else opened it. It draws and reports,
//! and names no product. Every step that can be pressed is an outlined
//! button.
//!
//! Where it is narrow, in this order: the notice's words shorten, the
//! middle steps fold into `…`, long steps shorten, then the open name
//! does, and shows whole on hover. Where even the first and last steps
//! don't fit (about 340 points, 430 with a notice), every step is in `…`
//! and the notice has no Back of its own: the strip's does the same.

use super::{line, put};
use crate::icon::{self, Icon};
use crate::style::{ON_BACKGROUND, Palette, held, palette, rgb};
use egui::{
    Button, Color32, Rect, Response, RichText, Sense, Stroke, StrokeKind, Ui, UiBuilder, pos2, vec2,
};
use std::ops::Range;

/// How high it is, in points.
pub const HEIGHT: f32 = 30.0;
/// How high its buttons are.
const TALL: f32 = 22.0;
/// The room between two things in it.
const GAP: f32 = 6.0;
/// The room beside a button's text.
const PAD: f32 = 7.0;
/// How wide a `>` between two steps is, and the room it takes with what
/// is round it.
const ARROW: f32 = 10.0;
const BETWEEN: f32 = ARROW + 4.0;
/// How wide its icon buttons' icons are.
const ICON: f32 = 14.0;
/// The room the arrow of a button that drops a list takes.
const DROPS: f32 = 14.0;
/// The least room a step's button gets.
const STEP: f32 = 2.0 * PAD + 20.0;
/// The least room the open name's text gets.
const NAME: f32 = 40.0;

/// One step on the way down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step<'a> {
    Go {
        icon: Option<Icon>,
        name: &'a str,
    },
    /// Several ways: `label`, and a list of them.
    Pick {
        label: &'a str,
        from: &'a [&'a str],
    },
}

/// What is open.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Here<'a> {
    pub icon: Option<Icon>,
    pub name: &'a str,
    /// What to know of it: `not used anywhere`.
    pub note: &'a str,
}

/// Something had open before, in Recent.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Before<'a> {
    pub icon: Option<Icon>,
    pub name: &'a str,
    pub note: &'a str,
}

/// Someone else opened what is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Notice<'a> {
    pub colour: Color32,
    pub who: &'a str,
    /// What they did: `opened this`.
    pub did: &'a str,
    /// What its button goes back to, if there is something.
    pub back: Option<&'a str>,
}

/// The path strip.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Path<'a> {
    pub steps: &'a [Step<'a>],
    pub here: Here<'a>,
    /// What Back goes to, if there is something.
    pub back: Option<&'a str>,
    pub recent: &'a [Before<'a>],
    /// The whole project is what is open.
    pub whole: bool,
    pub notice: Option<Notice<'a>>,
    /// Why nothing in it can be pressed now.
    pub refused: Option<&'a str>,
}

/// What was pressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chosen {
    Back,
    /// A thing in [`Path::recent`].
    Recent(usize),
    Whole,
    /// A step, by where it is in [`Path::steps`].
    Step(usize),
    /// One of a [`Step::Pick`]'s list.
    Pick(usize, usize),
    NoticeBack,
    NoticeClose,
}

/// How much of it is said, and where it ends.
struct Fit {
    /// The steps in the `…` list.
    folded: Range<usize>,
    /// The most a step's button takes.
    step: f32,
    /// The notice's words, and its Back button's.
    said: String,
    back: Option<String>,
}

/// Draws `path` across `ui`'s top.
pub fn show(ui: &mut Ui, path: &Path) -> Option<Chosen> {
    let p = palette(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return None;
    }
    let high = p.icon.is_none();
    // High contrast has no light fill: an outline there.
    let told = path.notice.is_some() && !high;
    let (fill, ink) = match told {
        true => (p.strip, p.strip_text),
        false => (p.app, p.text),
    };
    ui.painter().rect_filled(rect, 0.0, rgb(fill));
    let edge = Stroke::new(1.0, rgb(p.border));
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, edge);
    if path.notice.is_some() && high {
        let edge = Stroke::new(1.5, rgb(p.text));
        (ui.painter()).rect_stroke(rect, 0.0, edge, StrokeKind::Inside);
    }
    let mut s = Strip {
        x: rect.left() + 8.0,
        rect,
        ink: rgb(ink),
        weak: if told { rgb(ink) } else { rgb(p.text_weak) },
        fill: rgb(fill),
        refused: path.refused,
        p,
        chosen: None,
    };
    s.controls(ui, path);
    let fit = s.fit(ui, path, rect.right() - 8.0 - s.x);
    let mut end = rect.right() - 8.0;
    if let Some(n) = &path.notice {
        end = s.notice(ui, n, &fit) - GAP;
    }
    s.steps(ui, path.steps, &fit);
    s.here(ui, &path.here, end);
    // Each button left the cursor at its own foot: what comes next is under
    // the strip.
    ui.advance_cursor_after_rect(rect);
    s.chosen
}

/// What a text button has beside its text.
#[derive(Clone, Copy, PartialEq)]
enum Lead {
    None,
    Icon(Icon),
    /// It drops a list.
    Drops,
}

impl From<Option<Icon>> for Lead {
    fn from(i: Option<Icon>) -> Lead {
        i.map_or(Lead::None, Lead::Icon)
    }
}

struct Strip<'a> {
    /// Where the next thing starts.
    x: f32,
    rect: Rect,
    ink: Color32,
    weak: Color32,
    fill: Color32,
    refused: Option<&'a str>,
    p: Palette,
    chosen: Option<Chosen>,
}

fn wide(ui: &Ui, text: &str, bold: bool) -> f32 {
    line(ui, text, bold, Color32::BLACK, f32::INFINITY).size().x
}

/// The room a text button takes.
fn button_wide(ui: &Ui, text: &str) -> f32 {
    wide(ui, text, false).ceil() + 2.0 * PAD
}

fn words<'a>(step: &Step<'a>) -> &'a str {
    match step {
        Step::Go { name, .. } => name,
        Step::Pick { label, .. } => label,
    }
}

fn step_wide(ui: &Ui, s: &Step) -> f32 {
    let more = match s {
        Step::Go { icon: Some(_), .. } => ICON + 4.0,
        Step::Go { icon: None, .. } => 0.0,
        Step::Pick { .. } => DROPS,
    };
    button_wide(ui, words(s)) + more
}

impl Strip<'_> {
    /// The room a thing `w` wide takes next.
    fn take(&mut self, w: f32) -> Rect {
        let at = Rect::from_min_size(
            pos2(self.x, self.rect.center().y - TALL / 2.0),
            vec2(w, TALL),
        );
        self.x += w + GAP;
        at
    }

    /// An icon button, `name` said for it.
    fn icon(&mut self, ui: &mut Ui, icon: Icon, name: &str, on: Result<(), &str>) -> Response {
        let size = icon::button_size(ICON);
        let at = self.take(size.x);
        let at = Rect::from_center_size(at.center(), size);
        let on = self.refused.map_or(on, Err);
        let b = UiBuilder::new().id_salt((icon.name(), at.left() > self.rect.center().x));
        ui.scope_builder(b.max_rect(at), |ui| {
            icon::button(ui, icon, ICON, name, name, false, on)
        })
        .inner
    }

    /// A text button as wide as `at`, `said` for it, its text shortened to
    /// fit.
    fn button(
        &self,
        ui: &mut Ui,
        at: Rect,
        id: (&str, usize),
        sign: Lead,
        (text, said): (&str, &str),
    ) -> Response {
        let ok = self.refused.is_none();
        let r = (ui.scope_builder(UiBuilder::new().id_salt(id).max_rect(at), |ui| {
            ui.spacing_mut().button_padding = vec2(PAD, 0.0);
            let blank = Button::new("").min_size(at.size());
            ui.add_enabled(ok, blank)
        }))
        .inner;
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ok, said));
        let ink = match ok {
            true => ui.style().interact(&r).text_color(),
            false => self.weak,
        };
        let (mut x, mut end) = (at.left() + PAD, at.right() - PAD);
        if sign == Lead::Drops {
            end -= DROPS;
            let caret = pos2(end + DROPS - 5.0, at.center().y);
            let caret = Rect::from_center_size(caret, egui::Vec2::splat(10.0));
            icon::paint(ui.painter(), caret, Icon::CARET_DOWN, &self.p, ink);
        }
        // A button squeezed to a few letters has them, not its icon.
        if let Lead::Icon(i) = sign
            && end - x > ICON + 4.0 + 20.0
        {
            let sign = Rect::from_center_size(
                pos2(x + ICON / 2.0, at.center().y),
                egui::Vec2::splat(ICON),
            );
            icon::paint(ui.painter(), sign, i, &self.p, ink);
            x += ICON + 4.0;
        }
        let g = line(ui, text, false, ink, end - x + 1.0);
        let short = g.elided;
        put(ui, at, x, g);
        match self.refused {
            Some(why) => r.on_disabled_hover_text(why),
            None if short => r.on_hover_text(said),
            None => r,
        }
    }

    fn controls(&mut self, ui: &mut Ui, path: &Path) {
        let (name, on) = match path.back {
            Some(b) => (format!("Back to {b}"), Ok(())),
            None => ("Back".to_owned(), Err("Nothing was open before this")),
        };
        if self.icon(ui, Icon::ARROW_LEFT, &name, on).clicked() {
            self.chosen = Some(Chosen::Back);
        }
        let on = match path.recent {
            [] => Err("Nothing else was open yet"),
            _ => Ok(()),
        };
        let r = self.icon(ui, Icon::CLOCK_COUNTER_CLOCKWISE, "Recent", on);
        if on.is_ok() && self.refused.is_none() {
            egui::Popup::menu(&r).show(|ui| {
                for (i, b) in path.recent.iter().enumerate() {
                    let note = RichText::new(b.note).weak();
                    if ui.add(Button::new(b.name).right_text(note)).clicked() {
                        self.chosen = Some(Chosen::Recent(i));
                    }
                }
            });
        }
        let on = match path.whole {
            true => Err("The whole project is open"),
            false => Ok(()),
        };
        if self.icon(ui, Icon::HOUSE, "Whole project", on).clicked() {
            self.chosen = Some(Chosen::Whole);
        }
        let edge = Stroke::new(1.0, rgb(self.p.border_strong));
        let y = self.rect.center().y;
        ui.painter().vline(self.x, y - 9.0..=y + 9.0, edge);
        self.x += GAP + 1.0;
    }

    /// The most that fits in `room`.
    fn fit(&self, ui: &Ui, path: &Path, room: f32) -> Fit {
        let steps = path.steps;
        let n = path.notice.as_ref();
        let notice = |f: &Fit| {
            if n.is_none() {
                return 0.0;
            }
            let back = f.back.as_ref().map_or(0.0, |b| button_wide(ui, b) + GAP);
            let said = match f.said.as_str() {
                "" => 0.0,
                s => wide(ui, s, false) + GAP,
            };
            GAP + 9.0 + GAP + said + back + icon::button_size(ICON).x
        };
        // Every step, with an arrow after it.
        let way = |f: &Fit| -> f32 {
            let shown = |i: &usize| !f.folded.contains(i);
            let ends = (0..steps.len()).filter(shown);
            let list = match f.folded.is_empty() {
                true => 0.0,
                false => button_wide(ui, "…") + DROPS + BETWEEN,
            };
            list + ends
                .map(|i| step_wide(ui, &steps[i]).min(f.step) + BETWEEN)
                .sum::<f32>()
        };
        let h = &path.here;
        let sign = h.icon.map_or(0.0, |_| ICON + 4.0);
        let name = sign + wide(ui, h.name, true);
        let note = match h.note {
            "" => 0.0,
            n => GAP + wide(ui, n, false),
        };
        let (who, did) = n.map_or(("", ""), |n| (n.who, n.did));
        let to = n.and_then(|n| n.back);
        let middle = match steps.len() {
            0..=2 => 0..0,
            n => 1..n - 1,
        };
        let made = |folded: &Range<usize>, step: f32, said: &str, back: &str| Fit {
            folded: folded.clone(),
            step,
            said: said.to_owned(),
            back: to.map(|_| back.to_owned()),
        };
        let (whole, far) = (
            format!("{who} {did}"),
            format!("Back to {}", to.unwrap_or("")),
        );
        let (all, any) = (0..0, f32::INFINITY);
        let tries = [
            made(&all, any, &whole, &far),
            made(&all, any, who, &far),
            made(&all, any, who, "Back"),
            made(&middle, any, who, "Back"),
            made(&middle, 120.0, who, "Back"),
        ];
        let takes = |f: &Fit, open: f32| way(f) + open + notice(f);
        if let Some(f) = tries.into_iter().find(|f| takes(f, name + note) <= room) {
            return f;
        }
        // Then its note goes, its name shortens, and the steps with it.
        let mut f = made(&middle, 120.0, "", "Back");
        while f.step >= STEP && takes(&f, NAME + sign) > room {
            f.step -= 4.0;
        }
        if f.step < STEP {
            f = Fit {
                back: None,
                ..made(&(0..steps.len()), any, "", "")
            };
        }
        f
    }

    fn arrow(&mut self, ui: &Ui) {
        // Nearer to its steps than other things are to each other.
        self.x -= GAP;
        let at = self.take(BETWEEN);
        self.x -= GAP;
        let at = Rect::from_center_size(at.center(), egui::Vec2::splat(ARROW));
        icon::paint(ui.painter(), at, Icon::CARET_RIGHT, &self.p, self.weak);
    }

    fn steps(&mut self, ui: &mut Ui, steps: &[Step], fit: &Fit) {
        for (i, s) in steps.iter().enumerate() {
            if fit.folded.contains(&i) {
                if i == fit.folded.start {
                    self.fold(ui, steps, &fit.folded);
                    self.arrow(ui);
                }
                continue;
            }
            let at = self.take(step_wide(ui, s).min(fit.step));
            let text = words(s);
            match s {
                Step::Go { icon, name } => {
                    let said = format!("Open {name}");
                    let r = self.button(ui, at, ("step", i), (*icon).into(), (text, &said));
                    if r.clicked() {
                        self.chosen = Some(Chosen::Step(i));
                    }
                }
                Step::Pick { label, from } => {
                    let r = self.button(ui, at, ("step", i), Lead::Drops, (text, label));
                    self.list(&r, |ui| picks(ui, i, from));
                }
            }
            self.arrow(ui);
        }
    }

    /// The steps `of`, in a list.
    fn fold(&mut self, ui: &mut Ui, steps: &[Step], of: &Range<usize>) {
        let at = self.take(button_wide(ui, "…") + DROPS);
        let r = self.button(ui, at, ("steps", 0), Lead::Drops, ("…", "More steps"));
        self.list(&r, |ui| {
            let mut chosen = None;
            for (i, s) in steps.iter().enumerate().take(of.end).skip(of.start) {
                match s {
                    Step::Go { name, .. } => {
                        if ui.button(*name).clicked() {
                            chosen = Some(Chosen::Step(i));
                        }
                    }
                    Step::Pick { label, from } => {
                        ui.weak(*label);
                        chosen = picks(ui, i, from).or(chosen);
                    }
                }
            }
            chosen
        });
    }

    /// A list under the button `r`.
    fn list(&mut self, r: &Response, add: impl FnOnce(&mut Ui) -> Option<Chosen>) {
        if self.refused.is_none()
            && let Some(shown) = egui::Popup::menu(r).show(add)
        {
            self.chosen = shown.inner.or(self.chosen);
        }
    }

    /// What is open, up to `end`.
    fn here(&mut self, ui: &mut Ui, h: &Here, end: f32) {
        let at = Rect::from_min_max(
            pos2(self.x, self.rect.top()),
            pos2(end.max(self.x), self.rect.bottom()),
        );
        let r = ui.interact(at, ui.scope_id().with("here"), Sense::hover());
        let said = match h.note {
            "" => h.name.to_owned(),
            n => format!("{}, {n}", h.name),
        };
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Heading, true, &said));
        let mut x = at.left();
        if let Some(i) = h.icon {
            let sign = pos2(x + ICON / 2.0, at.center().y);
            let sign = Rect::from_center_size(sign, egui::Vec2::splat(ICON));
            icon::paint(ui.painter(), sign, i, &self.p, self.ink);
            x += ICON + 4.0;
        }
        let g = line(ui, h.name, true, self.ink, at.right() - x);
        let mut short = g.elided;
        let after = x + g.size().x + GAP;
        put(ui, at, x, g);
        if !h.note.is_empty() {
            let g = line(ui, h.note, false, self.weak, at.right() - after);
            short |= g.elided;
            // A few letters of it say nothing.
            if !g.elided || at.right() - after > 60.0 {
                put(ui, at, after, g);
            }
        }
        if short {
            r.on_hover_text(said);
        }
    }

    /// The notice at the right end; returns where it starts.
    fn notice(&mut self, ui: &mut Ui, n: &Notice, fit: &Fit) -> f32 {
        let close = icon::button_size(ICON).x;
        let back = (fit.back.as_ref()).map_or(0.0, |b| button_wide(ui, b) + GAP);
        let said = match fit.said.as_str() {
            "" => 0.0,
            s => wide(ui, s, false) + GAP,
        };
        let start = self.rect.right() - 8.0 - close - back - said - GAP - 9.0;
        // Laid out from its own left, then on with the path.
        let path = std::mem::replace(&mut self.x, start);
        let whole = format!("{} {}", n.who, n.did);
        let at = self.take(9.0 + if said > 0.0 { said } else { 0.0 });
        let r = ui.interact(at, ui.scope_id().with("notice"), Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, &whole));
        // Said by a screen reader as it comes, once.
        ui.ctx().accesskit_node_builder(r.id, |b| {
            b.set_live(egui::accesskit::Live::Polite);
        });
        let colour = held(n.colour, self.fill, ON_BACKGROUND);
        let dot = pos2(at.left() + 4.5, at.center().y);
        ui.painter().circle_filled(dot, 4.5, colour);
        if said > 0.0 {
            let g = line(ui, &fit.said, false, self.ink, f32::INFINITY);
            put(ui, at, at.left() + 9.0 + GAP, g);
        }
        if fit.said != whole {
            r.on_hover_text(&whole);
        }
        if let (Some(b), Some(text)) = (n.back, &fit.back) {
            let at = self.take(button_wide(ui, text));
            let said = format!("Back to {b}");
            let text = (text.as_str(), said.as_str());
            if self
                .button(ui, at, ("notice", 0), Lead::None, text)
                .clicked()
            {
                self.chosen = Some(Chosen::NoticeBack);
            }
        }
        // It can be closed whatever else can't be pressed.
        let held = self.refused.take();
        if self.icon(ui, Icon::X, "Close the notice", Ok(())).clicked() {
            self.chosen = Some(Chosen::NoticeClose);
        }
        self.refused = held;
        self.x = path;
        start
    }
}

fn picks(ui: &mut Ui, step: usize, from: &[&str]) -> Option<Chosen> {
    let mut chosen = None;
    egui::ScrollArea::vertical()
        .max_height(320.0)
        .show(ui, |ui| {
            for (k, name) in from.iter().enumerate() {
                if ui.button(*name).clicked() {
                    chosen = Some(Chosen::Pick(step, k));
                }
            }
        });
    chosen
}
