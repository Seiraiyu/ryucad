//! A long list's rows, laid out only where the list shows them (#2594).
//! Rows may differ in height and change it (a row's words opened), so each
//! keeps the height it last had; egui's `show_rows` wants one for all.

use eframe::egui;

/// How far beyond the visible part rows are still laid out, points: the
/// next ones are there as the list scrolls.
const MARGIN: f32 = 60.0;

/// What a list keeps between frames: each row's height, with the space
/// below it, as last laid out, and where the keyboard is.
#[derive(Clone, Debug, Default)]
pub struct Heights {
    /// Each row's sort and height. `None` until it was laid out.
    rows: Vec<Option<(bool, f32)>>,
    /// The height of the first row ever laid out of each sort, headed or
    /// not: what a row of it not seen yet takes. It never changes, since
    /// rows in view that changed it would move the rows in view: a list of
    /// two heights then showed two places in turn, a frame each, with
    /// nobody scrolling.
    guess: [Option<f32>; 2],
    /// The widget with the keyboard's focus, and the row it is in.
    focus: Option<(egui::Id, usize)>,
    /// Whether a row laid out so far held something the keyboard can
    /// reach. A list of plain texts has nothing for Tab to come in by.
    keys: bool,
}

impl Heights {
    /// Lays out the rows of `0..n` that show in `ui`'s visible part (a
    /// scroll area's) with `row`, and leaves the others' room empty.
    pub fn show(&mut self, ui: &mut egui::Ui, n: usize, row: impl FnMut(&mut egui::Ui, usize)) {
        self.show_headed(ui, n, |_| false, row);
    }

    /// As [`Heights::show`], where the rows `headed` names have a heading
    /// over them, drawn by `row` too: their heights are guessed apart.
    ///
    /// Tab goes through every row, in view or not: the rows next to the one
    /// with the focus are laid out wherever they are, and so are the first
    /// and the last, which the focus comes in by, once a row held something
    /// that takes it. What it reaches is scrolled into view.
    pub fn show_headed(
        &mut self,
        ui: &mut egui::Ui,
        n: usize,
        headed: impl Fn(usize) -> bool,
        mut row: impl FnMut(&mut egui::Ui, usize),
    ) {
        self.rows.resize(n, None);
        let clip = ui.clip_rect();
        let (top, bottom) = (clip.top() - MARGIN, clip.bottom() + MARGIN);
        let held = self.focus.map(|(_, k)| k);
        // Each row laid out, and the widgets it put in the layer.
        let mut drawn = Vec::new();
        // The room of rows passed over, taken in one step.
        let mut room = 0.0;
        for i in 0..n {
            let sort = headed(i);
            let at = ui.cursor().top() + room;
            let known = self.rows[i].filter(|(s, _)| *s == sort).map(|(_, h)| h);
            let keys =
                self.keys && (i == 0 || i + 1 == n) || held.is_some_and(|k| k.abs_diff(i) <= 1);
            if let Some(h) = known.or(self.guess[usize::from(sort)])
                && (at + h < top || at > bottom)
                && !keys
            {
                room += h;
                continue;
            }
            if room > 0.0 {
                ui.add_space(room);
                room = 0.0;
            }
            let (from, first) = (ui.cursor().top(), widgets(ui));
            // Named by its number alone: what a row is named otherwise depends
            // on how many are laid out above it, and one that changes its
            // name loses the focus.
            let id = ui.unique_id().with(("row", i));
            ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| row(ui, i));
            let put = first..widgets(ui);
            self.keys = self.keys || reachable(ui, put.clone());
            drawn.push((i, put));
            let h = ui.cursor().top() - from;
            self.rows[i] = Some((sort, h));
            self.guess[usize::from(sort)].get_or_insert(h);
        }
        if room > 0.0 {
            ui.add_space(room);
        }
        self.follow(ui, &drawn);
    }

    /// Finds the row the keyboard's focus is in, and scrolls to what it has
    /// just reached.
    fn follow(&mut self, ui: &egui::Ui, drawn: &[(usize, std::ops::Range<usize>)]) {
        let was = self.focus.take();
        let Some(id) = ui.memory(|m| m.focused()) else {
            return;
        };
        let found = ui.ctx().viewport(|v| {
            let all = &v.this_pass.widgets;
            let (layer, at) = all.order(id)?;
            Some((layer, at, all.get(id)?.rect))
        });
        let Some((layer, at, rect)) = found else {
            return;
        };
        if layer != ui.layer_id() {
            return;
        }
        self.focus = (drawn.iter())
            .find(|(_, w)| w.contains(&at))
            .map(|(k, _)| (id, *k));
        // A click is on what is in view already, and must not move it.
        let pointer = ui.input(|i| i.pointer.any_down() || i.pointer.any_released());
        if self.focus.is_some() && was.map(|(w, _)| w) != Some(id) && !pointer {
            ui.scroll_to_rect(rect, None);
        }
    }
}

/// How many widgets `ui`'s layer holds so far in this frame.
fn widgets(ui: &egui::Ui) -> usize {
    let layer = ui.layer_id();
    ui.ctx().viewport(|v| {
        let mut all = v.this_pass.widgets.layers();
        all.find(|(l, _)| **l == layer).map_or(0, |(_, w)| w.len())
    })
}

