//! A tile's tab, drawn the same in every window (ryucad 59.A).

use crate::icon::Icon;
use crate::style::{Palette, rgb};
use egui::{Role, Sense, Stroke, TextStyle, Vec2, WidgetInfo, vec2};
use egui_tiles::{Behavior, TabState, TileId, Tiles};

/// How tall a tab bar is, in points.
pub const HEIGHT: f32 = 26.0;
/// How big a tab's icon is, and the room after it.
const ICON: Vec2 = vec2(14.0, 5.0);
/// How thick the open tab's line is.
const LINE: f32 = 3.0;

/// The tab bar's own colour, for a behaviour's `tab_bar_color`.
pub fn bar(visuals: &egui::Visuals) -> egui::Color32 {
    visuals.faint_bg_color
}

/// What a tab has besides its title.
#[derive(Clone, Copy, Debug, Default)]
pub struct Extra<'a> {
    /// Its name for a screen reader and on hovering, where the title alone
    /// doesn't say which tile it is.
    pub spoken: Option<&'a str>,
    /// Drawn before the title.
    pub icon: Option<Icon>,
}

/// A tab: the open one on the tile's own colour with a line along its top
/// and bold text, the others weak on the bar. Returns its response and
/// whether its close button closed it. A behaviour's `tab_ui` calls this,
/// then its own `on_tab_button`.
///
/// From egui_tiles 0.18.0's `src/behavior.rs` (MIT OR Apache-2.0,
/// Copyright (c) 2023 Rerun Technologies AB), its debug logging left out;
/// the close button is named for screen readers as `Close <tab>` rather
/// than `Close` (#389).
#[allow(clippy::too_many_arguments)] // `tab_ui`'s own, and ours.
pub fn tab<Pane>(
    b: &mut impl Behavior<Pane>,
    p: &Palette,
    tiles: &mut Tiles<Pane>,
    ui: &mut egui::Ui,
    id: egui::Id,
    tile: TileId,
    state: &TabState,
    extra: Extra,
) -> (egui::Response, bool) {
    let title = b.tab_title_for_tile(tiles, tile).text().to_owned();
    let close_size = Vec2::splat(b.close_button_outer_size());
    let close_pad = 4.0;
    let font = TextStyle::Button.resolve(ui.style());
    let colour = rgb(if state.active { p.text } else { p.text_weak });
    // As wide as its bold text whether it is open or not, so no tab moves
    // when another is chosen.
    let lay = |format| {
        ui.painter()
            .layout_job(egui::text::LayoutJob::single_section(title.clone(), format))
    };
    let bold = lay(crate::fonts::bold(font.clone(), colour));
    let wide = bold.size().x;
    let galley = if state.active {
        bold
    } else {
        lay(egui::TextFormat::simple(font, colour))
    };

    let margin = b.tab_title_spacing(ui.visuals());
    let before = extra.icon.map_or(0.0, |_| ICON.x + ICON.y);
    let width =
        before + wide + 2.0 * margin + f32::from(state.closable) * (close_pad + close_size.x);
    let (_, rect) = ui.allocate_space(vec2(width, ui.available_height()));
    let draggable = b.is_tile_draggable(tiles, tile);
    let r = ui.interact(
        rect,
        id,
        if draggable {
            Sense::click_and_drag()
        } else {
            Sense::click()
        },
    );
    let r = if draggable {
        r.on_hover_cursor(b.tab_hover_cursor_icon())
    } else {
        r
    };
    r.widget_info(|| {
        let name = extra.spoken.unwrap_or(&title);
        WidgetInfo::selected(Role::Button, ui.is_enabled(), state.active, name)
    });
    let r = match extra.spoken {
        Some(s) => r.on_hover_text(s),
        None => r,
    };

    let mut closed = false;
    if ui.is_rect_visible(rect) && !state.is_being_dragged {
        if state.active {
            // Over the line under the bar too: the tab and its tile are one.
            let whole = rect.with_max_y(rect.bottom() + 1.0);
            ui.painter().rect_filled(whole, 0.0, rgb(p.app));
            let line = rect.with_max_y(rect.top() + LINE);
            ui.painter().rect_filled(line, 0.0, rgb(p.accent));
        } else if r.hovered() {
            ui.painter().rect_filled(rect, 0.0, rgb(p.hover));
        }
        let mut at = egui::Align2::LEFT_CENTER
            .align_size_within_rect(galley.size(), rect.shrink(margin))
            .min;
        if let Some(icon) = extra.icon {
            let square = egui::Rect::from_center_size(
                egui::pos2(at.x + ICON.x / 2.0, rect.center().y),
                Vec2::splat(ICON.x),
            );
            crate::icon::paint(ui.painter(), square, icon, p, colour);
            at.x += before;
        }
        if r.hovered() && !state.active {
            ui.painter()
                .galley_with_override_text_color(at, galley, rgb(p.text));
        } else {
            ui.painter().galley(at, galley, colour);
        }
        if state.closable {
            let close =
                egui::Align2::RIGHT_CENTER.align_size_within_rect(close_size, rect.shrink(margin));
            let cr = ui
                .interact(
                    close,
                    ui.auto_id_with("tab_close_btn"),
                    Sense::click_and_drag(),
                )
                .on_hover_cursor(egui::CursorIcon::Default);
            cr.widget_info(|| {
                WidgetInfo::labeled(Role::Button, ui.is_enabled(), format!("Close {title}"))
            });
            let cross = close.shrink(b.close_button_inner_margin());
            let c = rgb(if cr.hovered() { p.text } else { p.text_weak });
            let stroke = Stroke::new(1.0, c);
            ui.painter()
                .line_segment([cross.left_top(), cross.right_bottom()], stroke);
            ui.painter()
                .line_segment([cross.right_top(), cross.left_bottom()], stroke);
            if (cr.clicked() || r.clicked_by(egui::PointerButton::Middle))
                && b.on_tab_close(tiles, tile)
            {
                tiles.remove(tile);
                closed = true;
            }
        }
    }
    (r, closed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::style::{Contrast, Look};

    struct Two {
        p: Palette,
        icon: Option<Icon>,
        widths: Vec<(String, bool, f32)>,
    }

    impl Behavior<&'static str> for Two {
        fn pane_ui(
            &mut self,
            _: &mut egui::Ui,
            _: TileId,
            _: &mut &'static str,
        ) -> egui_tiles::UiResponse {
            egui_tiles::UiResponse::None
        }
        fn tab_title_for_pane(&mut self, pane: &&'static str) -> egui::WidgetText {
            (*pane).into()
        }
        fn is_tab_closable(&self, _: &Tiles<&'static str>, _: TileId) -> bool {
            true
        }
        fn tab_ui(
            &mut self,
            tiles: &mut Tiles<&'static str>,
            ui: &mut egui::Ui,
            id: egui::Id,
            tile: TileId,
            state: &TabState,
        ) -> egui::Response {
            let p = self.p;
            let extra = Extra {
                icon: self.icon,
                spoken: None,
            };
            let (r, _) = tab(self, &p, tiles, ui, id, tile, state, extra);
            let title = self.tab_title_for_tile(tiles, tile).text().to_owned();
            self.widths.push((title, state.active, r.rect.width()));
            r
        }
    }

    /// Each tab's width, open and closed, all with `icon`.
    fn widths(icon: Option<Icon>) -> Vec<(String, bool, f32)> {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        crate::style::apply(&ctx, Look::Drafting, Contrast::Normal);
        let mut tiles = Tiles::default();
        let ids = vec![
            tiles.insert_pane("Properties"),
            tiles.insert_pane("Annotations"),
        ];
        let root = tiles.insert_tab_tile(ids.clone());
        let mut tree = egui_tiles::Tree::new(egui::Id::unique("tabs"), root, tiles);
        let mut b = Two {
            p: Look::Drafting.palette(false),
            icon,
            widths: Vec::new(),
        };
        for open in ids {
            tree.make_active(|t, _| t == open);
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| tree.ui(&mut b, ui));
            out.textures_delta.clear();
        }
        b.widths
    }

    #[test]
    fn a_tab_is_as_wide_open_as_closed() {
        let of = |all: &[(String, bool, f32)], name: &str, on: bool| {
            all.iter().find(|w| w.0 == name && w.1 == on).unwrap().2
        };
        let (plain, icon) = (widths(None), widths(Some(Icon::PART)));
        for name in ["Properties", "Annotations"] {
            for all in [&plain, &icon] {
                assert_eq!(of(all, name, true), of(all, name, false), "{name}");
            }
            // Its icon has room of its own.
            let more = of(&icon, name, true) - of(&plain, name, true);
            assert!((more - ICON.x - ICON.y).abs() < 0.01, "{name}: {more}");
        }
    }
}
