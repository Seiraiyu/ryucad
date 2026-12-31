//! Quit on a Mac (#2628): Cmd+Q, the app menu's Quit, the Dock's and a log
//! out send `terminate:`, which ends the process without asking any window
//! to close. AppKit asks the application's delegate first, but winit's
//! delegate has no answer to give (winit 0.30), so [`watch`] adds one to
//! it: while a write is unanswered the quit becomes a close of the window,
//! which [`crate::closing::Closing`] holds. Otherwise it quits as before.

use crate::link::Writes;
use egui::Context;
#[cfg(any(target_os = "macos", test))]
use egui::{ViewportCommand, ViewportId};
use std::sync::{Mutex, MutexGuard};

/// The process's one window, and what it has sent.
static WINDOW: Mutex<Option<(Context, Writes)>> = Mutex::new(None);

fn window() -> MutexGuard<'static, Option<(Context, Writes)>> {
    WINDOW.lock().unwrap_or_else(|p| p.into_inner())
}

/// The window's writes, each frame: what a quit waits for from now on.
pub(crate) fn watch(ctx: &Context, writes: Option<&Writes>) {
    *window() = writes.map(|w| (ctx.clone(), w.clone()));
    #[cfg(target_os = "macos")]
    mac::answer();
}

/// Whether the app can quit now. If not, its window is asked to close.
#[cfg(any(target_os = "macos", test))]
fn may_quit() -> bool {
    let open = window().clone();
    let Some((ctx, _)) = open.filter(|(_, w)| w.waiting() > 0) else {
        return true;
    };
    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
    ctx.request_repaint();
    false
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::ffi::class_addMethod;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::sel;
    use std::sync::OnceLock;

    /// `NSTerminateCancel` and `NSTerminateNow`.
    const CANCEL: usize = 0;
    const NOW: usize = 1;

    type ShouldTerminate = extern "C-unwind" fn(&AnyObject, Sel, &AnyObject) -> usize;

    extern "C-unwind" fn should_terminate(_: &AnyObject, _: Sel, _: &AnyObject) -> usize {
        if super::may_quit() { NOW } else { CANCEL }
    }

    /// Gives winit's delegate its `applicationShouldTerminate:`, once. A
    /// test's window has no winit, and so no delegate.
    pub(super) fn answer() {
        static ANSWERS: OnceLock<bool> = OnceLock::new();
        ANSWERS.get_or_init(|| {
            let Some(class) = AnyClass::get(c"WinitApplicationDelegate") else {
                return false;
            };
            // SAFETY: the function has the signature the type encoding
            // says (NSUInteger; self, the selector, the application), as
            // AppKit documents. A class that already has the method keeps
            // its own.
            unsafe {
                class_addMethod(
                    std::ptr::from_ref(class).cast_mut(),
                    sel!(applicationShouldTerminate:),
                    std::mem::transmute::<ShouldTerminate, Imp>(should_terminate),
                    c"Q@:@".as_ptr(),
                )
                .as_bool()
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quit_waits_for_a_write_as_a_close_does() {
        let ctx = Context::default();
        let w = Writes::default();
        watch(&ctx, Some(&w));
        assert!(may_quit(), "nothing is unanswered");
        w.sent(1);
        assert!(!may_quit());
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        let root = &out.viewport_output[&ViewportId::ROOT];
        assert!(root.commands.contains(&ViewportCommand::Close));
        w.answered(1, true);
        assert!(may_quit());
        watch(&ctx, None);
        assert!(may_quit(), "no project is open");
    }
}
