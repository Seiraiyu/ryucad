//! Leaving a project with writes still unanswered (#2628): the window, or
//! ryucad's Close and Open, waits [`BRIEFLY`] for what it sent, then says
//! that it isn't saved yet and lets the person choose. A daemon drops a
//! write that waits for the project's lock once its window has gone
//! (#2620), so a window that just went would lose the edit silently.
//! While it waits the window goes on hearing its daemon, and nothing the
//! person does reaches it.

use crate::link::Writes;
use egui::{Context, Event, Id, Modal, ViewportCommand};
use std::time::{Duration, Instant};

/// How long an unanswered write is waited for before the person is asked.
pub const BRIEFLY: Duration = Duration::from_secs(2);

/// The message's title.
pub const TITLE: &str = "Not saved yet";
/// The button that stops the closing.
pub const STAY: &str = "Don't close";

/// The button that goes without `left` writes, saying what that does.
pub fn leave(left: usize) -> String {
    match left {
        1 => "Close anyway: this change may be lost".to_owned(),
        n => format!("Close anyway: these {n} changes may be lost"),
    }
}

/// What a window waits for before it leaves its project. A window calls
/// [`Closing::logic`] from `App::logic`, and from `App::ui`
/// [`Closing::shield`], draws, then [`Closing::window`].
#[derive(Default)]
pub struct Closing {
    waiting: Option<Waiting>,
    /// The window closes now: that was waited for or chosen.
    sure: bool,
    /// What the person did this frame, kept from the window.
    kept: Option<(Vec<Event>, egui::PointerState)>,
}

struct Waiting {
    writes: Writes,
    since: Instant,
    /// The refusals before it: one more, and the window stays to show it.
    refused: usize,
    asking: bool,
}

impl Closing {
    /// Whether the project can be left now. If not, a write of `writes` is
    /// unanswered, and [`Closing::frame`] says when it can.
    pub fn ask(&mut self, writes: Option<Writes>, now: Instant) -> bool {
        if self.waiting.is_some() {
            return false;
        }
        let Some(writes) = writes.filter(|w| w.waiting() > 0) else {
            return true;
        };
        self.waiting = Some(Waiting {
            since: now,
            refused: writes.refused(),
            asking: false,
            writes,
        });
        false
    }

    /// Whether the project is being left: the window takes no input.
    pub fn waiting(&self) -> bool {
        self.waiting.is_some()
    }

    /// From `App::logic`, all that eframe runs of a window that is minimized
    /// or covered: holds its close back too, and has it drawn from then on.
    /// Whether it held one.
    pub fn logic(&mut self, ctx: &Context, writes: Option<Writes>, now: Instant) -> bool {
        let held = self.hold(ctx, writes, now);
        if self.waiting() && ctx.input(|i| i.viewport().visible()) == Some(false) {
            ctx.send_viewport_cmd(ViewportCommand::RequestPaintWhileHidden);
        }
        held
    }

    /// Before the window draws: keeps the keyboard and the pointer from it
    /// while it waits, for the message drawn after it.
    pub fn shield(&mut self, ctx: &Context) {
        if self.waiting() {
            self.kept = Some(ctx.input_mut(|i| {
                (
                    std::mem::take(&mut i.events),
                    std::mem::take(&mut i.pointer),
                )
            }));
        }
    }

