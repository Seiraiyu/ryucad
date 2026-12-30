//! How every egui button is drawn (ryucad 59.A): an outline and text in
//! the look's second colour, so a button is told from text at a glance,
//! and one solid button a group in the first ([`main`]). egui says what
//! it is drawing by a widget's classes and where, so fields, lists that
//! drop down, rows, chosen rows and menus keep their own style. This is
//! egui's `experimental` feature; a change of its API stops the build
//! here and nowhere else.

use crate::style::{Contrast, Look, Palette, rgb};
use egui::class::{ClassName, HasClasses as _};
use egui::theme::{DefaultStyle, StyleProvider};
use egui::widget_style::{ButtonStyle, StyleArgs, TextEditStyle, WidgetState};
use egui::{Button, ComboBox, DragValue, Stroke, TextEdit, UiKind};

/// The class of a group's one solid button.
const MAIN: ClassName = ClassName::from_static("ryu::main");

/// How thick a button's outline is, in points.
const OUTLINE: f32 = 1.5;

/// A group's main button: solid in the look's first colour while it can
/// be pressed. Disabled it is an ordinary button, faded as any other, so
/// nothing solid looks pressable when it isn't. At most one a group.
pub fn main<'a>(enabled: bool, title: impl Into<egui::WidgetText>) -> Button<'a> {
    let b = Button::new(title.into());
    if enabled { b.with_class(MAIN) } else { b }
}

/// Buttons in a look, light and dark.
#[derive(Clone, Debug)]
struct Style {
    light: Palette,
    dark: Palette,
}

/// Gives `ctx`'s buttons a look in a contrast.
pub(crate) fn apply(ctx: &egui::Context, look: Look, contrast: Contrast) {
    let s = Style {
        light: look.colours(false, contrast),
        dark: look.colours(true, contrast),
    };
    ctx.replace_widget_theme::<ButtonStyle>(s.clone());
    ctx.replace_widget_theme::<TextEditStyle>(s);
}

/// Whether this is a button by itself rather than a field, a list, a row
/// or a menu's item, which egui draws as buttons too.
fn plain(a: &StyleArgs<'_>) -> bool {
    ![
        DragValue::CLASS,
        ComboBox::CLASS,
        ComboBox::CLASS_OPEN,
        Button::CLASS_SELECTED,
        Button::CLASS_HIDE_FRAME_WHEN_INACTIVE,
        Button::CLASS_NO_FRAME,
    ]
    .iter()
    .any(|c| a.classes.has_class(c.as_str()))
        && !a.stack.contained_in(UiKind::Menu)
}

impl StyleProvider<ButtonStyle> for Style {
    fn style(&mut self, a: &StyleArgs<'_>) -> ButtonStyle {
        let mut s: ButtonStyle = DefaultStyle.style(a);
        let p = if a.style.visuals.dark_mode {
            &self.dark
        } else {
            &self.light
        };
        let layout = &mut s.atom_layout;
        if a.classes.has_class(Button::CLASS_SELECTED.as_str()) {
            // Its fill says it is chosen: no field's border.
            layout.frame = layout
                .frame
                .apply_stroke_and_expansion_without_layout_shift(Stroke::NONE, 0.0);
            return s;
        }
        if !plain(a) {
            return s;
        }
        let pointed = matches!(a.state, WidgetState::Hovered | WidgetState::Active);
        let main = a.classes.has_class(MAIN.as_str());
        let (fill, text) = match (main, pointed) {
            (true, _) => (p.accent, p.on_accent),
            (false, true) => (p.hover, p.strip_text),
            (false, false) => (p.raised, p.tool),
        };
        let edge = match (main, a.state) {
            (true, _) if pointed => p.text,
            (true, _) => p.accent,
            // The keyboard's own mark, as every other control has it.
            (false, WidgetState::Active) => p.focus,
            (false, _) => p.tool,
        };
        // The outline takes its room from the padding, the same in every
        // state, so no button moves under the pointer.
        layout.frame = layout
            .frame
            .fill(rgb(fill))
            .apply_stroke_and_expansion_without_layout_shift(Stroke::new(OUTLINE, rgb(edge)), 0.0);
        layout.text_style.color = rgb(text);
        s
    }
}

