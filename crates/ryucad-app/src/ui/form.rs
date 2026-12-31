//! The form toolkit (design 199, Form toolkit): the one way forms and
//! dialogs are drawn. A two-column grid of labels and fields; quantity
//! fields that keep their text, check its syntax as it is typed and show
//! the daemon's value beside it; read-only fields with copy buttons; a
//! dirty mark per field; the daemon's refusals on the field they name;
//! one conflict banner; and Apply and Revert at the foot. Enter in a
//! field applies and Esc reverts, and the form says so to its caller
//! ([`Keys`]). What a form may change stays the caller's.

use crate::core::edit::{Changed, Choice, Field, Flag};
use crate::ui::icon::{self, Icon};
use eframe::egui::{self, Color32, RichText};
use ryu_app::panel::Pairs;
use ryu_app::panel::table::{Tone, Typed};
use ryu_app::style;

/// What the keyboard asked of a form this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    /// Enter in one of its fields.
    pub apply: bool,
    /// Esc in one of its fields.
    pub revert: bool,
}

impl Keys {
    pub fn take(&mut self, ui: &egui::Ui, r: &egui::Response) {
        // egui lets go of a single-line field on Enter and Esc.
        if r.lost_focus() {
            let (enter, esc) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            self.apply |= enter;
            self.revert |= esc;
        }
    }
}

/// An expression's field in a table's cell, `name` said for it: framed as
/// a form's is, by what is `typed` in it.
pub fn cell(ui: &mut egui::Ui, name: &str, f: &mut Field, typed: Typed) -> egui::Response {
    let (dirty, wrong) = (f.dirty(), matches!(typed, Typed::Wrong(_)));
    let edit = egui::TextEdit::singleline(&mut f.text).font(egui::TextStyle::Monospace);
    let width = ui.available_width();
    let r = Rows::framed(ui, edit, width, dirty, wrong);
    ui.ctx()
        .accesskit_node_builder(r.id, |b| b.set_label(name.to_owned()));
    if r.changed() {
        f.error = None;
        // Its row's mark and ✓ are the next frame's.
        ui.ctx().request_repaint();
    }
    match dirty {
        true => r.on_hover_text(format!("was {}", f.read)),
        false => r,
    }
}

/// What is typed in `f`: why it can't be written, from its syntax or the
/// daemon's refusal, or that it was changed.
pub fn typed(f: &Field) -> Typed {
    match (f.error.clone(), f.dirty()) {
        (Some(e), _) => Typed::Wrong(e),
        (None, true) => f.syntax().map_or(Typed::Changed, Typed::Wrong),
        (None, false) => Typed::Same,
    }
}

/// The lines under a table: each what is wrong with a row or worth
/// knowing about it, beginning with its name.
pub fn words(ui: &mut egui::Ui, words: &[(Tone, String)]) {
    if words.is_empty() {
        return;
    }
    ryu_app::panel::section(ui, |ui| {
        for (tone, w) in words {
            let v = ui.visuals();
            let colour = match tone {
                Tone::Bad => v.error_fg_color,
                Tone::Warning => v.warn_fg_color,
                Tone::Plain => v.text_color(),
                _ => v.weak_text_color(),
            };
            ui.add(egui::Label::new(RichText::new(w).color(colour)).wrap());
        }
    });
}

/// The accent a dirty field's mark and frame take: the palette's, since
/// in high contrast a selection's text is the background's own colour.
fn accent(ui: &egui::Ui) -> Color32 {
    style::rgb(style::palette(ui).accent)
}

fn danger(ui: &egui::Ui) -> Color32 {
    ui.visuals().error_fg_color
}

/// What a line under a field is: a refusal, or a note on how it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Refusal,
    Info,
}

impl Line {
    fn look(self, v: &egui::Visuals) -> (Icon, Color32) {
        match self {
            Line::Refusal => (Icon::X_CIRCLE, v.error_fg_color),
            Line::Info => (Icon::INFO, v.weak_text_color()),
        }
    }
}

