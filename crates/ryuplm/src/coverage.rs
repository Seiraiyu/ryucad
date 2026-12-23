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

/// A base found, before its files are read: what decides cheaply
/// whether coverage is judged at all.
pub struct Located {
    /// As asked (`--against`'s text) or the release branch's name.
    pub rev: String,
    pub commit: String,
    /// `eco.required` in the base's `ryupdm.json`.
    pub required: bool,
    /// Whether the base holds any ECO file.
    pub ecos: bool,
}

/// A base located, or why there is none.
pub enum Found {
    At(Located),
    None(String),
}

/// The base: `against` when given, else the merge-base of `HEAD` with the
/// release branch as this clone has it. Outside a repository, with no
/// release branch, no commit or no shared history there is none, and why.
/// Reads only the base's `ryupdm.json` and whether its `changes/` tree has
/// entries, so a catalogue without ECOs pays nothing more.
pub fn locate(session: &mut Session, against: Option<&str>) -> Result<Found> {
    let repo = match crate::release::history(session) {
        Ok((repo, _)) => repo,
        Err(e) if e.code == Code::NotAGitRepo => {
            return Ok(Found::None("not in a Git repository".into()));
        }
        Err(e) => return Err(e),
    };
    let (rev, commit) = match against {
        // As check's own base reads it: a Git revision or a release (#1081).
        Some(r) => (r.to_owned(), crate::release::commit_of(session, r, None)?),
        None => {
            let config = Config::read_in(&session.snapshot(), NAME)?;
            let Some(branch) = ryupdm::history::branch(repo.gix(), &config.release_branch)? else {
                return Ok(Found::None(format!(
                    "no release branch {}",
                    config.release_branch
                )));
            };
            let Some(head) = repo.head_commit() else {
                return Ok(Found::None("no commit yet".into()));
            };
            let Some(mb) = repo.merge_base(&head, &branch.tip)? else {
                return Ok(Found::None(format!(
                    "HEAD and {} share no history",
                    branch.name
                )));
            };
            (branch.name, mb)
        }
    };
    let config = ryupdm::history::file_at(repo.gix(), &commit, repo.prefix(), ryupdm::PDM_CONFIG)?;
    let required = config
        .and_then(|b| String::from_utf8(b).ok())
        .and_then(|t| crate::canonical::parse(&t).ok())
        .and_then(|v| Config::from_json_in(&v, NAME).ok())
        .is_some_and(|c| c.eco_required);
    let oid = gix::ObjectId::from_hex(commit.as_bytes()).map_err(ryupdm::history::git_error)?;
    let ecos = crate::eco_history::changes_of(repo.gix(), oid, repo.prefix())?
        .is_some_and(|(_, entries)| !entries.is_empty());
    Ok(Found::At(Located {
        rev,
        commit,
        required,
        ecos,
    }))
}

