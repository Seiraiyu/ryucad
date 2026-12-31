//! The activity log: every change to the project the daemon made or saw,
//! newest last, with who made it: `ryu-session`'s, over ryucad's project
//! files. For its own changes it keeps each touched file's content before
//! and after, which is what undo restores. It lives in the daemon's memory
//! only; Git is the durable history.

use crate::error::{Code, Error, Result};
use crate::live::Live;
use crate::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub use ryu_session::activity::{
    Bytes, Entry, EntryKind, FileChange, Files, Log, MAX_BULKY_BYTES, MAX_BYTES, MAX_ENTRIES,
    ReadsOnly, as_found, diff, keep_found_under, record, record_external, record_switch,
    take_found,
};

/// Reads every file the project's state depends on.
pub fn snapshot(root: &Path) -> Result<Files> {
    crate::session::files(root)?
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).map_err(|e| crate::error::Error::io(&path, &e))?;
            Ok((crate::doc::project::relative(root, &path), bytes.into()))
        })
        .collect()
}

/// The project as undo sees it: the session over it.
struct Undone<'a>(&'a mut Session);

impl ryu_session::activity::Project for Undone<'_> {
    fn root(&self) -> &Path {
        self.0.root()
    }

    fn current(&self) -> Result<Files> {
        snapshot(self.0.root())
    }

    /// Feature files go back before lists and the manifest.
    fn is_index(&self, p: &str) -> bool {
        p.ends_with("/part.json") || !p.contains('/')
    }

    fn remove(&self, path: &Path) -> Result<()> {
        crate::doc::project::remove_file(self.0.root(), path)
    }

    fn reload(&mut self) -> Result<()> {
        self.0.reload()
    }

    /// An official release record is never put back (#1195, as ryuplm's
    /// #1165): it is committed on the release branch and tagged, and the
    /// commit guard refuses to change or delete it, so undo refuses first,
    /// writing nothing.
    fn may_revert(&mut self, files: &[FileChange]) -> Result<()> {
        let records: Vec<&str> = files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| ryupdm::history::record_at(p).is_some())
            .collect();
        if records.is_empty() {
            return Ok(());
        }
        let releases = crate::release::history(self.0)
            .map(|(_, r)| r)
            .unwrap_or_default();
        let official: Vec<(&str, &str)> = records
            .into_iter()
            .filter_map(|p| Some((p, releases.official.get(p)?.commit.as_str())))
            .collect();
        if official.is_empty() {
            return Ok(());
        }
        let paths: Vec<&str> = official.iter().map(|(p, _)| *p).collect();
        Err(Error::new(
            Code::UndoReleased,
            format!(
                "nothing was undone: it would change or delete {} official release record(s) ({}); records never change once official: obsolete the release instead (`ryucad release obsolete <part> <label>`)",
                paths.len(),
                paths.join(", ")
            ),
        )
        .with("files", &paths)
        .with(
            "official",
            official
                .iter()
                .map(|(p, c)| json!({"path": p, "commit": c}))
                .collect::<Vec<_>>(),
        ))
    }
}

/// Undoes (or with `redo`, redoes) an entry: `entry`, or the caller's
/// latest that can be. Records the result as a new entry.
pub fn undo(
    live: &mut Live,
    session: &mut Session,
    who: &str,
    entry: Option<u64>,
    redo: bool,
) -> Result<Value> {
    let seq = ryu_session::activity::undo(live, &mut Undone(session), who, entry, redo)?;
    let revisions: BTreeMap<String, String> = session
        .project()
        .parts
        .values()
        .map(|p| (p.id.to_string(), p.revision.clone()))
        .collect();
    Ok(json!({
        "entry": live.log.get(seq).expect("just made").to_json(),
        "revisions": revisions,
    }))
}