/// How a form's rows are laid out.
enum Look {
    /// A dialog's: a two-column grid.
    Grid,
    /// A panel's, on the shared pieces.
    Panel(Pairs),
}

/// The rows of one form.
pub struct Rows<'a> {
    ui: &'a mut egui::Ui,
    /// The fields' width.
    width: f32,
    look: Look,
    /// Whether anything can be typed: else each value is plain text, what
    /// the file says.
    edit: bool,
    pub keys: Keys,
}

impl Rows<'_> {
    /// `text` and, beside it, what `add` draws, given the label's id: the
    /// label is weak, with the accent's mark when what it labels was
    /// changed.
    fn row<R>(
        &mut self,
        text: &str,
        dirty: bool,
        add: impl FnOnce(&mut egui::Ui, egui::Id) -> R,
    ) -> R {
        match &self.look {
            Look::Grid => {
                let name = label(self.ui, text, dirty).id;
                let r = add(self.ui, name);
                self.ui.end_row();
                r
            }
            Look::Panel(p) => p.row(self.ui, text, dirty && self.edit, add),
        }
    }

    /// A line under a field: what is wrong with it.
    pub fn note(&mut self, text: &str) {
        self.line(text, Line::Refusal)
    }

    /// A line under a field saying how it reads, nothing wrong (#754).
    pub fn info(&mut self, text: &str) {
        self.line(text, Line::Info)
    }

    /// What is drawn under a field, in its column.
    fn under(&mut self, add: impl FnOnce(&mut egui::Ui)) {
        match &self.look {
            Look::Grid => {
                self.ui.label("");
                add(self.ui);
                self.ui.end_row();
            }
            Look::Panel(p) => {
                let from = p.values(self.ui);
                self.ui.horizontal_top(|ui| {
                    ui.add_space(from);
                    add(ui);
                });
            }
        }
    }

    /// Wrapped within the field's width, never past the tile (#743).
    fn line(&mut self, text: &str, kind: Line) {
        let (glyph, colour) = kind.look(self.ui.visuals());
        let width = self.width;
        self.under(|ui| {
            ui.horizontal_top(|ui| {
                ui.set_max_width(width);
                icon::show(ui, glyph, 12.0, colour);
                ui.add(egui::Label::new(RichText::new(text).small().color(colour)).wrap());
            });
        });
    }

    /// A weak mark under a field that is no fault (`unused`), with why
    /// on hover.
    pub fn mark(&mut self, text: &str, why: &str) {
        self.under(|ui| {
            ui.label(RichText::new(text).small().weak())
                .on_hover_text(why);
        });
    }

    /// A field framed as the mockup frames it: the accent when dirty, red
    /// when wrong.
    fn framed(
        ui: &mut egui::Ui,
        edit: egui::TextEdit<'_>,
        width: f32,
        dirty: bool,
        wrong: bool,
    ) -> egui::Response {
        let stroke = if wrong {
            Some(danger(ui))
        } else if dirty {
            Some(accent(ui))
        } else {
            None
        };
        ui.scope(|ui| {
            if let Some(c) = stroke {
                let w = &mut ui.visuals_mut().widgets;
                for s in [&mut w.inactive, &mut w.hovered, &mut w.active] {
                    s.bg_stroke = egui::Stroke::new(1.0, c);
                }
                ui.visuals_mut().selection.stroke = egui::Stroke::new(1.0, c);
            }
            let height = ui.spacing().interact_size.y;
            ui.add_sized([width, height], edit)
        })
        .inner
    }

    /// A quantity or expression: kept as written, its syntax checked as
    /// typed (the fault at its byte), the daemon's value beside it when
    /// what was read isn't a literal, and the daemon's refusal under it.
    pub fn quantity(&mut self, label: &str, f: &mut Field) -> egui::Response {
        self.text_field(label, f, true)
    }

    /// Text that isn't an expression (a name, a skip list, a hex colour).
    pub fn text(&mut self, label: &str, f: &mut Field) -> egui::Response {
        self.text_field(label, f, false)
    }

    fn text_field(&mut self, label: &str, f: &mut Field, expression: bool) -> egui::Response {
        if !self.edit {
            let shown = match &f.value {
                Some(v) => format!("{} = {v}", f.read),
                None => f.read.clone(),
            };
            return self.read(label, &shown);
        }
        let dirty = f.dirty();
        let fault = if expression { f.syntax() } else { None };
        let wrong = fault.is_some() || f.error.is_some();
        let width = self.width;
        let value = f.value.clone().filter(|_| !dirty);
        let text = &mut f.text;
        let r = self.row(label, dirty, |ui, name| {
            ui.horizontal(|ui| {
                let shown = value.as_ref().map(|v| format!("= {v}"));
                let room = shown.as_ref().map_or(0.0, |_| 70.0);
                let edit = egui::TextEdit::singleline(text).font(egui::TextStyle::Monospace);
                let r = Rows::framed(ui, edit, (width - room).max(60.0), dirty, wrong)
                    .labelled_by(name);
                if let Some(v) = shown {
                    ui.weak(RichText::new(v).small());
                }
                r
            })
            .inner
        });
        let r = if dirty {
            let was = if f.read.is_empty() {
                "not set"
            } else {
                &f.read
            };
            r.on_hover_text(format!("was {was}"))
        } else {
            r
        };
        self.keys.take(self.ui, &r);
        if r.changed() {
            f.error = None;
        }
        if let Some(e) = fault.or_else(|| f.error.clone()) {
            self.note(&e);
        }
        r
    }

    /// One of a list, by name.
    pub fn choice(&mut self, label: &str, c: &mut Choice) {
        if !self.edit {
            let read = c.read.clone();
            self.read(label, &read);
            return;
        }
        let dirty = c.dirty();
        let width = match self.look {
            Look::Grid => self.width - 8.0,
            Look::Panel(_) => self.width,
        };
        self.row(label, dirty, |ui, _| {
            let r = egui::ComboBox::from_id_salt(("choice", &c.name))
                .selected_text(&c.chosen)
                .width(width)
                .show_ui(ui, |ui| {
                    for o in &c.options {
                        ui.selectable_value(&mut c.chosen, o.clone(), o);
                    }
                })
                .response;
            let name = c.name.clone();
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, &name));
            if dirty {
                r.on_hover_text(format!("was {}", c.read));
            }
        });
    }

    /// A check box, its text beside it.
    pub fn flag(&mut self, text: &str, f: &mut Flag) {
        let dirty = f.dirty();
        match self.look {
            Look::Grid => self.row("", dirty, |ui, _| {
                ui.checkbox(&mut f.chosen, text);
            }),
            Look::Panel(_) if !self.edit => {
                let said = if f.read { "yes" } else { "no" };
                let line = format!("{text}: {said}");
                self.ui.add(egui::Label::new(line).truncate());
            }
            Look::Panel(_) => {
                let accent = accent(self.ui);
                self.ui.horizontal(|ui| {
                    if dirty {
                        let (at, _) =
                            ui.allocate_exact_size(egui::vec2(5.0, 5.0), egui::Sense::hover());
                        ui.painter().circle_filled(at.center(), 2.5, accent);
                    }
                    ui.checkbox(&mut f.chosen, text);
                });
            }
        }
    }

    /// A value as the file has it, where nothing can be typed.
    fn read(&mut self, label: &str, value: &str) -> egui::Response {
        self.row(label, false, |ui, _| {
            let value = RichText::new(value).monospace();
            ui.add(egui::Label::new(value).truncate())
        })
    }

    /// A value shown, not edited, in the same grid: monospace for
    /// references, revisions and hashes, with a copy button when `copy`
    /// gives what to copy.
    pub fn read_only(&mut self, label: &str, value: &str, mono: bool, copy: Option<&str>) {
        let panel = matches!(self.look, Look::Panel(_));
        self.row(label, false, |ui, _| {
            ui.horizontal(|ui| {
                let text = if mono {
                    RichText::new(value).monospace()
                } else {
                    RichText::new(value)
                };
                let button = icon::button_size(12.0).x + ui.spacing().item_spacing.x;
                if panel {
                    // Shortened to its column, in full on hover.
                    let room = copy.map_or(0.0, |_| button);
                    ui.scope(|ui| {
                        ui.set_max_width((ui.available_width() - room).max(0.0));
                        ui.add(egui::Label::new(text).truncate());
                    });
                } else {
                    ui.label(text);
                }
                if let Some(c) = copy {
                    let title = format!("Copy {label}");
                    if icon::button(ui, Icon::COPY, 12.0, &title, &title, false, Ok(())).clicked() {
                        ui.ctx().copy_text(c.to_owned());
                    }
                }
            });
        });
    }

    /// A control of the caller's in the field's column, its label marked
    /// dirty as `dirty` says; `add` gets the label's id to be labelled by.
    pub fn custom_dirty<R>(
        &mut self,
        label: &str,
        dirty: bool,
        add: impl FnOnce(&mut egui::Ui, egui::Id) -> R,
    ) -> R {
        self.row(label, dirty, add)
    }

    /// Anything else in the field's column, under `label`.
    pub fn custom<R>(&mut self, label: &str, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        self.row(label, false, |ui, _| add(ui))
    }
}

