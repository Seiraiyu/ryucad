//! The strip across a window's top (ryucad 59.A): the app's name, its
//! menus, and at the right what is open.

use crate::style::{Contrast, Look, Palette, rgb};
use egui::{Align, Layout, Margin, Stroke};

/// How tall the band is, in points.
pub const HEIGHT: f32 = 28.0;
/// Room between the menus and what is open.
const GAP: f32 = 24.0;

/// Draws the band: `app` in the look's mark, `menus` as a menu bar's, and
/// `open` (what is open, empty for nothing) at the right, cut short with
/// an ellipsis where the window is narrow and whole on hover. The menus
/// themselves drop down in the window's own colours.
pub fn show<R>(
    ui: &mut egui::Ui,
    (look, contrast): (Look, Contrast),
    app: &str,
    open: &str,
    menus: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let p = look.colours(ui.visuals().dark_mode, contrast);
    let edge = if contrast == Contrast::High {
        Stroke::new(1.0, rgb(p.border_strong))
    } else {
        Stroke::NONE
    };
    let frame = egui::Frame::new()
        .fill(rgb(p.band))
        .inner_margin(Margin::symmetric(10, 0));
    let shown = egui::Panel::top("band")
        .frame(frame)
        .exact_size(HEIGHT)
        .show_separator_line(false)
        .show(ui, |ui| {
            egui::MenuBar::new()
                .style(move |s: &mut egui::Style| on_band(s, &p))
                .ui(ui, |ui| {
                    ui.set_min_height(HEIGHT);
                    name(ui, app, &p);
                    let r = menus(ui);
                    if !open.is_empty() && ui.available_width() > GAP {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.set_max_width(ui.available_width() - GAP);
                            ui.add(egui::Label::new(open).truncate());
                        });
                    }
                    r
                })
                .inner
        });
    let rect = shown.response.rect;
    ui.painter()
        .hline(rect.x_range(), rect.bottom() - 0.5, edge);
    shown.inner
}

/// The app's name. Painted, not a label: the window's title already says
/// it to a screen reader.
fn name(ui: &mut egui::Ui, app: &str, p: &Palette) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let galley = ui
        .painter()
        .layout_job(egui::text::LayoutJob::single_section(
            app.to_owned(),
            crate::fonts::bold(font, rgb(p.band_mark)),
        ));
    let size = egui::vec2(galley.size().x, HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let at = egui::pos2(rect.left(), rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, rgb(p.band_mark));
    ui.add_space(8.0);
}

/// A menu's button on the band: the band's text, on a lighter patch of
/// the band when it is pointed at or open.
fn on_band(s: &mut egui::Style, p: &Palette) {
    egui::containers::menu::menu_style(s);
    s.spacing.button_padding = egui::vec2(6.0, 0.0);
    let text = rgb(p.band_text);
    let patch = text.gamma_multiply(0.2);
    let w = &mut s.visuals.widgets;
    for state in [
        &mut w.noninteractive,
        &mut w.inactive,
        &mut w.hovered,
        &mut w.active,
        &mut w.open,
    ] {
        state.fg_stroke.color = text;
    }
    for state in [&mut w.hovered, &mut w.active, &mut w.open] {
        state.weak_bg_fill = patch;
        state.bg_fill = patch;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Color32, Rect, Shape};

    /// Every text painted: what it says, where and in what colour.
    fn texts(shapes: &[egui::epaint::ClippedShape]) -> Vec<(String, Rect, Color32, bool)> {
        fn walk(s: &Shape, out: &mut Vec<(String, Rect, Color32, bool)>) {
            match s {
                Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                Shape::Text(t) => {
                    let f = t.galley.job.sections[0].format.color;
                    let c = if f == Color32::PLACEHOLDER {
                        t.fallback_color
                    } else {
                        f
                    };
                    let c = t.override_text_color.unwrap_or(c);
                    out.push((
                        t.galley.text().to_owned(),
                        t.visual_bounding_rect(),
                        c,
                        t.galley.elided,
                    ));
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    fn draw(
        width: f32,
        open: &str,
        clicks: Option<egui::Pos2>,
    ) -> Vec<(String, Rect, Color32, bool)> {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        crate::style::apply(&ctx, Look::Drafting, Contrast::Normal);
        ctx.set_theme(egui::Theme::Light);
        let mut last = Vec::new();
        // Time passes, so a menu's fade ends.
        for k in 0..10 {
            let mut input = egui::RawInput {
                time: Some(f64::from(k) * 0.2),
                screen_rect: Some(Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 400.0),
                )),
                ..Default::default()
            };
            if let Some(pos) = clicks {
                input.events.push(egui::Event::PointerMoved(pos));
                if k == 2 || k == 3 {
                    input.events.push(egui::Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed: k == 2,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
            let mut out = ctx.run_ui(input, |ui| {
                show(
                    ui,
                    (Look::Drafting, Contrast::Normal),
                    "ryucad",
                    open,
                    |ui| {
                        for m in ["File", "Edit", "View", "Tools", "Project", "Help"] {
                            ui.menu_button(m, |ui| ui.button(format!("{m} item")));
                        }
                    },
                );
            });
            out.textures_delta.clear();
            last = texts(&out.shapes);
        }
        last
    }

    #[test]
    fn a_narrow_window_cuts_what_is_open_and_never_the_menus() {
        let long = "a_bezel_with_a_very_long_name_indeed, in a_project_whose_name_is_longer_still";
        let find = |t: &[(String, Rect, Color32, bool)], s: &str| {
            t.iter().find(|x| x.0 == s).unwrap().clone()
        };
        let wide = draw(1200.0, long, None);
        let open = find(&wide, long);
        assert!(!open.3, "room for it all");
        assert!(open.1.right() > 1150.0, "at the right: {:?}", open.1);
        assert_eq!(open.2, rgb(Look::Drafting.palette(false).band_text));
        let narrow = draw(640.0, long, None);
        let (help, open) = (find(&narrow, "Help"), find(&narrow, long));
        assert!(open.3, "cut short with an ellipsis");
        assert!(
            open.1.left() >= help.1.right(),
            "{:?} over {:?}",
            open.1,
            help.1
        );
        // No room at all: the menus stay whole.
        let least = draw(330.0, long, None);
        assert!(!find(&least, "Help").3);
    }

    #[test]
    fn a_menu_drops_down_in_the_window_s_own_colours() {
        let at = draw(900.0, "", None)
            .iter()
            .find(|t| t.0 == "File")
            .unwrap()
            .1
            .center();
        let open = draw(900.0, "", Some(at));
        let p = Look::Drafting.palette(false);
        let colour = |s: &str| open.iter().find(|t| t.0 == s).expect("shown").2;
        assert_eq!(colour("File"), rgb(p.band_text));
        assert_eq!(colour("File item"), rgb(p.text));
    }
}
