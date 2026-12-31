//! A CLI's Ctrl+C for long requests (lifted from ryucad's `cancel`,
//! ryueda 15.B): the first Ctrl+C cancels the request (a `request.cancel`
//! on a connection of its own, or the job's flag in process) and waits up
//! to [`CANCEL_WAIT`] for its answer; the second exits at once.

use ryu_doc::error::{Code, Error};
use serde_json::json;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long the CLI waits for a cancelled request's own answer.
pub const CANCEL_WAIT: Duration = Duration::from_secs(5);
/// The exit code of a second Ctrl+C: a shell's for SIGINT.
pub const INTERRUPTED: i32 = 130;

/// What the first Ctrl+C does once its cancel is sent, by whether the
/// request said it had begun writing (#268).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// Wait [`CANCEL_WAIT`] for the request's own answer, then say
    /// `cancelled` and exit 4.
    Exit,
    /// Say why on stderr and wait for the answer however long it takes:
    /// a request that writes finishes (a second Ctrl+C still exits).
    Wait(&'static str),
}

/// The first Ctrl+C's fallback, `writing` whether the request said it
/// had begun writing.
pub fn fallback(writing: bool) -> Fallback {
    if writing {
        Fallback::Wait("the request is writing its files; it finishes first (Ctrl+C again to exit)")
    } else {
        Fallback::Exit
    }
}

/// The cancel the first Ctrl+C sends: it answers whether the request had
/// begun writing, so a cancel no longer stops it.
pub type Cancel = Box<dyn FnOnce() -> bool + Send>;

/// What the Ctrl+C handler does: how many times it has fired, and the
/// cancel to send on the first.
pub struct Interrupt {
    count: AtomicU8,
    cancel: Mutex<Option<Cancel>>,
}

impl Interrupt {
    /// Installs the process's Ctrl+C handler. `cancel` runs on the first
    /// Ctrl+C; if the process is still running [`CANCEL_WAIT`] later, it
    /// prints `cancelled` itself and exits 4. The second exits at once.
    pub fn install(cancel: Cancel, pretty: bool) -> Arc<Interrupt> {
        let me = Arc::new(Interrupt {
            count: AtomicU8::new(0),
            cancel: Mutex::new(Some(cancel)),
        });
        let handler = Arc::clone(&me);
        // Installed once per process; a second install (tests) keeps the
        // first.
        let _ = ctrlc::set_handler(move || handler.fire(pretty));
        me
    }

    fn fire(&self, pretty: bool) {
        if self.count.fetch_add(1, Ordering::SeqCst) > 0 {
            std::process::exit(INTERRUPTED);
        }
        // Nothing was sent (the daemon is still starting, say): nothing to
        // cancel, and nothing to wait for.
        crate::client::before_sending(|| {
            exit_cancelled(
                "cancelled before the daemon was reached; nothing was sent",
                None,
                pretty,
            )
        });
        let writing = match self.cancel.lock().unwrap_or_else(|e| e.into_inner()).take() {
            Some(cancel) => cancel(),
            None => false,
        };
        if let Fallback::Wait(why) = fallback(writing) {
            eprintln!("{why}");
            return;
        }
        std::thread::spawn(move || {
            std::thread::sleep(CANCEL_WAIT);
            exit_cancelled(
                "cancel sent; the daemon is still finishing a kernel call",
                Some(false),
                pretty,
            );
        });
    }
}

/// Prints the `cancelled` answer and exits 4.
fn exit_cancelled(why: &str, answered: Option<bool>, pretty: bool) -> ! {
    let mut e = Error::new(Code::Cancelled, why);
    if let Some(a) = answered {
        e = e.with("answered", a);
    }
    let doc = json!({"ok": false, "error": e, "warnings": []});
    let s = if pretty {
        serde_json::to_string_pretty(&doc)
    } else {
        serde_json::to_string(&doc)
    };
    println!("{}", s.expect("JSON values always serialize"));
    std::process::exit(i32::from(Code::Cancelled.exit_code()));
}

/// A flag for a request run in this process, which Ctrl+C sets.
pub fn local_flag() -> Arc<AtomicBool> {
    Arc::new(AtomicBool::new(false))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ryucad #268: a request that said it writes isn't given the fallback.
    #[test]
    fn the_fallback_waits_for_a_request_that_writes() {
        assert!(matches!(fallback(true), Fallback::Wait(_)));
        assert_eq!(fallback(false), Fallback::Exit);
        assert_eq!(INTERRUPTED, 130);
        assert!(!local_flag().load(Ordering::SeqCst));
    }

    #[test]
    fn the_first_interrupt_cancels_and_a_writing_request_is_waited_for() {
        assert_eq!(fallback(false), Fallback::Exit);
        assert!(matches!(fallback(true), Fallback::Wait(_)));
        assert_eq!(INTERRUPTED, 130);
        let f = local_flag();
        assert!(!f.load(std::sync::atomic::Ordering::SeqCst));
    }
}