/// Whether the keyboard can reach one of these widgets of `ui`'s layer.
fn reachable(ui: &egui::Ui, put: std::ops::Range<usize>) -> bool {
    let layer = ui.layer_id();
    ui.ctx().viewport(|v| {
        let mut all = v.this_pass.widgets.layers();
        let of = all
            .find(|(l, _)| **l == layer)
            .and_then(|(_, w)| w.get(put));
        of.is_some_and(|w| w.iter().any(|w| w.enabled && w.sense.is_focusable()))
    })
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
    type Keys = (Heights, usize);

    /// A list of `n` buttons, every tenth with a heading over it, between
    /// two others, in a view 200 points high.
    fn buttons(n: usize) -> egui_kittest::Harness<'static, Keys> {
        let mut h = egui_kittest::Harness::builder()
            .with_size(egui::vec2(300.0, 200.0))
            .build_ui_state(
                |ui, (kept, n): &mut Keys| {
                    let _ = ui.button("before");
                    egui::ScrollArea::vertical()
                        .max_height(140.0)
                        .show(ui, |ui| {
                            let headed = |i: usize| i.is_multiple_of(10);
                            kept.show_headed(ui, *n, headed, |ui, i| {
                                if headed(i) {
                                    ui.label(format!("heading {i}"));
                                }
                                let _ = ui.button(format!("row {i}"));
                            });
                        });
                    let _ = ui.button("after");
                },
                (Heights::default(), n),
            );
        h.run_steps(4);
        h
    }

    /// What has the focus, and whether it is all in the list's view.
    fn focused(h: &egui_kittest::Harness<'static, Keys>) -> (String, bool) {
        use egui_kittest::kittest::{NodeT, Queryable};
        let n = h.get_by(|n| n.is_focused() && n.label().is_some());
        let (top, bottom) = (h.get_by_label("before"), h.get_by_label("after"));
        let (at, room) = (n.rect(), top.rect().bottom()..=bottom.rect().top());
        let seen = room.contains(&at.top()) && room.contains(&at.bottom());
        (n.accesskit_node().label().unwrap_or_default(), seen)
    }

    /// Tab goes through every row in order and Shift+Tab back, each brought
    /// into view, and both leave the list at its ends.
    #[test]
    fn the_keyboard_reaches_every_row_both_ways() {
        const N: usize = 60;
        let mut h = buttons(N);
        let mut press = |shift: bool| {
            let m = egui::Modifiers {
                shift,
                ..egui::Modifiers::NONE
            };
            h.key_press_modifiers(m, egui::Key::Tab);
            // The scroll that follows runs over a few frames.
            h.run_steps(25);
            focused(&h)
        };
        assert_eq!(press(false).0, "before");
        for k in 0..N {
            assert_eq!(press(false), (format!("row {k}"), true));
        }
        assert_eq!(press(false).0, "after");
        for k in (0..N).rev() {
            assert_eq!(press(true), (format!("row {k}"), true));
        }
        assert_eq!(press(true).0, "before");
    }

    /// A list the keyboard can come into has its ends laid out wherever it
    /// is scrolled to; one of plain texts only the rows in view.
    #[test]
    fn only_a_list_the_keyboard_can_reach_lays_out_its_ends() {
        for button in [true, false] {
            let ctx = egui::Context::default();
            let mut kept = Heights::default();
            let mut drawn = Vec::new();
            for _ in 0..3 {
                drawn.clear();
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 200.0),
                    )),
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| {
                    egui::ScrollArea::vertical()
                        .vertical_scroll_offset(5_000.0)
                        .show(ui, |ui| {
                            kept.show(ui, 1_000, |ui, i| {
                                drawn.push(i);
                                let text = format!("row {i}");
                                if button {
                                    let _ = ui.button(text);
                                } else {
                                    ui.label(text);
                                }
                            });
                        });
                });
                out.textures_delta.clear();
            }
            let ends = (drawn.contains(&0), drawn.contains(&999));
            assert_eq!(ends, (button, button), "{drawn:?}");
        }
    }

    /// The wheel takes the list away from the row with the focus, and the
    /// next Tab goes on from that row.
    #[test]
    fn a_row_scrolled_out_of_view_keeps_the_focus() {
        let mut h = buttons(500);
        for _ in 0..4 {
            h.key_press(egui::Key::Tab);
            h.run_steps(25);
        }
        assert_eq!(focused(&h), ("row 2".to_owned(), true));
        h.hover_at(egui::pos2(50.0, 100.0));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -3_000.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        });
        h.run_steps(60);
        assert_eq!(focused(&h), ("row 2".to_owned(), false));
        h.key_press(egui::Key::Tab);
        h.run_steps(60);
        assert_eq!(focused(&h), ("row 3".to_owned(), true));
    }

    /// The room of rows not seen yet is right where some have a heading:
    /// the first one's height isn't every row's.
    #[test]
    fn headed_rows_are_guessed_apart() {
        let ctx = egui::Context::default();
        let mut kept = Heights::default();
        let mut height = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let out = egui::ScrollArea::vertical()
                .max_height(200.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let headed = |i: usize| i.is_multiple_of(500);
                    kept.show_headed(ui, 1_000, headed, |ui, i| {
                        let h = if headed(i) { 50.0 } else { 20.0 };
                        ui.allocate_space(egui::vec2(100.0, h));
                    });
                });
            height = out.content_size.y;
        });
        out.textures_delta.clear();
        assert_eq!(height, 998.0 * 20.0 + 2.0 * 50.0);
    }
}
