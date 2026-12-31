//! A CLI's Ctrl+C for long requests (lifted from ryucad's `cancel`,
//! ryueda 15.B): the first Ctrl+C cancels the request (a `request.cancel`
//! on a connection of its own, or the job's flag in process) and waits up
//! to [`CANCEL_WAIT`] for its answer, or, once the request is writing, for
//! as long as it takes (#268, #2587); the second exits at once.

use crate::Product;
use crate::job::Job;
use ryu_doc::error::{Code, Error};
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// How long the CLI waits for a cancelled request's own answer.
pub const CANCEL_WAIT: Duration = Duration::from_secs(5);
/// Milliseconds in place of [`CANCEL_WAIT`], for tests.
pub const TEST_CANCEL_WAIT_VAR: &str = "RYU_SESSION_TEST_CANCEL_WAIT";
/// The exit code of a second Ctrl+C: a shell's for SIGINT.
pub const INTERRUPTED: i32 = 130;

/// What stderr says when the first Ctrl+C finds the request writing, and
/// waits for it: the daemon finishes what it began whatever this process
/// does.
const DAEMON_WRITES: &str = "the daemon is writing the request's files and will finish; waiting for its answer (Ctrl+C again stops only the waiting)";
/// The same for a request run in this process, which ends with it.
const WRITES_HERE: &str = "the request is writing its files; waiting for it to finish (Ctrl+C again stops it now, and may leave only some of them changed)";

/// The cancel the first Ctrl+C sends: it answers whether the request had
/// begun writing, so a cancel no longer stops it.
pub type Cancel = Box<dyn FnOnce() -> bool + Send>;

/// What Ctrl+C does in this process now. One for the whole process, as its
/// handler is: a request that reached no daemon runs here, and Ctrl+C is
/// then for that one (#2587).
struct State {
    /// How many times it has come.
    count: u8,
    /// How many requests it has been for: a wait for an earlier one's
    /// answer ends nothing once another took its place.
    installed: u64,
    cancel: Option<Cancel>,
    here: Option<Here>,
}

/// A request run in this process.
#[derive(Clone)]
struct Here {
    product: &'static str,
    /// Set once it writes.
    writing: Arc<AtomicBool>,
}