/// A form's grid of labels and fields, `width` the share of the room the
/// fields take. Returns what the keyboard asked of it.
pub fn grid(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    add: impl FnOnce(&mut Rows<'_>),
) -> Keys {
    let width = (ui.available_width() * 0.62).clamp(110.0, 280.0);
    egui::Grid::new(id)
        .num_columns(2)
        .spacing([8.0, 6.0])
        .min_col_width(60.0)
        .show(ui, |ui| {
            let mut rows = Rows {
                ui,
                width,
                look: Look::Grid,
                edit: true,
                keys: Keys::default(),
            };
            add(&mut rows);
            rows.keys
        })
        .inner
}

/// The same rows in a panel (design 1835), as a section's contents:
/// labels and fields as [`Pairs`] lays them out. Where `edit` is false
/// nothing can be typed: each field, choice and check box is plain text
/// saying what the file does, and what was typed is kept. A form that
/// draws no rows takes no room.
pub fn pairs(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    edit: bool,
    add: impl FnOnce(&mut Rows<'_>),
) -> Keys {
    const PAD: f32 = 8.0;
    let top = ui.cursor().top();
    // Two in a row are one section: no gap but the rows' own.
    let last = ui.scope_id().with("pairs' end");
    let now = (ui.ctx().cumulative_pass_nr(), top);
    let joined = ui.data(|d| d.get_temp(last)) == Some(now);
    let spacing = ui.ctx().global_style().spacing.item_spacing;
    let mut at = ui.available_rect_before_wrap();
    at = at.shrink2(egui::vec2(ryu_app::panel::SIDE, 0.0));
    at.min.y += if joined { spacing.y - PAD } else { PAD };
    let mut inner = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(at));
    inner.spacing_mut().item_spacing = spacing;
    let pairs = Pairs::new(&inner);
    let width = (inner.available_width() - pairs.values(&inner)).max(60.0);
    let mut rows = Rows {
        ui: &mut inner,
        width,
        look: Look::Panel(pairs),
        edit,
        keys: Keys::default(),
    };
    add(&mut rows);
    let keys = rows.keys;
    let end = inner.min_rect().bottom();
    if end > at.min.y {
        let used = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=end + PAD);
        ui.advance_cursor_after_rect(used);
        ui.data_mut(|d| d.insert_temp(last, (now.0, ui.cursor().top())));
    }
    keys
}