impl StyleProvider<TextEditStyle> for Style {
    fn style(&mut self, a: &StyleArgs<'_>) -> TextEditStyle {
        let mut s: TextEditStyle = DefaultStyle.style(a);
        // Text that can only be read has no field's border.
        if a.classes.has_class(TextEdit::CLASS_READ_ONLY.as_str()) {
            let f = s.atom_layout.frame;
            s.atom_layout.frame =
                f.apply_stroke_and_expansion_without_layout_shift(Stroke::NONE, 0.0);
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::class::Classes;
    use egui::{Color32, MenuBar, Ui};

    const STATES: [WidgetState; 3] = [
        WidgetState::Inactive,
        WidgetState::Hovered,
        WidgetState::Active,
    ];

    /// Draws `body` in every look, theme and contrast.
    fn everywhere(mut body: impl FnMut(&mut Ui, &Palette, &str)) {
        for look in [Look::Drafting, Look::Graphite, Look::Studio] {
            for contrast in [Contrast::Normal, Contrast::High] {
                for dark in [false, true] {
                    let ctx = egui::Context::default();
                    crate::style::apply(&ctx, look, contrast);
                    ctx.set_theme(if dark {
                        egui::Theme::Dark
                    } else {
                        egui::Theme::Light
                    });
                    let p = look.colours(dark, contrast);
                    let name = format!("{look:?} {contrast:?} dark={dark}");
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| body(ui, &p, &name));
                    out.textures_delta.clear();
                }
            }
        }
    }

    /// How a control of these classes is drawn: outline, fill and text.
    fn drawn(ui: &Ui, classes: &[ClassName], state: WidgetState) -> (Stroke, Color32, Color32) {
        let l = styled(ui, classes, state).atom_layout;
        (l.frame.stroke, l.frame.fill, l.text_style.color)
    }

    fn styled(ui: &Ui, classes: &[ClassName], state: WidgetState) -> ButtonStyle {
        let mut all = Classes::default();
        for c in classes {
            all = all.with_class(c.clone());
        }
        // The style `apply` registered, asked for a state with no pointer
        // there to make it.
        ui.get_widget_style::<ButtonStyle>(&StyleArgs {
            classes: &all,
            state,
            stack: ui.stack(),
            style: ui.style(),
            ctx: ui.ctx(),
        })
    }

    #[test]
    fn a_plain_button_is_outlined_and_reads_pointed_at_too() {
        everywhere(|ui, p, name| {
            let (edge, fill, text) = drawn(ui, &[], WidgetState::Inactive);
            assert_eq!((edge.width, edge.color), (OUTLINE, rgb(p.tool)), "{name}");
            assert_eq!((fill, text), (rgb(p.raised), rgb(p.tool)), "{name}");
            let (_, fill, text) = drawn(ui, &[], WidgetState::Hovered);
            assert_eq!((fill, text), (rgb(p.hover), rgb(p.strip_text)), "{name}");
            let (edge, ..) = drawn(ui, &[], WidgetState::Active);
            assert_eq!(edge.color, rgb(p.focus), "{name}: the keyboard's mark");
            let small = drawn(ui, &[Button::CLASS_SMALL], WidgetState::Inactive);
            assert_eq!(small.0.color, rgb(p.tool), "{name}");
            // Nothing moves under the pointer.
            let sizes = STATES.map(|s| styled(ui, &[], s).atom_layout.frame.total_margin().sum());
            assert!(sizes.iter().all(|s| *s == sizes[0]), "{name}: {sizes:?}");
        });
    }

    #[test]
    fn the_main_button_is_solid_only_while_it_can_be_pressed() {
        everywhere(|ui, p, name| {
            for state in STATES {
                let (_, fill, text) = drawn(ui, &[MAIN], state);
                assert_eq!((fill, text), (rgb(p.accent), rgb(p.on_accent)), "{name}");
            }
            assert!(main(true, "Apply").has_class(MAIN.as_str()));
            assert!(!main(false, "Apply").has_class(MAIN.as_str()));
        });
    }

    #[test]
    fn fields_lists_rows_and_menus_are_no_plain_buttons() {
        everywhere(|ui, p, name| {
            for class in [DragValue::CLASS, ComboBox::CLASS] {
                let (edge, _, text) = drawn(ui, &[class], WidgetState::Inactive);
                assert_eq!(edge.color, rgb(p.field_border), "{name}");
                assert_eq!(text, rgb(p.text), "{name}");
            }
            let row = [Button::CLASS_FRAME, Button::CLASS_HIDE_FRAME_WHEN_INACTIVE];
            let (edge, fill, text) = drawn(ui, &row, WidgetState::Inactive);
            let clear = Color32::TRANSPARENT;
            assert_eq!((edge.color, fill), (clear, clear), "{name}");
            assert_eq!(text, rgb(p.text), "{name}");
            let (_, fill, _) = drawn(ui, &row, WidgetState::Hovered);
            assert_eq!(fill, rgb(p.hover), "{name}");
            let (edge, fill, text) = drawn(ui, &[Button::CLASS_SELECTED], WidgetState::Inactive);
            assert_eq!(edge, Stroke::NONE, "{name}");
            assert_eq!((fill, text), (rgb(p.select_bg), rgb(p.select_fg)), "{name}");
            MenuBar::new().ui(ui, |ui| {
                let (edge, _, text) = drawn(ui, &[], WidgetState::Inactive);
                assert_eq!((edge, text), (Stroke::NONE, rgb(p.text)), "{name}");
            });
        });
    }
}
