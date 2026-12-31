//! A request that panics, as every product answers one: the `internal`
//! error, and, when it had begun to write, which files are written and
//! which aren't, and how to take them back (#2662). Each file is written
//! whole, one after another, so a panic between two leaves the project
//! half changed.

use crate::Product;
use crate::activity::{EntryKind, FileChange, record};
use crate::fresh::Tracked;
use crate::live::Live;
use ryu_doc::error::{Code, Error};
use ryu_doc::source::{Made, Print, Tracking, relative, take_found};
use serde_json::Value;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

/// An entry's bytes for a file somebody saved, or removed, after the
/// request wrote it: what it wrote is gone, and as no file holds these,
/// `undo` answers `undo_conflict` and leaves the file.
const SAVED_OVER: &[u8] =
    b"what a stopped request wrote here was saved over before it was logged\n";

/// A request that panicked: its error, and what it had written.
pub struct Stopped {
    error: Error,
    root: PathBuf,
    written: Made,
    unwritten: BTreeSet<PathBuf>,
}

/// The `internal` error of a panic.
pub(crate) fn internal(panic: &(dyn std::any::Any + Send)) -> Error {
    let msg = panic
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".to_owned());
    Error::new(Code::Internal, format!("internal error: {msg}")).with("panic", msg)
}

/// What `f`, a request on the project at `root`, gives, or how it stopped.
pub fn caught<T>(root: &Path, f: impl FnOnce() -> T) -> std::result::Result<T, Box<Stopped>> {
    let tracking = Tracking::begin(root);
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|panic| {
        let (written, unwritten) = tracking.end();
        Box::new(Stopped {
            error: internal(&*panic),
            root: root.to_path_buf(),
            written,
            unwritten,
        })
    })
}

/// A request as [`Stopped::answer`] logs it, kept before it runs: its
/// method and params. `None` for one that writes nothing.
pub type Asked = Option<(String, Value)>;

impl Stopped {
    /// The error to answer. A daemon's (`live`) logs the files written as
    /// a change of `me`'s, so `undo` takes them back.
    pub fn answer<P: Product + Tracked>(
        self,
        live: Option<&mut Live<P>>,
        me: Option<&str>,
        asked: Asked,
    ) -> Error {
        let found = take_found(&self.root);
        let own = |paths: &mut dyn Iterator<Item = &PathBuf>| -> Vec<String> {
            let rel = paths.map(|p| relative(&self.root, p));
            rel.filter(|r| P::tracks(r)).collect()
        };
        let written = own(&mut self.written.keys());
        let unwritten = own(&mut self.unwritten.iter());
        if written.is_empty() {
            return self.error;
        }
        let mut files: Vec<FileChange> = found
            .into_iter()
            .filter_map(|(p, before)| {
                let path = relative(&self.root, &p);
                let made = self.written.get(&p)?;
                if !P::tracks(&path) {
                    return None;
                }
                // What the request wrote, not what the disk holds: somebody
                // may have saved the file since, and undo must see that.
                let after = made.as_ref().map(|made| {
                    let now = std::fs::read(&p).ok();
                    let ours = now.filter(|b| Print::of(b) == *made);
                    ours.map_or_else(|| SAVED_OVER.into(), Into::into)
                });
                (before != after).then_some(FileChange {
                    path,
                    before,
                    after,
                })
            })
            .collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let logged = match (live, asked) {
            (Some(live), Some((method, params))) if !files.is_empty() => {
                let who = live.caller(me);
                record(live, EntryKind::Change, &who, &method, params, None, files);
                true
            }
            _ => false,
        };
        let back = match logged {
            true => format!("`{} undo` takes back what was written", <P as Product>::NAME),
            false => "`git diff` shows what was written, and `git restore <file>` puts a file back as committed, dropping any other uncommitted change in it (a new file is deleted by hand)".to_owned(),
        };
        let left = match unwritten.is_empty() {
            true => String::new(),
            false => format!(", but not {}", listed(&unwritten)),
        };
        let e = self.error;
        Error {
            message: format!(
                "{}. It had already written {}{left}, so the project may be half changed. Before you ask again, put that right: {back}",
                e.message,
                listed(&written)
            ),
            ..e
        }
        .with("written", written)
        .with("unwritten", unwritten)
    }
}

/// The first few of `paths`; the details hold them all.
fn listed(paths: &[String]) -> String {
    const SHOWN: usize = 5;
    let first = paths[..paths.len().min(SHOWN)].join(", ");
    match paths.len().checked_sub(SHOWN) {
        Some(more) if more > 0 => format!("{first} and {more} more"),
        _ => first,
    }
}