/// The form's heading: its icon, what it edits as written (the window
/// tests read it), and `• EDITED` in the accent while it is dirty.
pub fn heading(ui: &mut egui::Ui, icon: Option<Icon>, title: &str, dirty: bool) {
    ui.horizontal(|ui| {
        let weak = ui.visuals().weak_text_color();
        if let Some(i) = icon {
            icon::show(ui, i, 16.0, weak);
        }
        ui.heading(title);
        if dirty {
            ui.label(RichText::new("• EDITED").small().strong().color(accent(ui)));
        }
    });
}

/// A label as the toolkit's grids draw them, for grids of their own
/// (settings that apply at once): right-aligned and weak, with the
/// accent's `•` when what it labels was changed.
pub fn label(ui: &mut egui::Ui, text: &str, dirty: bool) -> egui::Response {
    let shown = if dirty {
        format!("• {text}")
    } else {
        text.to_owned()
    };
    let colour = if dirty {
        accent(ui)
    } else {
        ui.visuals().weak_text_color()
    };
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.label(RichText::new(shown).color(colour))
    })
    .inner
}

/// A grid laid out as the toolkit's are, for `columns` columns.
pub fn plain_grid(id: impl std::hash::Hash + std::fmt::Debug, columns: usize) -> egui::Grid {
    egui::Grid::new(id)
        .num_columns(columns)
        .spacing([8.0, 6.0])
        .min_col_width(60.0)
}

