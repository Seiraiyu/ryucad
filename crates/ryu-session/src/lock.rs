//! The project's write lock (#2553): one process at a time reads a
//! project's files, changes them and writes them back. A daemon takes it
//! for each request that writes and a CLI working without one for its own;
//! a read never takes it.
//!
//! It is the system's lock on a file in the user's runtime folder, never in
//! the project, so it can't reach Git, and a holder that is killed lets go
//! of it. Two users, two machines sharing a folder and two containers have
//! runtime folders of their own, so it doesn't keep them apart.

use crate::client::{START_WAIT, says_waits};
use crate::endpoint::{runtime_dir, short_hash};
use crate::job::Job;
use crate::{Product, Serve};
use ryu_doc::error::{Code, Error, Result};
use serde_json::{Value, json};
use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a write waits for another process's before it answers `busy`.
const WAIT: Duration = Duration::from_secs(30);

/// Milliseconds in place of [`WAIT`], for tests.
pub const TEST_WAIT_VAR: &str = "RYU_SESSION_TEST_LOCK_WAIT";

fn wait() -> Duration {
    std::env::var(TEST_WAIT_VAR)
        .ok()
        .and_then(|v| v.parse().ok())
        .map_or(WAIT, Duration::from_millis)
}

/// The lock, held until dropped. `None` where there is nowhere to keep one
/// or the system has no file locks: the write goes on as it did before
/// there was a lock, and [`open`] has said so.
#[derive(Debug)]
pub struct Held(Option<File>);

impl Drop for Held {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            // Said rather than left to the close: a child another thread
            // is starting may hold a copy of the file for a moment.
            let _ = f.unlock();
        }
    }
}

/// What every path to the folder at `root` agrees on: its device and inode
/// on Unix (a link, and another case on macOS, are the same folder), and
/// elsewhere the path Windows itself gives it.
fn key(root: &Path) -> String {
    let id = crate::daemon::folder_id(root).unwrap_or_else(|| {
        let p = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        ryu_doc::source::plain(p).to_string_lossy().into_owned()
    });
    short_hash(&id)
}

/// The lock's file, and beside it the one naming its holder: on Windows
/// nobody else can read a locked file.
fn paths<P: Product>(root: &Path) -> Result<(PathBuf, PathBuf)> {
    let (dir, key) = (runtime_dir::<P>()?, key(root));
    Ok((
        dir.join(format!("{key}.write.lock")),
        dir.join(format!("{key}.writer")),
    ))
}

fn open(path: &Path) -> Option<File> {
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path);
    f.map_err(|e| unlocked(&format!("{}: {e}", path.display())))
        .ok()
}

fn unlocked(why: &str) {
    eprintln!("warning: {why}; writing without the project's write lock");
}

/// The lock if no process holds it. `method` is what a process kept waiting
/// is told the holder is doing.
pub fn try_take<P: Product>(root: &Path, method: &str) -> Result<Option<Held>> {
    let (path, writer) = match paths::<P>(root) {
        Ok(p) => p,
        Err(e) => {
            unlocked(&e.message);
            return Ok(Some(Held(None)));
        }
    };
    let Some(file) = open(&path) else {
        return Ok(Some(Held(None)));
    };
    match file.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => return Ok(None),
        Err(TryLockError::Error(e)) => {
            unlocked(&format!("{}: {e}", path.display()));
            return Ok(Some(Held(None)));
        }
    }
    let me = json!({"pid": std::process::id(), "method": method});
    let _ = std::fs::write(&writer, me.to_string());
    Ok(Some(Held(Some(file))))
}

/// The lock, waiting up to 30 s for other processes to let go of it; then
/// `busy`, naming the one that has it, or `cancelled` once `job` is. This
/// process's own writes, a daemon's, don't count: they come to their end
/// as any request ahead of this one does.
pub fn take<P: Product>(root: &Path, method: &str, job: &Job) -> Result<Held> {
    take_while::<P>(root, method, job, &|| false)
}

/// As [`take`], and `cancelled` once `gone` says that nobody waits for the
/// write any more (#2620). A write that has the lock isn't asked again.
pub(crate) fn take_while<P: Product>(
    root: &Path,
    method: &str,
    job: &Job,
    gone: &dyn Fn() -> bool,
) -> Result<Held> {
    waiting::<P>(root, method, job, wait(), gone)
}

/// What a write whose client has gone comes to; nobody reads it.
pub(crate) fn dropped(method: &str) -> Error {
    Error::new(
        Code::Cancelled,
        format!("{method} was cancelled: its client went before it wrote anything"),
    )
}

#[cfg(test)]
fn take_within<P: Product>(root: &Path, method: &str, job: &Job, limit: Duration) -> Result<Held> {
    waiting::<P>(root, method, job, limit, &|| false)
}

