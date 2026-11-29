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

/// One controlled part's change from the base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub part: Id,
    pub document: bool,
    /// Its number now, else at the base.
    pub number: String,
    /// Of `file`, `bom`, `release`, `obsolete`, `deleted`, sorted.
    pub what: BTreeSet<&'static str>,
    /// The BOM rows changed, by key.
    pub rows: BTreeSet<String>,
}

fn number_in(cat: &Catalogue, id: &Id) -> Option<String> {
    cat.items
        .get(id)
        .map(|i| i.number.clone())
        .or_else(|| cat.documents.get(id).map(|d| d.number.clone()))
}

/// The release and obsolete records `now` holds for `part` that `base`
/// hasn't, as `release` or `obsolete`.
fn proposed(base: &dyn Source, now: &dyn Source, part: &Id) -> BTreeSet<&'static str> {
    let read = |s: &dyn Source| ryupdm::record::Records::read_in(s, NAME).unwrap_or_default();
    let (b, n) = (read(base), read(now));
    let had: BTreeSet<&str> = b.of(part).map(|e| e.path.as_str()).collect();
    n.of(part)
        .filter(|e| !had.contains(e.path.as_str()))
        .map(|e| match e.kind {
            ryupdm::record::Kind::Release => "release",
            ryupdm::record::Kind::Obsolete => "obsolete",
        })
        .collect()
}

/// Every controlled part's change from `base` (its files and catalogue,
/// representations read at `at_base`) to `now` (at `at_now`); parts with
/// none are left out, in part ID order.
#[allow(clippy::too_many_arguments)]
pub fn changes(
    base_files: &dyn Source,
    base: &Catalogue,
    at_base: &At,
    now_files: &dyn Source,
    now: &Catalogue,
    at_now: &At,
    controlled: &BTreeSet<Id>,
    reps: &mut dyn Reps,
) -> Vec<Change> {
    let items: BTreeSet<Id> = controlled
        .iter()
        .filter(|p| base.items.contains_key(*p) || now.items.contains_key(*p))
        .cloned()
        .collect();
    let rows = crate::bom_diff::changed_keys(base, at_base, now, at_now, &items, reps);
    let mut out = Vec::new();
    for p in controlled {
        let (was, is) = (base.holds(p), now.holds(p));
        let mut what = BTreeSet::new();
        if was && !is {
            what.insert("deleted");
        }
        if was && is {
            let c = |s: &dyn Source| <Plm as Product>::content(s, p).ok();
            if c(base_files) != c(now_files) {
                what.insert("file");
            }
        }
        what.extend(proposed(base_files, now_files, p));
        let r = rows.get(p).cloned().unwrap_or_default();
        if !r.is_empty() {
            what.insert("bom");
        }
        if what.is_empty() {
            continue;
        }
        out.push(Change {
            part: p.clone(),
            document: base.documents.contains_key(p) || now.documents.contains_key(p),
            number: number_in(now, p)
                .or_else(|| number_in(base, p))
                .unwrap_or_default(),
            what,
            rows: r,
        });
    }
    out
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

    #[test]
    fn every_kind_of_controlled_change_is_found() {
        let (base_files, mut reps) = crate::bom::tests::pcba();
        let base = Catalogue::load(&base_files).unwrap();
        let ids: Vec<Id> = base.items.keys().cloned().collect();
        let (a, b, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
        let mut now_files = base_files.clone();
        // a: an own line's quantity changed.
        let mut ia = base.items[&a].clone();
        ia.bom[0].quantity = "9".into();
        now_files.insert(crate::ids::item_path(&a), ia.to_text().into_bytes());
        // b: renamed (its content changes).
        let mut ib = base.items[&b].clone();
        ib.name = Some("Renamed".into());
        now_files.insert(crate::ids::item_path(&b), ib.to_text().into_bytes());
        // c: deleted.
        now_files.remove(&crate::ids::item_path(&c));
        let now = Catalogue::load(&now_files).unwrap();
        let ctl: BTreeSet<Id> = [a.clone(), b.clone(), c.clone()].into();
        let got = changes(
            &base_files,
            &base,
            &At::Commit("b".into()),
            &now_files,
            &now,
            &At::Working,
            &ctl,
            &mut reps,
        );
        let by: BTreeMap<String, Vec<&str>> = got
            .iter()
            .map(|x| (x.part.to_string(), x.what.iter().copied().collect()))
            .collect();
        assert_eq!(by[a.as_str()], ["bom", "file"]);
        assert_eq!(by[b.as_str()], ["file"]);
        assert_eq!(by[c.as_str()], ["deleted"]);
        let ra = &got.iter().find(|x| x.part == a).unwrap().rows;
        // Its own line, and the linked row whose item (c) is gone.
        let keys: Vec<&str> = ra.iter().map(String::as_str).collect();
        assert_eq!(keys.len(), 2, "{keys:?}");
        assert!(keys[0].starts_with("own:"), "{keys:?}");
        assert!(
            keys[1].starts_with("ryueda:") && keys[1].ends_with(":mcu"),
            "{keys:?}"
        );
    }
}