#[cfg(test)]
thread_local! {
    /// How many bases this thread has read for coverage (tests of cost).
    pub(crate) static BASES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The located base's files and catalogue, read from its commit.
pub fn load(session: &mut Session, at: Located) -> Result<Base> {
    #[cfg(test)]
    BASES.with(|c| c.set(c.get() + 1));
    let (repo, _) = crate::release::history(session)?;
    let files = ryupdm::history::files_for::<Plm>(repo.gix(), &at.commit, repo.prefix())?;
    let cat = files
        .contains_key(MANIFEST)
        .then(|| Catalogue::load(&files))
        .transpose()?;
    Ok(Base {
        rev: at.rev,
        commit: at.commit,
        files,
        cat,
        required: at.required,
    })
}

/// [`locate`] then [`load`]: the base, its files read.
pub fn base(session: &mut Session, against: Option<&str>) -> Result<Judged> {
    Ok(match locate(session, against)? {
        Found::None(why) => Judged::None(why),
        Found::At(at) => Judged::Base(Box::new(load(session, at)?)),
    })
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

/// What [`cover`] judges.
#[derive(Clone, Copy)]
pub struct Input<'a> {
    pub base_files: &'a dyn Source,
    pub base: &'a Catalogue,
    pub at_base: &'a At,
    pub now_files: &'a dyn Source,
    pub now: &'a Catalogue,
    pub at_now: &'a At,
    pub controlled: &'a BTreeSet<Id>,
    /// `eco.required` at the base: whether an uncovered change is an error.
    pub required: bool,
    pub base_commit: &'a str,
    /// The implemented ECO that covers a release proposal of a part, if
    /// any (Task 22): one that arrived after the part's latest official
    /// record and lists it.
    pub earlier: &'a dyn Fn(&Id) -> Option<Id>,
}

/// One controlled change and what covers it.
#[derive(Clone, Debug)]
pub struct Judgement {
    pub change: Change,
    /// ECOs in the change listing it.
    pub covered_by: Vec<Id>,
    /// An implemented ECO covering a release proposal, when no ECO in the
    /// change does.
    pub earlier: Option<Id>,
}

impl Judgement {
    pub fn covered(&self) -> bool {
        !self.covered_by.is_empty() || self.earlier.is_some()
    }
}

#[derive(Clone, Debug)]
pub struct Covered {
    /// The ECO files changed or added since the base, with no resolution.
    pub ecos: Vec<Id>,
    pub judged: Vec<Judgement>,
    pub faults: Vec<Fault>,
}

impl Covered {
    pub fn uncovered(&self) -> usize {
        self.judged.iter().filter(|j| !j.covered()).count()
    }
}

fn bytes_of(s: &dyn Source, path: &str) -> Option<Vec<u8>> {
    s.read(path).ok().flatten().map(|b| b.to_vec())
}

/// Coverage of the change from `i.base` to `i.now`.
pub fn cover(i: &Input, reps: &mut dyn Reps) -> Covered {
    let ecos: Vec<Id> = i
        .now
        .ecos
        .iter()
        .filter(|(id, e)| {
            let p = crate::ids::eco_path(id);
            e.resolution.is_none() && bytes_of(i.base_files, &p) != bytes_of(i.now_files, &p)
        })
        .map(|(id, _)| id.clone())
        .collect();
    let changed = changes(
        i.base_files,
        i.base,
        i.at_base,
        i.now_files,
        i.now,
        i.at_now,
        i.controlled,
        reps,
    );
    let mut faults = Vec::new();
    let mut judged = Vec::new();
    for c in changed {
        let covered_by: Vec<Id> = ecos
            .iter()
            .filter(|e| i.now.ecos[*e].lists(&c.part))
            .cloned()
            .collect();
        let only_proposed = c.what.iter().all(|w| matches!(*w, "release" | "obsolete"));
        let earlier = (covered_by.is_empty() && only_proposed)
            .then(|| (i.earlier)(&c.part))
            .flatten();
        let j = Judgement {
            change: c,
            covered_by,
            earlier,
        };
        if !j.covered() && i.required {
            let c = &j.change;
            let who = if c.document { "document" } else { "item" };
            faults.push(Fault::of(
                Severity::Error,
                Error::new(
                    Code::EcoUncovered,
                    format!(
                        "{who} {} ({}) has an official release and changed ({}); no ECO in this change lists it: run `ryuplm eco affect <eco> {} …`",
                        c.part, c.number, c.what.iter().copied().collect::<Vec<_>>().join(", "), c.number
                    ),
                )
                .with(who, &c.part)
                .with("number", &c.number)
                .with("changes", c.what.iter().collect::<Vec<_>>())
                .with("rows", &c.rows)
                .with("base", i.base_commit)
                .with("path", if c.document { crate::ids::document_path(&c.part) } else { crate::ids::item_path(&c.part) }),
            ));
        }
        judged.push(j);
    }
    // An ECO in the change listing a part that didn't change at all, and
    // row overrides naming rows that didn't change.
    let changed_rows: BTreeMap<&Id, &BTreeSet<String>> = judged
        .iter()
        .map(|j| (&j.change.part, &j.change.rows))
        .collect();
    for eid in &ecos {
        let e = &i.now.ecos[eid];
        for (n, a) in e.affected.iter().enumerate() {
            let p = a.part();
            let differs = changed_rows.contains_key(p) || {
                let c = |s: &dyn Source| <Plm as Product>::content(s, p).ok();
                c(i.base_files) != c(i.now_files)
                    || !proposed(i.base_files, i.now_files, p).is_empty()
            };
            let at = |e: Error| {
                Fault::of(
                    Severity::Warning,
                    e.with("eco", eid)
                        .with("path", crate::ids::eco_path(eid))
                        .with("pointer", format!("/affected/{n}")),
                )
            };
            if !differs {
                faults.push(at(Error::new(
                    Code::EcoAffectedUnchanged,
                    format!(
                        "ECO {} lists {p}, which this change doesn't change",
                        e.number
                    ),
                )
                .with("part", p)));
                continue;
            }
            if let crate::eco::Affected::Item { rows, .. } = a {
                let empty = BTreeSet::new();
                let known = changed_rows.get(p).copied().unwrap_or(&empty);
                for r in rows.iter().filter(|r| !known.contains(&r.row)) {
                    faults.push(at(Error::new(
                        Code::EcoRowUnknown,
                        format!(
                            "ECO {}: item {p}'s override names row {}, which didn't change",
                            e.number, r.row
                        ),
                    )
                    .with("item", p)
                    .with("row", &r.row)));
                }
            }
        }
    }
    Covered {
        ecos,
        judged,
        faults,
    }
}

/// A judgement as answers give it.
fn judged_json(j: &Judgement) -> Value {
    let c = &j.change;
    let mut v = json!({
        "part": c.part, "kind": if c.document { "document" } else { "item" }, "number": c.number,
        "changes": c.what.iter().collect::<Vec<_>>(), "rows": c.rows,
        "covered_by": j.covered_by, "covered": j.covered(),
    });
    if let Some(e) = &j.earlier {
        v["earlier"] = json!(e);
    }
    v
}

/// The coverage of the session's working files against `base`, with the
/// release branch read (for the earlier-ECO rule): what `check` and
/// `eco check` share.
pub fn of_session(session: &mut Session, base: &Base, within: &[String]) -> Result<Covered> {
    let releases = crate::release::releases_or_none(session);
    // A base without a catalogue here controls nothing.
    let Some(base_cat) = base.cat.clone() else {
        return Ok(Covered {
            ecos: Vec::new(),
            judged: Vec::new(),
            faults: Vec::new(),
        });
    };
    let ctl = controlled(&base.files, &releases);
    let history = crate::eco_history::history(session)?;
    let now_files = session.snapshot();
    let now = session.catalogue().clone();
    let earlier = |p: &Id| crate::eco_history::earlier(&history, &releases, &now, p);
    let mut reps = crate::bom::disk(session, within);
    let input = Input {
        base_files: &base.files,
        base: &base_cat,
        at_base: &At::Commit(base.commit.clone()),
        now_files: &now_files,
        now: &now,
        at_now: &At::Working,
        controlled: &ctl,
        required: base.required,
        base_commit: &base.commit,
        earlier: &earlier,
    };
    let mut c = cover(&input, &mut reps);
    // Implemented ECOs don't change: one the base and the release branch's
    // tip hold, changed or gone here.
    let tip = history.tip.clone().unwrap_or_default();
    for id in history.at_tip.keys() {
        let path = crate::ids::eco_path(id);
        let Some(was) = bytes_of(&base.files, &path) else {
            continue;
        };
        let is = bytes_of(&now_files, &path);
        if is.as_deref() == Some(was.as_slice()) {
            continue;
        }
        let gone = is.is_none();
        c.faults.push(Fault::of(
            Severity::Error,
            Error::new(
                Code::EcoImplementedChanged,
                format!(
                    "ECO {id} is implemented: restore it (`git checkout {} -- {}`); a later ECO supersedes it",
                    base.commit, path
                ),
            )
            .with("eco", id)
            .with("path", &path)
            .with("tip", &tip)
            .with("deleted", gone),
        ));
    }
    Ok(c)
}

/// `eco.check`: `{schema, required, base: {rev, commit} | null, why?,
/// ecos, changes: [{part, kind, number, changes, rows, covered_by,
/// covered, earlier?}], uncovered, faults}`.
pub fn answer(session: &mut Session, against: Option<&str>, within: &[String]) -> Result<Value> {
    match base(session, against)? {
        Judged::None(why) => Ok(
            json!({"schema": crate::OUTPUT_SCHEMA, "required": false, "base": null,
            "why": why, "ecos": [], "changes": [], "uncovered": 0, "faults": []}),
        ),
        Judged::Base(b) => {
            let c = of_session(session, &b, within)?;
            Ok(json!({
                "schema": crate::OUTPUT_SCHEMA,
                "required": b.required,
                "base": {"rev": b.rev, "commit": b.commit},
                "ecos": c.ecos,
                "changes": c.judged.iter().map(judged_json).collect::<Vec<_>>(),
                "uncovered": c.uncovered(),
                "faults": crate::fault::list(&c.faults),
            }))
        }
    }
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
        let mut ia = crate::item::Item::clone(&base.items[&a]);
        ia.bom[0].quantity = "9".into();
        now_files.insert(crate::ids::item_path(&a), ia.to_text().into_bytes());
        // b: renamed (its content changes).
        let mut ib = crate::item::Item::clone(&base.items[&b]);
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

    use crate::eco::{Dispose, Disposition, Eco, Effectivity};

    fn eco_listing(parts: &[&Id]) -> Eco {
        let mut e = Eco::new("ECO-00001", "T");
        for p in parts {
            e.put_item(
                p,
                Some(Disposition::all(Dispose::UseAsIs)),
                Some(Effectivity::Immediate),
            );
        }
        e
    }

    #[test]
    fn an_eco_in_the_change_covers_what_it_lists() {
        let (base_files, mut reps) = crate::bom::tests::pcba();
        let base = Catalogue::load(&base_files).unwrap();
        let ids: Vec<Id> = base.items.keys().cloned().collect();
        let (a, b, c) = (ids[0].clone(), ids[1].clone(), ids[2].clone());
        let mut now_files = base_files.clone();
        for p in [&a, &b] {
            let mut i = crate::item::Item::clone(&base.items[p]);
            i.name = Some("Changed".into());
            now_files.insert(crate::ids::item_path(p), i.to_text().into_bytes());
        }
        let eid = Id::parse("e000000000001", "eco").unwrap();
        let mut e = eco_listing(&[&a, &c]);
        // A row override naming a row that didn't change.
        if let Some(crate::eco::Affected::Item { rows, .. }) =
            e.affected.iter_mut().find(|x| *x.part() == a)
        {
            rows.push(crate::eco::Row {
                row: "own:nothing".into(),
                disposition: Disposition::all(Dispose::Scrap),
                effectivity: None,
            });
        }
        now_files.insert(crate::ids::eco_path(&eid), e.to_text().into_bytes());
        let now = Catalogue::load(&now_files).unwrap();
        let ctl: BTreeSet<Id> = [a.clone(), b.clone(), c.clone()].into();
        let bc = "b".repeat(40);
        let input = Input {
            base_files: &base_files,
            base: &base,
            at_base: &At::Commit("b".repeat(40)),
            now_files: &now_files,
            now: &now,
            at_now: &At::Working,
            controlled: &ctl,
            required: true,
            base_commit: &bc,
            earlier: &|_: &Id| None,
        };
        let got = cover(&input, &mut reps);
        assert_eq!(got.ecos, std::slice::from_ref(&eid));
        let codes: Vec<(Code, Severity, String)> = got
            .faults
            .iter()
            .map(|f| {
                (
                    f.error.code,
                    f.severity,
                    f.error.details["item"]
                        .as_str()
                        .or(f.error.details["part"].as_str())
                        .unwrap_or("")
                        .to_owned(),
                )
            })
            .collect();
        // Uncovered changes first, then each ECO's entries in its order.
        assert_eq!(
            codes,
            [
                (Code::EcoUncovered, Severity::Error, b.to_string()),
                (Code::EcoRowUnknown, Severity::Warning, a.to_string()),
                (Code::EcoAffectedUnchanged, Severity::Warning, c.to_string()),
            ]
        );
        assert_eq!(got.uncovered(), 1);
        // Without eco.required nothing is an error, and the uncovered change is still listed.
        let off = cover(
            &Input {
                required: false,
                ..input
            },
            &mut reps,
        );
        assert!(off.faults.iter().all(|f| !f.is_error()));
        assert_eq!(off.uncovered(), 1);
        // A resolved ECO covers nothing.
        let mut r = e.clone();
        r.resolution = Some(crate::eco::Resolution {
            status: crate::eco::Resolved::Cancelled,
            text: "x".into(),
        });
        let mut nf = now_files.clone();
        nf.insert(crate::ids::eco_path(&eid), r.to_text().into_bytes());
        let nc = Catalogue::load(&nf).unwrap();
        let resolved = cover(
            &Input {
                now_files: &nf,
                now: &nc,
                ..input
            },
            &mut reps,
        );
        assert!(resolved.ecos.is_empty());
        assert_eq!(resolved.uncovered(), 2);
    }
}
