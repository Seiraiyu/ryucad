//! Coverage (design 1027): which controlled changes of a catalogue, from a
//! base to its working files, the ECOs in the change cover. A part is
//! controlled when the base holds an official release record of it; a
//! controlled change is its content changed, a row of its BOM diff, a
//! release or obsolete record proposed for it, or its file gone.

use crate::Plm;
use crate::catalogue::{MANIFEST, NAME};
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::load::Catalogue;
use crate::reps::{At, Reps};
use crate::session::Session;
use crate::source::Source;
use ryupdm::config::Config;
use ryupdm::history::Releases;
use ryupdm::product::Product;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// What a change is judged against.
pub struct Base {
    /// As asked (`--against`'s text) or the release branch's name.
    pub rev: String,
    pub commit: String,
    pub files: BTreeMap<String, Vec<u8>>,
    /// `None` when the base has no catalogue here: nothing is controlled.
    pub cat: Option<Catalogue>,
    /// `eco.required` in the base's `ryupdm.json`.
    pub required: bool,
}

/// A base, or why there is none.
pub enum Judged {
    Base(Box<Base>),
    None(String),
}

/// The base: `against` when given, else the merge-base of `HEAD` with the
/// release branch as this clone has it. Outside a repository, with no
/// release branch, no commit or no shared history there is none, and why.
pub fn base(session: &mut Session, against: Option<&str>) -> Result<Judged> {
    let repo = match crate::release::history(session) {
        Ok((repo, _)) => repo,
        Err(e) if e.code == Code::NotAGitRepo => {
            return Ok(Judged::None("not in a Git repository".into()));
        }
        Err(e) => return Err(e),
    };
    let (rev, commit) = match against {
        Some(r) => (r.to_owned(), crate::reps::commit_hex(repo.gix(), r)?),
        None => {
            let config = Config::read_in(&session.snapshot(), NAME)?;
            let Some(branch) = ryupdm::history::branch(repo.gix(), &config.release_branch)? else {
                return Ok(Judged::None(format!(
                    "no release branch {}",
                    config.release_branch
                )));
            };
            let Some(head) = repo.head_commit() else {
                return Ok(Judged::None("no commit yet".into()));
            };
            let Some(mb) = repo.merge_base(&head, &branch.tip)? else {
                return Ok(Judged::None(format!(
                    "HEAD and {} share no history",
                    branch.name
                )));
            };
            (branch.name, mb)
        }
    };
    let files = ryupdm::history::files_for::<Plm>(repo.gix(), &commit, repo.prefix())?;
    let cat = files
        .contains_key(MANIFEST)
        .then(|| Catalogue::load(&files))
        .transpose()?;
    let required = Config::read_in(&files, NAME)
        .map(|c| c.eco_required)
        .unwrap_or(false);
    Ok(Judged::Base(Box::new(Base {
        rev,
        commit,
        files,
        cat,
        required,
    })))
}

/// The parts `files` (the base) holds an official release record of: a
/// record whose path the release branch holds as official, or held and
/// changed since.
pub fn controlled(files: &dyn Source, releases: &Releases) -> BTreeSet<Id> {
    let Ok(records) = ryupdm::record::Records::read_in(files, NAME) else {
        return BTreeSet::new();
    };
    records
        .entries
        .iter()
        .filter(|e| {
            releases.official.contains_key(&e.path) || releases.modified.contains_key(&e.path)
        })
        .map(|e| e.part.clone())
        .collect()
}

/// `eco check`'s answer (Task 17).
pub fn answer(_: &mut Session, _: Option<&str>, _: &[String]) -> Result<Value> {
    Err(Error::new(Code::Internal, "not yet"))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_part_is_controlled_when_the_base_holds_an_official_record_of_it() {
        let mut f =
            crate::load::tests::files(&[("0000000000001", "A-1"), ("0000000000002", "A-2")]);
        let rec = |part: &str, label: &str| format!("releases/{part}/{label}.json");
        f.insert(rec("0000000000001", "A"), b"{}".to_vec()); // bytes don't matter here
        f.insert(rec("0000000000002", "A"), b"{}".to_vec());
        let mut releases = ryupdm::history::Releases::default();
        releases.official.insert(
            rec("0000000000001", "A"),
            ryupdm::history::Official {
                commit: "c".repeat(40),
                blob: gix::ObjectId::null(gix::hash::Kind::Sha1),
                shallow: false,
            },
        );
        let got = controlled(&f, &releases);
        assert_eq!(
            got.into_iter().map(|i| i.to_string()).collect::<Vec<_>>(),
            ["0000000000001"]
        );
    }
}
