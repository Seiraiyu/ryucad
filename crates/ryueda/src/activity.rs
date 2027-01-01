//! The activity log and undo: `ryu-session`'s, over ryueda's files.

use crate::error::Result;
use crate::id::Id;
use crate::session::Session;
use crate::{Eda, project};
use ryu_session::activity::{FileChange, Files};
use ryu_session::live::Live;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

/// The project as undo sees it: the session over it.
struct Undone<'a>(&'a mut Session);

impl ryu_session::activity::Project for Undone<'_> {
    fn root(&self) -> &Path {
        self.0.root()
    }

    fn current(&self) -> Result<Files> {
        crate::session::current(self.0.root())
    }

    /// Library files go back before the manifest that names their
    /// libraries, a block's files before its `block.json`, and a board's
    /// `board.json` before its placements.
    fn is_index(&self, p: &str) -> bool {
        is_index(p)
    }

    fn remove(&self, path: &Path) -> Result<()> {
        remove_file(self.0.root(), path)
    }

    fn reload(&mut self) -> Result<()> {
        self.0.reload()
    }

    fn settle(&self, current: &Files, files: &mut Vec<FileChange>) {
        settle_marks(current, files);
    }
}

/// Whether the file at `p` lists others (a manifest, a block's file, a
/// board's), so undo writes it back after them and `write::keep` puts it
/// after them (ryueda 15.B).
pub fn is_index(p: &str) -> bool {
    p == project::MANIFEST
        || p.ends_with(&format!("/{}", project::MANIFEST))
        || (p.starts_with("blocks/") && p.ends_with(&format!("/{}", crate::conn::BLOCK_FILE)))
        || matches!(
            p.split('/').collect::<Vec<_>>().as_slice(),
            [crate::board::BOARDS, _, crate::board::BOARD_FILE]
        )
}

/// Each board's mark of an outlined text (`outlined_texts`, #2331) as its
/// drawings will be once `files` are put back over `current`. Undo writes
/// its files itself, past `write::commit`, and another's write may have
/// moved the mark since the entry: that is no change of theirs to keep, and
/// what the entry held of it may no longer be so. While a drawing can't be
/// read, the mark is what it is now, or what the entry held of a board that
/// isn't there now (#2814).
fn settle_marks(current: &Files, files: &mut Vec<FileChange>) {
    use crate::board::file as bf;
    let boards: BTreeSet<String> = files
        .iter()
        .filter_map(|f| {
            let (id, rest) = (f.path.strip_prefix(bf::BOARDS)?)
                .strip_prefix('/')?
                .split_once('/')?;
            (rest == bf::BOARD_FILE || rest.starts_with(bf::DRAWINGS)).then(|| id.to_owned())
        })
        .collect();
    for id in boards {
        let path = format!("{}/{id}/{}", bf::BOARDS, bf::BOARD_FILE);
        let now = current.get(&path);
        // The entry's own part of `board.json` was the mark alone: nothing of
        // it to put back, whatever another has done to the board since.
        files.retain(|f| f.path != path || !only_the_mark(f));
        let at = files.iter().position(|f| f.path == path);
        if let Some(f) = at.map(|i| &mut files[i])
            && let (Some(a), Some(n)) = (&f.after, now)
            && let (Some(mut a), Some(n_read)) = (bf::read_board(a), bf::read_board(n))
            && a.outlined_texts != n_read.outlined_texts
        {
            a.outlined_texts = n_read.outlined_texts;
            if a == n_read {
                f.after = Some(n.clone());
            }
        }
        let Some(mut board) = (match at {
            Some(i) => files[i].before.as_ref(),
            None => now,
        })
        .and_then(|b| bf::read_board(b)) else {
            continue;
        };
        let folder = format!("{}/{id}/{}/", bf::BOARDS, bf::DRAWINGS);
        let put: BTreeSet<&str> = files.iter().map(|f| f.path.as_str()).collect();
        // The files the board's drawings are loaded from, and no other there.
        let drawing = |p: &str| {
            (p.strip_prefix(&folder)
                .and_then(|f| f.strip_suffix(".json")))
            .is_some_and(|id| Id::parse(id, "drawing").is_ok())
        };
        let drawings: Vec<&Arc<[u8]>> = current
            .range(folder.clone()..)
            .take_while(|(p, _)| p.starts_with(&folder))
            .filter(|(p, _)| drawing(p) && !put.contains(p.as_str()))
            .map(|(_, b)| b)
            .chain(
                files
                    .iter()
                    .filter(|f| drawing(&f.path))
                    .filter_map(|f| f.before.as_ref()),
            )
            .collect();
        // The mark stays while a drawing that can't be read may hold one
        // (#2814). Every drawing is read only where that would take it out.
        let was = (now.and_then(|b| bf::read_board(b)))
            .map_or(board.outlined_texts, |b| b.outlined_texts);
        let outlined = drawings.iter().any(|b| bf::holds_outline(b))
            || was && drawings.iter().any(|b| bf::read_drawing(b).is_none());
        if board.outlined_texts != outlined {
            board.outlined_texts = outlined;
            let right = Some(Arc::from(bf::board_text(&board).as_bytes()));
            match at {
                Some(i) => files[i].before = right,
                None => files.push(FileChange {
                    path: path.clone(),
                    before: right,
                    after: now.cloned(),
                }),
            }
        }
        files.retain(|f| f.path != path || f.before != f.after);
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
}

/// Whether a change of a `board.json` moved nothing but its mark of an
/// outlined text (and the format that follows it).
fn only_the_mark(f: &FileChange) -> bool {
    use crate::board::file::read_board;
    let (Some(b), Some(a)) = (&f.before, &f.after) else {
        return false;
    };
    let (Some(mut b), Some(a)) = (read_board(b), read_board(a)) else {
        return false;
    };
    let moved = b.outlined_texts != a.outlined_texts;
    b.outlined_texts = a.outlined_texts;
    moved && b == a
}

/// Deletes the file at `path`, and the folders under `root` that leaves
/// empty: undoing a block's creation takes its folder too. The delete is
/// noted for a daemon's watch, as writes are (`ryu_doc::source`), so the
/// next narrowed check takes it whatever events say (#263, #1221).
pub fn remove_file(root: &Path, path: &Path) -> Result<()> {
    crate::source::keep_found(path)?;
    std::fs::remove_file(path).map_err(|e| crate::error::Error::io(path, &e))?;
    crate::source::note_removed(path);
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d == root || !d.starts_with(root) || std::fs::remove_dir(d).is_err() {
            break;
        }
        dir = d.parent();
    }
    Ok(())
}

