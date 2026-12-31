//! Entries one under another, each as tall as what it says: annotations,
//! assumptions. Only those near the panel's view are drawn; the others
//! keep the room they last took, so scrolling stays steady.

use crate::style::{palette, rgb};
use egui::{Rect, Ui, vec2};
use std::collections::HashMap;

/// What an entry never drawn is taken to need.
const GUESS: f32 = 120.0;
/// How far out of view an entry is still drawn, so the keyboard can move
/// on to it.
const NEAR: f32 = 160.0;
/// The line down the side of the chosen one.
const LINE: f32 = 3.0;

/// The heights the entries last took, by their names.
#[derive(Clone, Debug, Default)]
pub struct Entries {
    heights: HashMap<String, f32>,
    /// How many the last frame drew.
    pub drawn: usize,
}

impl Entries {
    /// Draws the entries `ids` in order, each by `add`; `chosen` has a line
    /// in the accent down its side.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        ids: &[String],
        chosen: Option<&str>,
        mut add: impl FnMut(&mut Ui, &str),
    ) {
        if self.heights.len() > 2 * ids.len() + 64 {
            self.heights.retain(|k, _| ids.contains(k));
        }
        self.drawn = 0;
        let view = ui.clip_rect().expand(NEAR);
        for id in ids {
            let top = ui.cursor().min;
            let known = self.heights.get(id).copied();
            let size = vec2(ui.available_width(), known.unwrap_or(GUESS));
            if !view
                .y_range()
                .intersects(Rect::from_min_size(top, size).y_range())
            {
                ui.allocate_space(size);
                continue;
            }
            self.drawn += 1;
            let b = egui::UiBuilder::new().id_salt(id);
            let rect = ui.scope_builder(b, |ui| add(ui, id)).response.rect;
            if known != Some(rect.height()) {
                self.heights.insert(id.clone(), rect.height());
                ui.ctx().request_repaint();
            }
            if chosen == Some(id) {
                let line = Rect::from_min_size(rect.min, vec2(LINE, rect.height()));
                ui.painter().rect_filled(line, 0.0, rgb(palette(ui).accent));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Pos2, RawInput};

    /// One frame of a thousand entries 50 tall, scrolled `down`, in a view
    /// 400 tall: which were drawn.
    fn frame(ctx: &egui::Context, e: &mut Entries, down: f32) -> Vec<usize> {
        let ids: Vec<String> = (0..1000).map(|k| k.to_string()).collect();
        let mut drawn = Vec::new();
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(300.0, 400.0))),
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let scroll = egui::ScrollArea::vertical().vertical_scroll_offset(down);
            scroll.show(ui, |ui| {
                crate::panel::stack(ui, |ui| {
                    e.show(ui, &ids, None, |ui, id| {
                        drawn.push(id.parse().unwrap());
                        ui.allocate_space(vec2(100.0, 50.0));
                    });
                });
            });
        });
        out.textures_delta.clear();
        drawn
    }

    #[test]
    fn a_thousand_entries_draw_those_in_view_and_keep_their_room() {
        let ctx = egui::Context::default();
        crate::fonts::install(&ctx);
        let look = crate::style::Look::Drafting;
        crate::style::apply(&ctx, look, crate::style::Contrast::Normal);
        let mut e = Entries::default();
        for _ in 0..6 {
            frame(&ctx, &mut e, 0.0);
        }
        // 400 tall and 160 more: those the first frames guessed at have
        // their own height by now.
        let top = frame(&ctx, &mut e, 0.0);
        assert_eq!((top[0], e.drawn), (0, top.len()));
        assert!((8..=13).contains(&top.len()), "{top:?}");
        // Scrolled a little at a time, each keeps the height it had, so
        // what is 600 down is the 12th.
        for k in 1..=30 {
            frame(&ctx, &mut e, 20.0 * k as f32);
        }
        let down = frame(&ctx, &mut e, 600.0);
        assert!((8..=10).contains(&down[0]), "{down:?}");
        assert!(down.contains(&12) && down.len() <= 16, "{down:?}");
    }
}