/// What the conflict banner's buttons asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Banner {
    /// Keep the values read again (the banner goes).
    Reload,
    /// Put what this window typed back over them.
    KeepMine,
}

/// The one conflict banner: who changed what while this window edited it,
/// each change as `name: theirs (you typed yours)`, Reload, and Keep mine
/// where what was typed still has a place.
pub fn banner(ui: &mut egui::Ui, what: &str, changed: &[Changed]) -> Option<Banner> {
    if changed.is_empty() {
        return None;
    }
    let warn = ui.visuals().warn_fg_color;
    let mut out = None;
    egui::Frame::new()
        .fill(warn.gamma_multiply(0.12))
        .stroke(egui::Stroke::new(1.0, warn.gamma_multiply(0.6)))
        .inner_margin(egui::Margin::same(8))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                icon::show(ui, Icon::WARNING, 14.0, warn);
                ui.label(
                    RichText::new(format!("Someone changed {what} while you edited it.")).strong(),
                );
            });
            ui.label("It now reads:");
            for c in changed {
                ui.label(format!("{}: {} (you typed {})", c.name, c.theirs, c.yours));
            }
            ui.horizontal(|ui| {
                if ui
                    .button("Reload")
                    .on_hover_text("Keep what it reads now")
                    .clicked()
                {
                    out = Some(Banner::Reload);
                }
                // With nothing left to put it back in, it would do nothing.
                if changed.iter().any(|c| !c.gone)
                    && ui
                        .button("Keep mine")
                        .on_hover_text("Put what you typed back, to apply over it")
                        .clicked()
                {
                    out = Some(Banner::KeepMine);
                }
            });
        });
    ui.add_space(6.0);
    out
}

/// A refusal no field holds: a card at the form's top with its title and
/// message, Show (the window's error card: facts, entities, code) and
/// Copy details (the error's JSON). Returns whether Show was pressed
/// (#750).
pub fn error(ui: &mut egui::Ui, e: &ryucad::error::Error) -> bool {
    let red = danger(ui);
    let mut show = false;
    egui::Frame::new()
        .fill(red.gamma_multiply(0.10))
        .stroke(egui::Stroke::new(1.0, red.gamma_multiply(0.6)))
        .inner_margin(egui::Margin::same(6))
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                icon::show(ui, Icon::X_CIRCLE, 14.0, red);
                ui.label(
                    RichText::new(crate::core::feedback::title(e.code))
                        .strong()
                        .color(red),
                );
            });
            ui.label(&e.message);
            ui.horizontal(|ui| {
                show = ui
                    .small_button("Show")
                    .on_hover_text("Open its error card")
                    .clicked();
                if ui.small_button("Copy details").clicked() {
                    ui.ctx().copy_text(crate::core::feedback::Card::of(e).json);
                }
            });
        });
    ui.add_space(6.0);
    show
}

/// What the foot's buttons asked.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Foot {
    pub apply: bool,
    pub revert: bool,
}