/// Undoes (or with `redo`, redoes) an entry: `entry`, or the caller's
/// latest that can be. Records the result as a new entry, and answers it
/// with the revisions now.
pub fn undo(
    live: &mut Live<Eda>,
    session: &mut Session,
    who: &str,
    entry: Option<u64>,
    redo: bool,
) -> Result<Value> {
    let seq = ryu_session::activity::undo(live, &mut Undone(session), who, entry, redo)?;
    Ok(json!({
        "entry": live.log.get(seq).expect("just made").to_json(),
        "revisions": crate::server::revisions(session.project()),
    }))
}

/// `undo --dry-run` (or redo's, ryueda 15.A): the files undo would put
/// back, previewed as a write is, so the answer's `checks` says their
/// effect. Not judged: putting back an earlier state is never refused
/// for the faults it restores.
pub fn undo_dry(
    live: &Live<Eda>,
    session: &mut Session,
    who: &str,
    entry: Option<u64>,
    redo: bool,
) -> Result<Value> {
    let (target, files) =
        ryu_session::activity::undo_plan(live, &mut Undone(session), who, entry, redo)?;
    let mut gone = crate::write::Writes::default();
    let mut blobs = Vec::new();
    for f in &files {
        match &f.before {
            Some(b) => blobs.push((f.path.clone(), b.clone())),
            None => gone.delete(f.path.clone()),
        }
    }
    let after = crate::write::proposed_with(session, &gone, &blobs)?;
    let written: Vec<String> = files.iter().map(|f| f.path.clone()).collect();
    let bytes = files
        .iter()
        .map(|f| (f.path.clone(), f.before.clone()))
        .collect();
    session.preview(after, &written, bytes);
    Ok(json!({
        "entry": target,
        "files": files
            .iter()
            .map(|f| json!({
                "path": f.path,
                "change": if f.before.is_some() { "written" } else { "deleted" },
            }))
            .collect::<Vec<_>>(),
        "revisions": crate::server::revisions(session.project()),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file removed is noted for the watch, as a file written is
    /// (#263, #1221's review).
    #[test]
    fn a_removed_file_is_noted_for_the_watch() {
        crate::source::note_writes();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let comp = root.join("blocks/b/components/r1.json");
        std::fs::create_dir_all(comp.parent().unwrap()).unwrap();
        std::fs::write(&comp, "{}").unwrap();
        remove_file(&root, &comp).unwrap();
        let noted = crate::source::take_written(std::slice::from_ref(&root));
        assert!(noted.contains(&comp), "{noted:?}");
    }

    #[test]
    fn removing_a_file_takes_the_folders_it_empties() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let comp = root.join("blocks/b/components/r1.json");
        std::fs::create_dir_all(comp.parent().unwrap()).unwrap();
        std::fs::write(&comp, "{}").unwrap();
        std::fs::write(root.join("blocks/b/block.json"), "{}").unwrap();
        remove_file(root, &comp).unwrap();
        assert!(!root.join("blocks/b/components").exists());
        assert!(root.join("blocks/b").exists());
        remove_file(root, &root.join("blocks/b/block.json")).unwrap();
        assert!(!root.join("blocks").exists());
        assert!(root.exists());
    }
}