fn waiting<P: Product>(
    root: &Path,
    method: &str,
    job: &Job,
    limit: Duration,
    gone: &dyn Fn() -> bool,
) -> Result<Held> {
    let (mut at, mut waited) = (Instant::now(), Duration::ZERO);
    let mut pause = Duration::from_millis(2);
    let mut said = false;
    loop {
        if let Some(held) = try_take::<P>(root, method)? {
            return Ok(held);
        }
        job.check()?;
        let holder = holder::<P>(root);
        let others = holder["pid"] != std::process::id();
        let now = Instant::now();
        if others {
            waited += now - at;
        }
        at = now;
        if others && waited >= limit {
            let mut e = Error::new(
                Code::Busy,
                format!(
                    "{} is writing to the project and hasn't finished after {} s, so nothing \
                     was written; try again",
                    named(&holder),
                    limit.as_secs()
                ),
            );
            for k in ["pid", "method"] {
                if !holder[k].is_null() {
                    e = e.with(k, &holder[k]);
                }
            }
            return Err(e);
        }
        if waited >= START_WAIT && !said {
            said = true;
            says_waits::<P>(&format!(
                "waiting for {} to finish writing to the project",
                named(&holder)
            ));
        }
        std::thread::sleep(pause);
        pause = (pause * 2).min(Duration::from_millis(50));
        // Last before the lock is tried again.
        if gone() {
            return Err(dropped(method));
        }
    }
}

/// Who holds the lock, as it said when it took it; `Null` if unreadable.
fn holder<P: Product>(root: &Path) -> Value {
    paths::<P>(root)
        .ok()
        .and_then(|(_, w)| std::fs::read_to_string(w).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

fn named(holder: &Value) -> String {
    match (holder["pid"].as_u64(), holder["method"].as_str()) {
        (Some(pid), Some(m)) => format!("process {pid} (`{m}`)"),
        _ => "another process".to_owned(),
    }
}

/// `f`, holding the lock if `req` writes: for a process answering a
/// request itself.
pub fn writing<P: Serve, T>(
    root: &Path,
    req: P::Request,
    job: &Job,
    f: impl FnOnce(P::Request) -> Result<T>,
) -> Result<T> {
    let _held = match <P as Serve>::writes(&req) {
        true => Some(take::<P>(root, &crate::client::Call::method(&req), job)?),
        false => None,
    };
    f(req)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Test;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    const CHILD: &str = "RYU_SESSION_TEST_LOCK_CHILD";

    /// Not a test of its own: the process that holds the lock below.
    #[test]
    fn the_holder() {
        let Some(root) = std::env::var_os(CHILD) else {
            return;
        };
        let held = try_take::<Test>(Path::new(&root), "long.write").unwrap();
        assert!(held.is_some());
        println!("\nheld");
        std::thread::sleep(Duration::from_secs(60));
    }

    fn holding(root: &Path) -> std::process::Child {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "lock::tests::the_holder", "--nocapture"])
            .env(CHILD, root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let out = BufReader::new(child.stdout.take().unwrap());
        assert!(out.lines().any(|l| l.unwrap() == "held"));
        child
    }

    #[test]
    fn a_writer_waits_then_is_told_who_is_writing() {
        let dir = tempfile::tempdir().unwrap();
        let mut child = holding(dir.path());
        let short = Duration::from_millis(100);
        let got = take_within::<Test>(dir.path(), "edit", &Job::default(), short);
        let e = got.map(|_| ()).unwrap_err();
        assert_eq!(e.code, Code::Busy);
        assert_eq!(e.details["pid"], child.id());
        assert_eq!(e.details["method"], "long.write");
        assert!(e.message.contains("nothing was written"), "{}", e.message);
        // A project beside it is not kept waiting.
        let other = tempfile::tempdir().unwrap();
        assert!(try_take::<Test>(other.path(), "edit").unwrap().is_some());
        // Killed, it lets go.
        child.kill().unwrap();
        child.wait().unwrap();
        let long = Duration::from_secs(10);
        take_within::<Test>(dir.path(), "edit", &Job::default(), long).unwrap();
    }

    #[test]
    fn a_waiting_write_is_cancelled() {
        let dir = tempfile::tempdir().unwrap();
        let _held = try_take::<Test>(dir.path(), "a").unwrap().unwrap();
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
        let job = Job::new("t", "agent", "b", flag);
        let got = take_within::<Test>(dir.path(), "b", &job, Duration::from_secs(60));
        assert_eq!(got.map(|_| ()).unwrap_err().code, Code::Cancelled);
    }

    /// A daemon's own write, however long, keeps no other of its writes
    /// from its turn.
    #[test]
    fn this_processs_own_write_is_waited_for() {
        let dir = tempfile::tempdir().unwrap();
        let held = try_take::<Test>(dir.path(), "a").unwrap();
        let short = Duration::from_millis(20);
        std::thread::scope(|s| {
            let next = s.spawn(|| take_within::<Test>(dir.path(), "b", &Job::default(), short));
            std::thread::sleep(short * 10);
            assert!(!next.is_finished());
            drop(held);
            next.join().unwrap().unwrap();
        });
    }

    #[test]
    fn it_is_free_once_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let held = try_take::<Test>(dir.path(), "a").unwrap();
        assert!(try_take::<Test>(dir.path(), "b").unwrap().is_none());
        drop(held);
        assert!(try_take::<Test>(dir.path(), "b").unwrap().is_some());
    }

    /// Every spelling of the folder's path is the same project.
    #[test]
    fn every_path_to_a_folder_is_one_lock() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Project");
        std::fs::create_dir(&root).unwrap();
        let mut same = vec![dir.path().join("Project/../Project"), root.join(".")];
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&root, &link).unwrap();
            same.push(link);
        }
        // Where names' case doesn't matter (macOS, Windows).
        let lower = dir.path().join("project");
        if lower.is_dir() {
            same.push(lower);
        }
        #[cfg(any(windows, target_os = "macos"))]
        assert!(same.len() > 2, "no other case of the name was tried");
        for p in same {
            assert_eq!(key(&p), key(&root), "{}", p.display());
        }
    }
}
