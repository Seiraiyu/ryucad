//! A long list's rows, laid out only where the list shows them (#2594).
//! Rows may differ in height and change it (a row's words opened), so each
//! keeps the height it last had; egui's `show_rows` wants one for all.

use eframe::egui;

/// How far beyond the visible part rows are still laid out, points: the
/// next ones are there as the list scrolls.
const MARGIN: f32 = 60.0;

/// What a list keeps between frames: each row's height, with the space
/// below it, as last laid out. `None` until it was.
#[derive(Clone, Debug, Default)]
pub struct Heights {
    rows: Vec<Option<f32>>,
    /// The height of the first row ever laid out: what a row not seen yet
    /// takes. It never changes, since rows in view that changed it would
    /// move the rows in view: a list of two heights then showed two places
    /// in turn, a frame each, with nobody scrolling.
    guess: Option<f32>,
}

impl Heights {
    /// Lays out the rows of `0..n` that show in `ui`'s visible part (a
    /// scroll area's) with `row`, which must name its widgets by the row's
    /// number, and leaves the others' room empty.
    pub fn show(&mut self, ui: &mut egui::Ui, n: usize, mut row: impl FnMut(&mut egui::Ui, usize)) {
        self.rows.resize(n, None);
        let clip = ui.clip_rect();
        let (top, bottom) = (clip.top() - MARGIN, clip.bottom() + MARGIN);
        // The room of rows passed over, taken in one step.
        let mut room = 0.0;
        for i in 0..n {
            let at = ui.cursor().top() + room;
            if let Some(h) = self.rows[i].or(self.guess)
                && (at + h < top || at > bottom)
            {
                room += h;
                continue;
            }
            if room > 0.0 {
                ui.add_space(room);
                room = 0.0;
            }
            let from = ui.cursor().top();
            row(ui, i);
            let h = ui.cursor().top() - from;
            self.rows[i] = Some(h);
            self.guess.get_or_insert(h);
        }
        if room > 0.0 {
            ui.add_space(room);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One frame of a 200-point list of `n` rows, `tall` ones 50 points
    /// high and the rest 20, scrolled to `to`: which rows were laid out,
    /// and the content's height.
    fn frame(
        ctx: &egui::Context,
        kept: &mut Heights,
        n: usize,
        tall: &dyn Fn(usize) -> bool,
        to: f32,
    ) -> (Vec<usize>, f32) {
        let mut drawn = Vec::new();
        let mut height = 0.0;
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(300.0, 200.0),
            )),
            ..Default::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            let out = egui::ScrollArea::vertical()
                .vertical_scroll_offset(to)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    kept.show(ui, n, |ui, i| {
                        drawn.push(i);
                        let h = if tall(i) { 50.0 } else { 20.0 };
                        ui.allocate_space(egui::vec2(100.0, h));
                    });
                });
            height = out.content_size.y;
        });
        out.textures_delta.clear();
        (drawn, height)
    }

    #[test]
    fn only_the_rows_shown_are_laid_out_and_the_rest_keep_their_room() {
        let ctx = egui::Context::default();
        let mut kept = Heights::default();
        let (drawn, height) = frame(&ctx, &mut kept, 10_000, &|_| false, 0.0);
        assert_eq!(drawn[0], 0);
        assert!(drawn.len() < 20, "the first frame too: {}", drawn.len());
        assert_eq!(height, 200_000.0);
        let (drawn, _) = frame(&ctx, &mut kept, 10_000, &|_| false, 100_000.0);
        assert!(
            drawn.contains(&5_000) && drawn.contains(&5_009),
            "{drawn:?}"
        );
        assert!(drawn.len() < 20, "{}", drawn.len());
        let (drawn, height) = frame(&ctx, &mut kept, 10_000, &|_| false, 199_800.0);
        assert_eq!(drawn.last(), Some(&9_999), "the end is reached");
        assert_eq!(height, 200_000.0);
    }

    #[test]
    fn a_row_keeps_the_height_it_had_when_it_goes_out_of_sight() {
        let ctx = egui::Context::default();
        let mut kept = Heights::default();
        let tall = |i: usize| i == 2;
        let (_, height) = frame(&ctx, &mut kept, 1_000, &tall, 0.0);
        assert_eq!(height, 20_030.0);
        let (drawn, height) = frame(&ctx, &mut kept, 1_000, &tall, 10_000.0);
        assert!(!drawn.contains(&2));
        assert_eq!(height, 20_030.0);
        // Fewer rows, then none.
        assert_eq!(frame(&ctx, &mut kept, 3, &tall, 0.0).1, 90.0);
        assert!(frame(&ctx, &mut kept, 0, &tall, 0.0).0.is_empty());
    }

    #[test]
    fn a_list_of_two_heights_stays_still_after_a_long_scroll() {
        let ctx = egui::Context::default();
        let tall = |i: usize| i >= 3_000;
        for to in [20_000.0, 60_000.0, 80_000.0, 90_000.0, 100_000.0] {
            let mut kept = Heights::default();
            frame(&ctx, &mut kept, 5_000, &tall, 0.0);
            let first = frame(&ctx, &mut kept, 5_000, &tall, to).0;
            assert!(!first.is_empty() && first[0] > 900, "{to}: {first:?}");
            for _ in 0..4 {
                assert_eq!(frame(&ctx, &mut kept, 5_000, &tall, to).0, first, "{to}");
            }
        }
    }
}