/// Revert and Apply at the form's foot, with their keys, disabled while
/// nothing changed or a save is on its way. `names` are their labels
/// (`Apply`, `Revert`; a tile with several forms names them apart).
/// `gate` says what Apply does in the window's mode: disabled, saying
/// which mode allows it, or sent as a suggestion; Revert only puts back
/// what was read, and is never gated.
pub fn foot(
    ui: &mut egui::Ui,
    dirty: bool,
    saving: bool,
    names: (&str, &str),
    gate: &crate::core::modes::Gate,
) -> Foot {
    let mut out = Foot::default();
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let ok = dirty && !saving;
        // The keys are said on hover: shortcut text would join the
        // buttons' names.
        out.revert = ui
            .add_enabled(ok, egui::Button::new(names.1))
            .on_hover_text("Esc in a field")
            .clicked();
        use crate::core::modes::Gate;
        let solid = ok && !matches!(gate, Gate::Refuse(_));
        let apply = ryu_app::buttons::main(solid, names.0);
        let r = match gate {
            Gate::Refuse(why) => ui.add_enabled(false, apply).on_disabled_hover_text(*why),
            Gate::Propose => ui
                .add_enabled(ok, apply)
                .on_hover_text("Enter in a field: sent to the agent as a suggestion"),
            Gate::Send => ui.add_enabled(ok, apply).on_hover_text("Enter in a field"),
        };
        out.apply = r.clicked();
        if saving {
            ui.spinner();
        }
    });
    out
}

