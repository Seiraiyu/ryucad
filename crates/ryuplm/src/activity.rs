//! The activity log and undo: `ryu-session`'s, over ryuplm's files.

use crate::Plm;
use crate::error::{Code, Error, Result};
use crate::session::Session;
use ryu_session::activity::{FileChange, Files};
use ryu_session::live::Live;
use serde_json::{Value, json};
use std::path::Path;

/// The catalogue as undo sees it: the session over it.
struct Undone<'a>(&'a mut Session);

impl ryu_session::activity::Project for Undone<'_> {
    fn root(&self) -> &Path {
        self.0.root()
    }

    fn current(&self) -> Result<Files> {
        crate::session::current(self.0.root())
    }

    /// The manifest and the settings go back before the items they judge.
    fn is_index(&self, p: &str) -> bool {
        p == crate::catalogue::MANIFEST || p == ryupdm::PDM_CONFIG
    }

    fn remove(&self, path: &Path) -> Result<()> {
        crate::session::remove_file(self.0.root(), path)
    }

    fn reload(&mut self) -> Result<()> {
        self.0.reload()
    }

    /// An official release record is never put back (#1165): it is
    /// committed on the release branch and tagged, and the commit guard
    /// refuses to change or delete it, so undo refuses first.
    fn may_revert(&mut self, files: &[FileChange]) -> Result<()> {
        let records: Vec<&str> = files
            .iter()
            .map(|f| f.path.as_str())
            .filter(|p| ryupdm::history::record_at(p).is_some())
            .collect();
        if records.is_empty() {
            return Ok(());
        }
        let releases = crate::release::releases_or_none(self.0);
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
                "nothing was undone: it would change or delete {} official release record(s) ({}); records never change once official: obsolete the release instead (`ryuplm release obsolete <item> <label>`)",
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
/// latest that can be. Records the result as a new entry, and answers it
/// with the catalogue's revision now.
pub fn undo(
    live: &mut Live<Plm>,
    session: &mut Session,
    who: &str,
    entry: Option<u64>,
    redo: bool,
) -> Result<Value> {
    let seq = ryu_session::activity::undo(live, &mut Undone(session), who, entry, redo)?;
    Ok(json!({
        "entry": live.log.get(seq).expect("just made").to_json(),
        "revision": session.revision(),
    }))
}