    /// One frame of the wait, drawn over the window: true once, when the
    /// project can be left.
    pub fn frame(&mut self, ctx: &Context, now: Instant) -> bool {
        if let Some((events, pointer)) = self.kept.take() {
            ctx.input_mut(|i| {
                i.events = events;
                i.pointer = pointer;
            });
        }
        let Some(w) = &mut self.waiting else {
            return false;
        };
        let left = w.writes.waiting();
        if left == 0 {
            // A refused write's error is on the window: it stays.
            let saved = w.writes.refused() == w.refused;
            self.waiting = None;
            return saved;
        }
        let waited = now.saturating_duration_since(w.since);
        if waited < BRIEFLY {
            ctx.request_repaint_after(BRIEFLY - waited);
            // Unseen, and over the whole window; not the message's own
            // area, whose size egui would take from it.
            Modal::new(Id::unique("closing unseen"))
                .backdrop_color(egui::Color32::TRANSPARENT)
                .frame(egui::Frame::NONE)
                .show(ctx, |_| {});
            return false;
        }
        let first = !std::mem::replace(&mut w.asking, true);
        if first {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        match show(ctx, left, w.writes.lost(), first) {
            Some(Choice::Stay) => self.waiting = None,
            Some(Choice::Leave) => {
                self.waiting = None;
                return true;
            }
            None => {}
        }
        false
    }

    /// After the window drew: holds a close asked for while a write of
    /// `writes` is unanswered, and closes when it can.
    pub fn window(&mut self, ctx: &Context, writes: Option<Writes>, now: Instant) {
        self.hold(ctx, writes, now);
        if self.frame(ctx, now) {
            self.close(ctx);
        }
    }

    /// [`Closing::window`]'s first half; whether it held a close back. One
    /// more while it waits changes nothing.
    pub fn hold(&mut self, ctx: &Context, writes: Option<Writes>, now: Instant) -> bool {
        crate::quit::watch(ctx, writes.as_ref());
        if self.sure || !ctx.input(|i| i.viewport().close_requested()) {
            return false;
        }
        let held = !self.ask(writes, now);
        if held {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        held
    }

    /// Closes the window without asking again.
    pub fn close(&mut self, ctx: &Context) {
        self.sure = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
        ctx.request_repaint();
    }
}

enum Choice {
    Stay,
    Leave,
}

fn show(ctx: &Context, left: usize, lost: bool, first: bool) -> Option<Choice> {
    let mut choice = None;
    let (what, them) = match left {
        1 => ("Your last change isn't saved yet.".to_owned(), "it is"),
        n => (
            format!("Your last {n} changes aren't saved yet."),
            "they are",
        ),
    };
    Modal::new(Id::unique("closing")).show(ctx, |ui| {
        ui.heading(TITLE);
        ui.label(what);
        if lost {
            ui.label("The background program that saves has stopped answering.");
        } else {
            ui.label(format!("This closes by itself once {them}."));
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            // Filled as a form's Apply is: the one that loses nothing.
            let stay = egui::Button::new(STAY).fill(ui.visuals().selection.bg_fill);
            let stay = ui.add(stay);
            // Enter pressed without looking loses nothing.
            if first {
                stay.request_focus();
            }
            if stay.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                choice = Some(Choice::Stay);
            }
            if ui.button(leave(left)).clicked() {
                choice = Some(Choice::Leave);
            }
        });
    });
    choice
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Key, Modifiers, RawInput};

    /// A window with nothing but a text field and a button.
    struct Win {
        ctx: Context,
        c: Closing,
        w: Writes,
        t: Instant,
        typed: String,
        pressed: usize,
        went: bool,
    }

    impl Win {
        fn new() -> Win {
            let w = Writes::default();
            w.sent(1);
            Win {
                ctx: Context::default(),
                c: Closing::default(),
                w,
                t: Instant::now(),
                typed: String::new(),
                pressed: 0,
                went: false,
            }
        }

        /// A frame `ms` after the first; the labels drawn.
        fn frame(&mut self, ms: u64, events: Vec<Event>) -> String {
            let now = self.t + Duration::from_millis(ms);
            let input = RawInput {
                events,
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(800.0, 600.0),
                )),
                ..Default::default()
            };
            let ctx = self.ctx.clone();
            let mut out = ctx.run_ui(input, |ui| {
                self.c.shield(ui.ctx());
                let field = ui.add(egui::TextEdit::singleline(&mut self.typed));
                if !self.c.waiting() {
                    field.request_focus();
                }
                self.pressed += usize::from(ui.button("Apply").clicked());
                self.pressed += usize::from(ui.input(|i| i.key_pressed(Key::Delete)));
                self.went |= self.c.frame(ui.ctx(), now);
            });
            out.textures_delta.clear();
            let mut said = String::new();
            for s in &out.shapes {
                if let egui::Shape::Text(t) = &s.shape {
                    said += t.galley.text();
                    said += "\n";
                }
            }
            said
        }

        fn close(&mut self) -> bool {
            self.c.ask(Some(self.w.clone()), self.t)
        }
    }

    fn key(key: Key) -> Vec<Event> {
        [true, false]
            .map(|pressed| Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::NONE,
            })
            .to_vec()
    }

    #[test]
    fn nothing_unanswered_is_left_at_once() {
        let mut c = Closing::default();
        assert!(c.ask(None, Instant::now()));
        assert!(c.ask(Some(Writes::default()), Instant::now()));
    }

    #[test]
    fn a_write_answered_in_time_is_left_without_asking() {
        let mut h = Win::new();
        assert!(!h.close());
        assert!(!h.frame(1999, vec![]).contains(TITLE));
        h.w.answered(1, true);
        h.frame(1999, vec![]);
        assert!(h.went);
        assert!(h.close(), "nothing more is waited for");
    }

    #[test]
    fn while_it_waits_the_window_takes_no_edits() {
        let mut h = Win::new();
        h.frame(0, vec![]);
        h.frame(0, vec![Event::Text("a".into())]);
        assert_eq!(h.typed, "a", "the test's window takes text");
        h.frame(0, key(Key::Delete));
        assert_eq!(h.pressed, 1, "and keys");
        h.close();
        let apply = egui::pos2(20.0, 38.0);
        for ms in [1, 2500] {
            h.frame(ms, vec![Event::Text("b".into())]);
            h.frame(ms, key(Key::Delete));
            h.frame(ms, vec![Event::PointerMoved(apply)]);
            for pressed in [true, false] {
                let button = egui::PointerButton::Primary;
                h.frame(
                    ms,
                    vec![Event::PointerButton {
                        pos: apply,
                        button,
                        pressed,
                        modifiers: Modifiers::NONE,
                    }],
                );
            }
        }
        assert_eq!((h.typed.as_str(), h.pressed), ("a", 1));
        assert!(!h.went && h.c.waiting());
        // Told to stay, it takes them again.
        h.frame(2500, key(Key::Escape));
        assert!(!h.c.waiting());
        h.frame(2500, vec![Event::PointerMoved(apply)]);
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            h.frame(
                2500,
                vec![Event::PointerButton {
                    pos: apply,
                    button,
                    pressed,
                    modifiers: Modifiers::NONE,
                }],
            );
        }
        assert_eq!(h.pressed, 2, "the pointer was over Apply");
    }

    #[test]
    fn an_unanswered_write_is_asked_about_and_still_waited_for() {
        let mut h = Win::new();
        h.w.sent(2);
        h.close();
        h.frame(2000, vec![]);
        let said = h.frame(2000, vec![]);
        assert!(said.contains(TITLE), "{said}");
        assert!(said.contains("these 2 changes may be lost"), "{said}");
        h.w.answered(2, true);
        let said = h.frame(2100, vec![]);
        assert!(said.contains("this change may be lost"), "{said}");
        assert!(!h.went);
        h.w.answered(1, true);
        h.frame(2200, vec![]);
        assert!(h.went);
    }

    /// Whether the daemon has gone or only never answers.
    #[test]
    fn the_choice_comes_whatever_happens_and_the_keyboard_makes_it() {
        for gone in [false, true] {
            let mut h = Win::new();
            if gone {
                h.w.lose();
            }
            h.close();
            assert!(!h.frame(1999, vec![]).contains(TITLE));
            h.frame(2000, vec![]);
            let said = h.frame(2000, vec![]);
            assert_eq!(said.contains("stopped answering"), gone, "{said}");
            // The first button has the keyboard: Enter stays.
            h.frame(2100, key(Key::Enter));
            assert!(!h.went && !h.c.waiting());
            // The next one closes.
            h.close();
            h.frame(2200, vec![]);
            h.frame(2200, vec![]);
            h.frame(2200, key(Key::Tab));
            h.frame(2200, key(Key::Enter));
            assert!(h.went);
        }
    }

    /// eframe runs no `App::ui` for a minimized or covered window.
    #[test]
    fn a_hidden_windows_close_is_held_and_its_message_drawn() {
        let mut h = Win::new();
        let root = egui::ViewportInfo {
            minimized: Some(true),
            events: vec![egui::ViewportEvent::Close],
            ..Default::default()
        };
        let input = RawInput {
            viewports: [(egui::ViewportId::ROOT, root)].into_iter().collect(),
            ..Default::default()
        };
        let logic = |h: &mut Win| {
            let writes = Some(h.w.clone());
            let out = h.ctx.run_logic(&input, |ctx| {
                h.c.logic(ctx, writes, h.t);
            });
            out.viewport_commands
                .get(&egui::ViewportId::ROOT)
                .cloned()
                .unwrap_or_default()
        };
        let said = logic(&mut h);
        assert!(said.contains(&ViewportCommand::CancelClose), "{said:?}");
        assert!(said.contains(&ViewportCommand::RequestPaintWhileHidden));
        h.w.answered(1, true);
        h.frame(100, vec![]);
        assert!(h.went);
        h.c.close(&h.ctx.clone());
        h.w.sent(2);
        let said = logic(&mut h);
        assert!(!said.contains(&ViewportCommand::CancelClose), "{said:?}");
    }

    #[test]
    fn a_refused_write_keeps_the_window_open() {
        let mut h = Win::new();
        h.close();
        h.w.answered(1, false);
        h.frame(100, vec![]);
        assert!(!h.went && !h.c.waiting());
        assert!(h.close(), "nothing left to wait for");
    }

    #[test]
    fn a_second_close_changes_nothing() {
        let mut h = Win::new();
        assert!(!h.close());
        assert!(!h.close());
        assert!(!h.frame(100, vec![]).contains(TITLE));
        h.frame(2000, vec![]);
        assert!(!h.close());
        assert!(h.frame(2000, vec![]).contains(TITLE));
        assert!(!h.went);
    }
}
