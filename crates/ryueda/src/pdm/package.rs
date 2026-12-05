//! Release packages for a design project's parts (design 1035, plan
//! 14.E): what ryupdm's package core holds (design 436), built by the
//! commands an agent calls, over a session of the release's official
//! commit, so a package and a clone's rebuild are the same bytes.

use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use ryupdm::package::{BuiltWith, Format};
use ryupdm::record::{Kind, Records};
use std::path::{Path, PathBuf};

/// ryueda's formats when the project names none (design 1035): a board
/// takes `fab` and `render`, a design `bom`, `assembly` and `schematic`.
pub const DEFAULT: [Format; 5] = [
    Format::Bom,
    Format::Render,
    Format::Fab,
    Format::Assembly,
    Format::Schematic,
];

/// The formats `ryupdm.json` in `files` names, else ryueda's.
pub fn formats(files: &dyn ryu_doc::source::Source) -> Result<Vec<Format>> {
    let c = ryupdm::config::Config::read_in(files, super::NAME)?;
    Ok(c.packages.clone().unwrap_or_else(|| DEFAULT.to_vec()))
}

/// This build, as a package names it.
pub fn this_build() -> BuiltWith {
    BuiltWith {
        product: "ryueda",
        version: env!("CARGO_PKG_VERSION").to_owned(),
        commit: env!("RYUEDA_COMMIT").to_owned(),
    }
}

/// The record of `part`'s release `label` (else its latest official
/// one), official in this clone: its label, official commit and bytes.
pub fn official(
    session: &mut Session,
    part: &Id,
    label: Option<&str>,
) -> Result<(String, String, Vec<u8>)> {
    let (repo, releases) = super::history(session)?;
    let label = match label {
        Some(l) => l.to_owned(),
        None => match ryupdm::state::derive_for::<crate::Eda>(&session.snapshot(), part, &releases)
            .status
        {
            ryupdm::state::Status::Released(l)
            | ryupdm::state::Status::Modified(l)
            | ryupdm::state::Status::Obsolete(l) => l,
            _ => {
                return Err(Error::new(
                    Code::LabelNotFound,
                    format!("{part} has no official release to package"),
                )
                .with("part", part));
            }
        },
    };
    let obsolete = format!("{}/{part}/{label}.obsolete.json", super::RELEASES);
    if releases.official.contains_key(&obsolete) {
        return Err(Error::new(
            Code::ReleaseObsolete,
            format!("{part} {label} is obsolete: obsolete releases have no package"),
        )
        .with("part", part)
        .with("label", &label));
    }
    let path = format!("{}/{part}/{label}.json", super::RELEASES);
    let Some(o) = releases.official.get(&path) else {
        let records = Records::read_in(&session.snapshot(), super::NAME)?;
        let known = records
            .of(part)
            .any(|e| e.label == label && e.kind == Kind::Release);
        return Err(if known {
            Error::new(
                Code::LabelNotOfficial,
                format!(
                    "{part} {label} is proposed, not official: only official releases are packaged"
                ),
            )
        } else {
            Error::new(
                Code::LabelNotFound,
                format!("{part} has no release {label}"),
            )
        }
        .with("part", part)
        .with("label", &label));
    };
    let bytes = repo
        .gix()
        .find_object(o.blob)
        .map_err(|e| Error::new(Code::Internal, format!("reading {path}: {e}")))?
        .data
        .clone();
    Ok((label, o.commit.clone(), bytes))
}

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