static STATE: Mutex<State> = Mutex::new(State {
    count: 0,
    installed: 0,
    cancel: None,
    here: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Has Ctrl+C run `cancel`, a daemon's request's, in place of whatever it
/// did before. If the process is still running [`CANCEL_WAIT`] later, it
/// prints `cancelled` itself and exits 4. The second Ctrl+C exits at once.
pub fn install(cancel: Cancel, pretty: bool) {
    set(cancel, None, pretty);
}

/// The job of a long request answered in this process, which Ctrl+C
/// cancels until it writes. One that came before this cancels it at once.
pub fn in_process<P: Product>(token: &str, participant: &str, method: &str, pretty: bool) -> Job {
    let (flag, writing) = (local_flag(), local_flag());
    let job =
        Job::new(token, participant, method, Arc::clone(&flag)).with_writing(Arc::clone(&writing));
    let here = Here {
        product: P::NAME,
        writing: Arc::clone(&writing),
    };
    let cancel = move || {
        flag.store(true, Ordering::SeqCst);
        writing.load(Ordering::SeqCst)
    };
    set(Box::new(cancel), Some(here), pretty);
    job
}

/// The request is answered, and this process writes the files asked for:
/// Ctrl+C waits for them.
pub fn writing<P: Product>() {
    let mut s = state();
    s.installed += 1;
    s.cancel = Some(Box::new(|| true));
    s.here = Some(Here {
        product: P::NAME,
        writing: Arc::new(AtomicBool::new(true)),
    });
}

fn set(cancel: Cancel, here: Option<Here>, pretty: bool) {
    let came = {
        let mut s = state();
        s.installed += 1;
        s.cancel = Some(cancel);
        s.here = here;
        s.count > 0
    };
    if came {
        send(pretty);
    } else {
        // Set once per process; a later call keeps the first, which does
        // what was installed last.
        let _ = ctrlc::set_handler(move || fire(pretty));
    }
}

fn fire(pretty: bool) {
    let (again, here) = {
        let mut s = state();
        s.count = s.count.saturating_add(1);
        (s.count > 1, s.here.clone())
    };
    if again {
        if let Some(h) = here
            && h.writing.load(Ordering::SeqCst)
        {
            eprintln!("{}", stopped(h.product));
        }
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
    send(pretty);
}

/// What stderr says when a second Ctrl+C stops a write in this process.
fn stopped(product: &str) -> String {
    format!(
        "stopped while writing: some files may have been changed; `{product} doctor` checks the project"
    )
}

/// Sends the cancel installed last, and waits for its answer no longer
/// than [`CANCEL_WAIT`] unless the request is writing.
fn send(pretty: bool) {
    let (cancel, mine, here) = {
        let mut s = state();
        (s.cancel.take(), s.installed, s.here.clone())
    };
    if cancel.is_some_and(|c| c()) {
        eprintln!(
            "{}",
            if here.is_some() {
                WRITES_HERE
            } else {
                DAEMON_WRITES
            }
        );
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(cancel_wait());
        // Held, so no other request takes this one's place meanwhile.
        let s = state();
        if s.installed != mine {
            return;
        }
        // It began just as the cancel came.
        if here.is_some_and(|h| h.writing.load(Ordering::SeqCst)) {
            eprintln!("{WRITES_HERE}");
            return;
        }
        exit_cancelled(
            "cancel sent; the request is still finishing a kernel call",
            Some(false),
            pretty,
        );
    });
}

fn cancel_wait() -> Duration {
    std::env::var(TEST_CANCEL_WAIT_VAR)
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(CANCEL_WAIT, Duration::from_millis)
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::job::TEST_PAUSE_VAR;
    use crate::testing::Test;
    use std::io::{BufRead, BufReader, Read};
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    const CHILD: &str = "RYU_SESSION_TEST_INTERRUPT_CHILD";

    /// Not a test of its own: the process the tests below interrupt. Its
    /// first cancel is a request's that reached no daemon.
    #[test]
    fn the_interrupted() {
        let Ok(what) = std::env::var(CHILD) else {
            return;
        };
        let daemon_writes = what == "daemon";
        install(Box::new(move || daemon_writes), false);
        let job = match daemon_writes {
            true => Job::new("t", "agent", "edit", local_flag()),
            false => in_process::<Test>("t", "agent", "edit", false),
        };
        if what == "stuck" {
            // It pauses as a request that is stuck does: heeding nothing.
            let elsewhere = Job::new("t", "agent", "edit", local_flag());
            elsewhere.writing();
        }
        job.writing();
        println!("\nwritten");
    }

    /// The child, once it pauses.
    fn paused(what: &str, hold: &Path) -> Child {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "interrupt::tests::the_interrupted",
                "--nocapture",
            ])
            .env(CHILD, what)
            .env(TEST_PAUSE_VAR, format!("write:{}", hold.display()))
            .env(TEST_CANCEL_WAIT_VAR, "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        while !hold.exists() {
            assert!(child.try_wait().unwrap().is_none(), "it never paused");
            std::thread::sleep(Duration::from_millis(1));
        }
        child
    }

    fn interrupt(child: &Child) {
        // SAFETY: a signal to a child this test spawned.
        let sent = unsafe { libc::kill(i32::try_from(child.id()).unwrap(), libc::SIGINT) };
        assert_eq!(sent, 0);
    }

    /// The next line on the child's stderr.
    fn said(err: &mut impl BufRead) -> String {
        let mut line = String::new();
        err.read_line(&mut line).unwrap();
        line.trim_end().to_owned()
    }

    /// #2587: Ctrl+C is for the request running here, not for the daemon
    /// that wasn't reached, so its write is waited for.
    #[test]
    fn a_write_is_waited_for() {
        for (what, says) in [("here", WRITES_HERE), ("daemon", DAEMON_WRITES)] {
            let dir = tempfile::tempdir().unwrap();
            let hold = dir.path().join("hold");
            let mut child = paused(what, &hold);
            let mut err = BufReader::new(child.stderr.take().unwrap());
            interrupt(&child);
            assert_eq!(said(&mut err), says);
            std::fs::remove_file(&hold).unwrap();
            let out = child.wait_with_output().unwrap();
            assert!(out.status.success(), "{what}: {out:?}");
            assert!(String::from_utf8_lossy(&out.stdout).contains("\nwritten\n"));
        }
    }

    #[test]
    fn a_second_stops_a_write_and_says_what_it_may_leave() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = paused("here", &dir.path().join("hold"));
        let mut err = BufReader::new(child.stderr.take().unwrap());
        interrupt(&child);
        assert_eq!(said(&mut err), WRITES_HERE);
        interrupt(&child);
        assert_eq!(said(&mut err), stopped(Test::NAME));
        assert_eq!(child.wait().unwrap().code(), Some(INTERRUPTED));
    }

    /// One that isn't writing and doesn't stop is given up on.
    #[test]
    fn a_stuck_request_is_given_up_on() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = paused("stuck", &dir.path().join("hold"));
        interrupt(&child);
        let mut out = String::new();
        let mut from = child.stdout.take().unwrap();
        from.read_to_string(&mut out).unwrap();
        assert!(out.contains(r#""answered":false"#), "{out}");
        assert_eq!(child.wait().unwrap().code(), Some(4));
    }
}
