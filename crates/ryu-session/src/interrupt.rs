//! A CLI's Ctrl+C for long requests (lifted from ryucad's `cancel`,
//! ryueda 15.B): the first Ctrl+C cancels the request (a `request.cancel`
//! on a connection of its own, or the job's flag in process) and waits up
//! to [`CANCEL_WAIT`] for its answer, or, once the request is writing, for
//! as long as it takes (#268, #2587); the second exits at once.

use crate::job::Job;
use crate::{Product, Serve};
use ryu_doc::error::{Code, Error};
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long the CLI waits for a cancelled request's own answer.
pub const CANCEL_WAIT: Duration = Duration::from_secs(5);
/// Milliseconds in place of [`CANCEL_WAIT`], for tests.
pub const TEST_CANCEL_WAIT_VAR: &str = "RYU_SESSION_TEST_CANCEL_WAIT";
/// The exit code of a second Ctrl+C: a shell's for SIGINT.
pub const INTERRUPTED: i32 = 130;

/// What stderr says when the first Ctrl+C finds the request writing, and
/// waits for it: the daemon finishes what it began whatever this process
/// does.
const DAEMON_WRITES: &str = "the daemon is writing the request's files; waiting for it to finish, or to stop if a file saved meanwhile makes it start again (Ctrl+C again stops only the waiting)";
/// The same for a request run in this process, which ends with it.
const WRITES_HERE: &str = "the request is writing its files; waiting for it to finish, or to stop if a file saved meanwhile makes it start again (Ctrl+C again stops it now, and may leave only some of them changed)";

/// How long a Ctrl+C waits before it asks the daemon again to cancel a
/// request that hadn't reached it.
const ASK_AGAIN: Duration = Duration::from_millis(50);

/// What a cancel found of its request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Nothing: it is still on its way to the daemon, or has its answer.
    Nothing,
    /// It runs, and is cancelled.
    Running,
    /// It had begun writing, so a cancel no longer stops it.
    Writing,
}

/// The cancel the first Ctrl+C sends, again while it finds [`Found::Nothing`].
pub type Cancel = Box<dyn FnMut() -> Found + Send>;

/// The cancel of the agent `name`'s request `token` in the daemon of the
/// project at `root`, on a connection of its own.
pub fn in_daemon<P: Serve>(root: PathBuf, name: Option<String>, token: String) -> Cancel {
    Box::new(
        move || match crate::client::cancel::<P>(&root, name.as_deref(), &token) {
            Ok(v) if v["writing"] == true => Found::Writing,
            Ok(v) if v["cancelled"] == true => Found::Running,
            _ => Found::Nothing,
        },
    )
}

/// Has `cancel` ask until it finds its request or the asking is `over`, and
/// says what it found: one that came before the daemon had the request
/// isn't lost (#2591, #2768).
pub(crate) fn ask_until(cancel: &mut Cancel, over: impl Fn() -> bool) -> Found {
    loop {
        let found = cancel();
        if found != Found::Nothing || over() {
            return found;
        }
        std::thread::sleep(ASK_AGAIN);
    }
}

/// What Ctrl+C does in this process now. One for the whole process, as its
/// handler is: a request that reached no daemon runs here, and Ctrl+C is
/// then for that one (#2587).
struct State {
    /// How many times it has come.
    count: u8,
    /// How many requests it has been for: a wait for an earlier one's
    /// answer ends nothing once another took its place.
    installed: u64,
    /// How many of a daemon's answers have come.
    answered: u64,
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
    answered: 0,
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
        match writing.load(Ordering::SeqCst) {
            true => Found::Writing,
            false => Found::Running,
        }
    };
    set(Box::new(cancel), Some(here), pretty);
    job
}

/// The request is answered, and this process writes the files asked for:
/// Ctrl+C waits for them.
pub fn writing<P: Product>() {
    let mut s = state();
    s.installed += 1;
    s.cancel = Some(Box::new(|| Found::Writing));
    s.here = Some(Here {
        product: P::NAME,
        writing: Arc::new(AtomicBool::new(true)),
    });
}

/// A daemon has answered the request: it is cancelled no more.
pub(crate) fn answered() {
    state().answered += 1;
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
    let (cancel, mine, answered, here) = {
        let mut s = state();
        (s.cancel.take(), s.installed, s.answered, s.here.clone())
    };
    let writes = match here {
        Some(_) => WRITES_HERE,
        None => DAEMON_WRITES,
    };
    // One in this process is found at once: it hasn't begun, and must not.
    let (mut cancel, found) = match cancel {
        Some(mut c) => {
            let found = c();
            (Some(c), found)
        }
        None => (None, Found::Running),
    };
    if found == Found::Writing {
        eprintln!("{writes}");
        return;
    }
    let (since, wait) = (Instant::now(), cancel_wait());
    // On a thread of its own, so that a second Ctrl+C is heard meanwhile.
    std::thread::spawn(move || {
        if found == Found::Nothing
            && let Some(cancel) = &mut cancel
        {
            let over = || {
                let s = state();
                since.elapsed() >= wait || (s.installed, s.answered) != (mine, answered)
            };
            if ask_until(cancel, over) == Found::Writing {
                eprintln!("{writes}");
                return;
            }
        }
        drop(cancel);
        std::thread::sleep(wait.saturating_sub(since.elapsed()));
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
    use std::sync::mpsc;

    const CHILD: &str = "RYU_SESSION_TEST_INTERRUPT_CHILD";

    /// Not a test of its own: the process the tests below interrupt. Its
    /// first cancel is a request's that reached no daemon.
    #[test]
    fn the_interrupted() {
        let Ok(what) = std::env::var(CHILD) else {
            return;
        };
        let daemon_writes = what == "daemon";
        let found = match daemon_writes {
            true => Found::Writing,
            false => Found::Running,
        };
        install(Box::new(move || found), false);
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

    /// Not a test of its own either: it interrupts itself, its request
    /// still on its way to the daemon.
    #[test]
    fn the_early_interrupted() {
        let Ok(what) = std::env::var(CHILD) else {
            return;
        };
        let (asks, asked) = mpsc::channel();
        let (late, mut n) = (what == "late", 0);
        let cancel = move || {
            n += 1;
            asks.send(n).unwrap();
            match late && n == 4 {
                true => Found::Running,
                false => Found::Nothing,
            }
        };
        install(Box::new(cancel), false);
        // SAFETY: a signal to this process.
        assert_eq!(unsafe { libc::raise(libc::SIGINT) }, 0);
        if !late {
            // Its answer comes as the cancel does.
            asked.recv().unwrap();
            answered();
        }
        // The channel closes as the asking ends.
        let asks = asked.iter().last();
        println!("\nasked {asks:?}");
    }

    /// #2768: a cancel that comes before the daemon has the request is
    /// asked again until it has it, or the request has its answer.
    #[test]
    fn a_cancel_before_the_daemon_has_the_request_is_asked_again() {
        for what in ["late", "ends"] {
            let out = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "interrupt::tests::the_early_interrupted",
                    "--nocapture",
                ])
                .env(CHILD, what)
                .env(TEST_CANCEL_WAIT_VAR, "60000")
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success(), "{what}: {out:?}");
            assert!(said.contains("\nasked "), "{said}");
            assert!(what != "late" || said.contains("asked Some(4)"), "{said}");
            assert!(!said.contains("cancelled"), "{said}");
        }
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
