//! Release packages for a design project's parts (design 1035, plan
//! 14.E): what ryupdm's package core holds (design 436), built by the
//! commands an agent calls, over a session of the release's official
//! commit, so a package and a clone's rebuild are the same bytes.

use crate::error::{Error, Result};
use crate::session::Session;
use std::path::{Path, PathBuf};

/// A session over a commit's files, written into a folder of its own:
/// the project at a depth that holds every alias (`../…`), gone on drop.
pub struct At {
    folder: PathBuf,
    session: Session,
    _dir: tempfile::TempDir,
}

impl At {
    /// The files of `commit` in the repository of the project at `root`.
    pub fn open(root: &Path, commit: &str) -> Result<At> {
        let r = crate::git::revision(root, commit)?;
        let depth = r
            .files
            .keys()
            .map(|p| p.split('/').take_while(|s| *s == "..").count())
            .max()
            .unwrap_or(0);
        let dir = tempfile::tempdir().map_err(|e| Error::io(Path::new("."), &e))?;
        let mut folder = dir.path().to_path_buf();
        for i in 0..depth {
            folder = folder.join(format!("d{i}"));
        }
        let folder = folder.join("project");
        for (path, bytes) in &r.files {
            let at = folder.join(path);
            if let Some(parent) = at.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
            }
            std::fs::write(&at, bytes).map_err(|e| Error::io(&at, &e))?;
        }
        let session = Session::open(&folder)?;
        Ok(At {
            folder,
            session,
            _dir: dir,
        })
    }

    /// The folder the project was written into.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The session over it.
    pub fn session(&mut self) -> &mut Session {
        &mut self.session
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::ProjectKind;
    use crate::project::tests::{design_in, library_in, manifest};

    #[test]
    fn a_commits_files_open_as_a_session_and_go_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("board");
        let git = |a: &[&str]| crate::git::tests::git(&root, a);
        manifest(&root, ProjectKind::Design, &[]);
        library_in(&root);
        design_in(&root);
        git(&["init", "-q"]);
        git(&["add", "."]);
        git(&["commit", "-q", "-m", "base"]);
        let head = crate::git::revision(&root, "HEAD").unwrap().commit;
        // A working change the commit hasn't got.
        std::fs::write(root.join("style.json"), "{}").unwrap();
        let mut at = At::open(&root, &head).unwrap();
        let folder = at.folder().to_path_buf();
        assert!(folder.join(crate::project::MANIFEST).exists());
        assert!(
            !folder.join("style.json").exists(),
            "the commit's files only"
        );
        assert_eq!(
            at.session().project().manifest.project,
            crate::project::Project::load(&root)
                .unwrap()
                .manifest
                .project
        );
        drop(at);
        assert!(!folder.exists(), "gone with it");
    }
}