/// [`foot`] in a panel: Apply, the main one, then Revert, and neither
/// where the window's mode doesn't let it write. A button shows its name's
/// first word, the panel saying what it writes, and speaks all of it. `tip` is what Apply says
/// on hover besides that it only suggests.
pub fn acts(
    ui: &mut egui::Ui,
    dirty: bool,
    saving: bool,
    names: (&'static str, &'static str),
    tip: &str,
    gate: &crate::core::modes::Gate,
) -> Foot {
    let mut out = Foot::default();
    if !crate::ui::modes::allowed(gate) {
        return out;
    }
    ryu_app::panel::buttons(ui, |ui| {
        let ok = dirty && !saving;
        let short = |name: &'static str| name.split(' ').next().unwrap_or(name);
        let speak = |r: &egui::Response, name: &str| {
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ok, name));
        };
        let apply = ryu_app::buttons::main(ok, short(names.0));
        let tip = match crate::ui::modes::note(gate) {
            "" => tip.to_owned(),
            note => format!("{tip}\n{note}"),
        };
        let r = ui.add_enabled(ok, apply).on_hover_text(tip);
        speak(&r, names.0);
        out.apply = r.clicked();
        let revert = egui::Button::new(short(names.1));
        let r = ui.add_enabled(ok, revert).on_hover_text("Esc in a field");
        speak(&r, names.1);
        out.revert = r.clicked();
        if saving {
            ui.spinner();
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// In high contrast a changed field had no frame at all.
    #[test]
    fn a_changed_fields_frame_is_seen_in_every_look() {
        use ryu_app::style::{Contrast, Look, contrast};
        for look in [Look::Drafting, Look::Graphite, Look::Studio] {
            for high in [Contrast::Normal, Contrast::High] {
                for theme in [egui::Theme::Light, egui::Theme::Dark] {
                    let ctx = egui::Context::default();
                    ryu_app::style::apply(&ctx, look, high);
                    ctx.set_theme(theme);
                    let mut seen = 0.0;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        seen = contrast(accent(ui), ui.visuals().panel_fill);
                    });
                    out.textures_delta.clear();
                    assert!(seen >= 3.0, "{look:?} {high:?} {theme:?}: {seen}");
                }
            }
        }
    }

    #[test]
    fn a_refusal_no_field_holds_offers_show_and_copy_details() {
        let e = ryucad::error::Error::new(
            ryucad::error::Code::InvalidDocument,
            "a cut names the solids it acts on: targets is required",
        );
        let asked = std::rc::Rc::new(std::cell::Cell::new(false));
        let a = asked.clone();
        let mut h = Harness::builder()
            .with_context_setup(crate::ui::fonts::install)
            .build_ui(move |ui| {
                if error(ui, &e) {
                    a.set(true);
                }
            });
        h.run();
        h.get_by_label("Copy details");
        h.get_by_label("Show").click();
        h.run();
        assert!(asked.get());
    }

    #[test]
    fn a_fields_refusal_wraps_within_its_tile() {
        let why =
            "x must be greater than zero for a box; its planes would meet and leave no inside";
        let mut f = Field::new("x", "10 mm".into());
        f.text = "-5 mm".into();
        f.error = Some(why.into());
        let mut h = Harness::builder()
            .with_size(egui::vec2(260.0, 240.0))
            .with_context_setup(crate::ui::fonts::install)
            .build_ui(move |ui| {
                grid(ui, "t", |rows| {
                    rows.quantity("x", &mut f);
                });
            });
        h.run();
        let r = h.get_by_label(why).rect();
        assert!(r.right() <= 260.0, "{r:?}");
        assert!(r.height() > 20.0, "wrapped: {r:?}");
    }

    /// A form of each kind of row, in a panel.
    fn every_row(rows: &mut Rows<'_>, f: &mut (Field, Choice, Flag)) {
        rows.quantity("radius", &mut f.0);
        rows.choice("op", &mut f.1);
        rows.flag("both ways", &mut f.2);
        rows.read_only("target", "bracket/base", true, Some("bracket/base"));
    }

    #[test]
    fn a_panel_s_form_that_can_t_be_edited_is_text_and_keeps_what_was_typed() {
        use egui::accesskit::Role;
        let mut f = Field::new("radius", "wall * 2".into()).valued(Some("6 mm".into()));
        f.text = "4 mm".into();
        f.error = Some("refused".into());
        let flag = Flag {
            name: "both".into(),
            read: true,
            chosen: false,
        };
        let state = (f, Choice::new("op", &["cut", "add"], "cut".into()), flag);
        let edit = std::rc::Rc::new(std::cell::Cell::new(false));
        let e = edit.clone();
        let mut h = Harness::builder()
            .with_size(egui::vec2(283.0, 300.0))
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                move |ui, state: &mut (Field, Choice, Flag)| {
                    pairs(ui, "t", e.get(), |rows| every_row(rows, state));
                },
                state,
            );
        h.run();
        for said in ["wall * 2 = 6 mm", "cut", "both ways: yes", "bracket/base"] {
            h.get_by_label(said);
        }
        for role in [Role::TextInput, Role::ComboBox, Role::CheckBox] {
            assert_eq!(h.query_all_by_role(role).count(), 0, "{role:?}");
        }
        assert!(h.query_by_label("refused").is_none());
        edit.set(true);
        h.run();
        let typed = h.get_by_role(Role::TextInput);
        assert_eq!(typed.value().as_deref(), Some("4 mm"));
        let r = h.get_by_label("refused").rect();
        assert!(r.left() > 110.0, "under its field: {r:?}");
        h.get_by_role(Role::ComboBox);
        // Everything keeps to the panel.
        for n in h.query_all_by(|n| n.label().is_some() && n.raw_bounds().is_some()) {
            assert!(n.rect().right() <= 283.5, "{n:?}");
        }
    }

    #[test]
    fn a_panel_s_form_with_no_rows_takes_no_room() {
        let mut h = Harness::new_ui(|ui| {
            let top = ui.cursor().top();
            pairs(ui, "none", true, |_| {});
            assert_eq!(ui.cursor().top(), top);
            let mut f = Field::new("x", "1 mm".into());
            pairs(ui, "one", true, |rows| {
                rows.quantity("x", &mut f);
            });
            assert!(ui.cursor().top() > top + 16.0);
        });
        h.run();
    }

    #[test]
    fn an_informational_note_isnt_a_refusal() {
        let v = egui::Visuals::dark();
        assert_eq!(Line::Refusal.look(&v), (Icon::X_CIRCLE, v.error_fg_color));
        let (glyph, colour) = Line::Info.look(&v);
        assert_eq!(glyph, Icon::INFO);
        assert_ne!(colour, v.error_fg_color);
    }
}
