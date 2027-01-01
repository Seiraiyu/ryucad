//! A write that meets a file somebody saved since it was read (#2747):
//! the person's file is kept, what the try wrote is taken back, and the
//! request runs again on top ([`ryu_session::rerun`]).

use crate::error::Result;
use crate::proto::Answer;
use crate::session::{Session, tracks};
use ryu_doc::source;
use ryu_session::activity::{self, Files};
use ryu_session::rerun::{self, Did, Twice};
pub(crate) use ryu_session::rerun::{TRIES, conflict};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Runs every write twice, the first time taken back, and panics unless
/// both do the same: what makes running one again safe (#2747).
const CHECK_TWICE: &str = "RYUPLM_CHECK_TWICE";

thread_local! {
    /// The random IDs the try made, in order, while a write is run twice.
    static MADE: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
}

/// Notes a random `id` for two tries to be compared.
pub(crate) fn made(id: &str) {
    MADE.with_borrow_mut(|m| {
        if let Some(m) = m {
            m.push(id.to_owned());
        }
    });
}

/// One request's writes, run twice where that is asked for.
pub(crate) struct Check {
    twice: Twice,
    /// What the files held before the try, while it is run twice.
    before: Option<Arc<Files>>,
}

impl Drop for Check {
    fn drop(&mut self) {
        MADE.set(None);
    }
}

pub(crate) fn check(method: &str, writes: bool) -> Check {
    Check {
        twice: Twice::new(method, writes && twice()),
        before: None,
    }
}

fn twice() -> bool {
    #[cfg(test)]
    if tests::TWICE.get() {
        return true;
    }
    rerun::asked(CHECK_TWICE)
}

/// Judges each file a commit is about to write, `paths`, by what the
/// session read. Said here and not when the request begins: a map of every
/// file held across it would be copied by each write taken in (#1310).
pub(crate) fn about_to_write<'a>(session: &Session, paths: impl Iterator<Item = &'a String>) {
    let files = session.files();
    source::expect_also(
        session.root(),
        paths.filter_map(|p| Some((p.clone(), files.get(p)?.clone()))),
    );
}

/// `text` with the random IDs `made` by their order in it.
fn plain(text: &str, made: &HashMap<&str, usize>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while !rest.is_empty() {
        let word = rest
            .find(|c: char| !c.is_ascii_alphanumeric())
            .unwrap_or(rest.len());
        let (w, r) = rest.split_at(word);
        match made.get(w) {
            Some(k) => out.push_str(&format!("#{k}")),
            None => out.push_str(w),
        }
        let gap = r
            .find(|c: char| c.is_ascii_alphanumeric())
            .unwrap_or(r.len());
        out.push_str(&r[..gap]);
        rest = &r[gap..];
    }
    out
}

/// A file as two tries must agree on it: its path and its bytes, or that
/// it is deleted, with the random IDs of the try by their order (and the
/// folder an ID files its item under left out) and its lines sorted, as
/// they may lie in those IDs' order.
fn shown(path: &str, after: Option<&[u8]>, made: &HashMap<&str, usize>) -> (String, String) {
    let folder = made
        .keys()
        .find(|id| path.contains(*id))
        .map(|id| format!("/{}/", &id[..2]));
    let path = match folder {
        Some(f) => path.replacen(&f, "/", 1),
        None => path.to_owned(),
    };
    let path = plain(&path, made);
    let Some(after) = after else {
        return (path, "deleted".to_owned());
    };
    let text = plain(&String::from_utf8_lossy(after), made);
    let mut lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches(',')).collect();
    lines.sort_unstable();
    (path, lines.join("\n"))
}

impl Check {
    /// Judges the request's writes from here on. An undo or a redo writes
    /// by itself, so it takes every file (`whole`).
    pub(crate) fn begin(&mut self, session: &Session, whole: bool) {
        let files = if whole {
            session.files()
        } else {
            Default::default()
        };
        source::expect_under(session.root(), files, tracks);
        if self.twice.on() {
            MADE.set(Some(Vec::new()));
            self.before = Some(session.files());
        }
    }

    /// Whether the try is to be taken back: `Some` with the file it met
    /// changed, or with none for the first of two.
    pub(crate) fn met(
        &mut self,
        session: &Session,
        result: &Result<Answer>,
    ) -> Option<Option<PathBuf>> {
        let before = self.before.take();
        let changed = || {
            let before = before.as_ref().expect("held while run twice");
            activity::diff(before, &session.files())
        };
        let met = self.twice.met(session.root(), || {
            let made = MADE.replace(None).unwrap_or_default();
            let made: HashMap<&str, usize> = made
                .iter()
                .enumerate()
                .map(|(k, id)| (id.as_str(), k))
                .collect();
            let mut files: Vec<(String, String)> = changed()
                .iter()
                .map(|f| shown(&f.path, f.after.as_deref(), &made))
                .collect();
            files.sort();
            Did {
                code: result.as_ref().err().map(|e| e.code),
                files,
            }
        });
        #[cfg(test)]
        if met == Some(None) {
            tests::ABANDONED.with_borrow_mut(|a| a.extend(changed()));
        }
        met
    }
}

/// Takes back what the try wrote, reads the files again, and gives what
/// others changed since the request first read them.
pub(crate) fn take_back(session: &mut Session, met: bool) -> Result<Vec<(String, &'static str)>> {
    let back = source::put_back(session.root());
    // A write of many files left its syncs to a thread: done by now.
    source::flush_syncs();
    let mut theirs = ryu_session::rerun::read_again(met, || session.reread())?;
    let root = session.root();
    let ours: std::collections::HashSet<String> = back?
        .iter()
        .map(|path| source::relative(root, path))
        .collect();
    theirs.retain(|(path, _)| !ours.contains(path));
    Ok(theirs)
}

#[cfg(test)]
pub(crate) mod tests;
