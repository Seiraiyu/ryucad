//! The release checks: every record the checkout holds against the parts,
//! the release branch and the tags. Findings have a fixed shape, version
//! [`SCHEMA`]: `{code, severity, source, part?, label?, message,
//! details?}`, `source` always `release`. Adding a field or a code is not
//! a new schema; changing or removing one is.
//!
//! | Code | Severity | Meaning |
//! |---|---|---|
//! | `release_hash_mismatch` | error | An official record's content or properties differ from the part at its official commit |
//! | `release_stale` | error | A proposed record differs from the working part |
//! | `release_modified` | error | An official record was changed or deleted later, on the release branch or in the working files |
//! | `release_sequence` | error | A label isn't the scheme's next after `supersedes`, `supersedes` isn't the part's previous release, or an obsolete record names no release |
//! | `release_project_mismatch` | error | A record's `project` isn't the manifest's |
//! | `release_part_deleted` | error | A part folder is gone while its latest official release isn't obsolete |
//! | `release_result_changed` | warning | This build rebuilds an official release's content to other body hashes, or can't rebuild it |
//! | `release_tag_missing` | warning | An official release has no tag |
//! | `release_tag_clash` | warning | An official release with no tag can't be tagged: another project's tag is a leading path of its name, or below it (#844) |
//! | `release_tag_moved` | warning | A tag points away from its release's official commit |
//! | `release_tag_orphaned` | warning | A `ryupdm/` tag names no official release |
//! | `release_unapproved` | error | An official record under approval rules whose service attestation says it became official without them |
//! | `release_attestation_invalid` | error | A record under rules whose tag is lightweight, holds no attestation, doesn't verify, or doesn't match the record, its commit or the rules |
//! | `release_attestation_missing` | warning | A record under rules with no tag here: not fetched, or not tagged yet |
//! | `release_attestation_revoked` | warning | A record under rules whose tag a revoked key signed: its approvals have no proof, whatever date it claims |
//! | `release_attestation_unknown` | warning | A record under rules whose tag is a newer attestation than this ryucad reads, its signature good |
//! | `release_package_invalid` | error | An official release's package tag (`…/<label>.package`) whose attestation doesn't verify or names another release (a missing one is never a finding: a project with no service has none) |

use crate::attest::Verdict;
use crate::config::Config;
use crate::history::{Approval, Releases, Tag};
use crate::label;
use crate::product::Product;
use crate::props;
use crate::record::{Entry, Kind, Record, Records};
use crate::state;
use ryu_doc::error::Result;
use ryu_doc::id::{Id, ProjectId};
use ryu_doc::source::Source;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The version of the findings' shape.
pub const SCHEMA: u64 = 1;

/// Every code a release check reports, with its severity.
pub const CODES: [(&str, &str); 17] = [
    ("release_hash_mismatch", "error"),
    ("release_stale", "error"),
    ("release_modified", "error"),
    ("release_sequence", "error"),
    ("release_project_mismatch", "error"),
    ("release_part_deleted", "error"),
    ("release_result_changed", "warning"),
    ("release_tag_missing", "warning"),
    ("release_tag_clash", "warning"),
    ("release_tag_moved", "warning"),
    ("release_tag_orphaned", "warning"),
    ("release_unapproved", "error"),
    ("release_attestation_invalid", "error"),
    ("release_attestation_missing", "warning"),
    ("release_attestation_revoked", "warning"),
    ("release_attestation_unknown", "warning"),
    ("release_package_invalid", "error"),
];

/// One thing a check found.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub code: &'static str,
    pub part: Option<Id>,
    pub label: Option<String>,
    pub message: String,
    /// More about it, as an object, or `Null`.
    pub details: Value,
}

impl Finding {
    fn new(code: &'static str, part: &Id, label: Option<&str>, message: String) -> Finding {
        assert!(CODES.iter().any(|(c, _)| *c == code), "a known code");
        Finding {
            code,
            part: Some(part.clone()),
            label: label.map(str::to_owned),
            message,
            details: Value::Null,
        }
    }

    fn with(mut self, key: &str, value: impl serde::Serialize) -> Finding {
        if !self.details.is_object() {
            self.details = json!({});
        }
        self.details[key] = json!(value);
        self
    }

    pub fn severity(&self) -> &'static str {
        CODES
            .iter()
            .find(|(c, _)| *c == self.code)
            .map(|(_, s)| *s)
            .expect("a known code")
    }

    /// The finding in the schema's shape.
    pub fn to_json(&self) -> Value {
        let mut v = json!({"code": self.code, "severity": self.severity(), "source": "release",
                           "message": self.message});
        if let Some(p) = &self.part {
            v["part"] = json!(p);
        }
        if let Some(l) = &self.label {
            v["label"] = json!(l);
        }
        if !self.details.is_null() {
            v["details"] = self.details.clone();
        }
        v
    }
}

/// Rebuilds old content for `release_result_changed`: the body hash of
/// each feature of `part` that makes a body, rebuilt by this build from
/// `src`, the project as a release's official commit has it, its
/// [`Product::RESULT_FOLDERS`] read from Git once asked for. `content` is
/// that part's content hash, by which results may be cached.
pub trait Results {
    fn bodies(&mut self, src: &dyn Source, part: &Id, content: &str) -> Result<Rebuilt>;
}

/// What a release's content rebuilt to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rebuilt {
    /// Each result's hash, by its name: a feature's body, for ryucad.
    pub bodies: BTreeMap<String, String>,
    /// Each feature that failed, with why.
    pub failed: BTreeMap<String, String>,
}

/// A commit's files and, once one is asked for, those under the folders
/// `dirs`: imported files may be hundreds of megabytes, and a release
/// whose results are cached reads none.
struct AtCommit<'a> {
    files: &'a dyn Source,
    dirs: &'static [&'static str],
    repo: &'a gix::Repository,
    commit: &'a str,
    prefix: &'a str,
    more: std::cell::OnceCell<BTreeMap<String, Vec<u8>>>,
}

impl AtCommit<'_> {
    /// Where `path`'s files are.
    fn of(&self, path: &str) -> Result<&dyn Source> {
        let top = path.split('/').next().unwrap_or(path);
        if !self.dirs.contains(&top) {
            return Ok(self.files);
        }
        if self.more.get().is_none() {
            let read = crate::history::folders_at(self.repo, self.commit, self.prefix, self.dirs)?;
            let _ = self.more.set(read);
        }
        Ok(self.more.get().expect("just read"))
    }
}

impl Source for AtCommit<'_> {
    fn list(&self, dir: &str) -> Result<Vec<(String, ryu_doc::source::Kind)>> {
        self.of(dir)?.list(dir)
    }
    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.of(path)?.read(path)
    }
    fn root(&self) -> Option<std::path::PathBuf> {
        self.files.root()
    }
}

/// The repository a project is in, where it sits there (ending in `/`
/// unless at the root), and its release branch as read.
pub struct History<'a> {
    pub repo: &'a gix::Repository,
    pub prefix: &'a str,
    pub releases: &'a Releases,
}

/// Bytes equal once CRLF line endings are read as LF.
fn same_text(a: &[u8], b: &[u8]) -> bool {
    a == b || crate::record::lf(a) == crate::record::lf(b)
}

/// What a proposed release `r` doesn't say of `part` as it stands, and,
/// when the part itself hasn't changed, how the message goes on.
///
/// The record must hold by today's rule and by the rule of the build it
/// names ([`Product::judged`]), which judges it once it is official: one
/// that passed here by the first alone would fail on the release branch
/// for good, where no record changes (#2266).
pub(crate) fn proposal_changes<P: Product>(
    src: &dyn Source,
    part: &Id,
    r: &crate::record::Release,
    content: &str,
    config: &Config,
    working: &props::Properties,
) -> (Vec<String>, Option<String>) {
    let mut changes = r.changes(content, config, working);
    let judged = P::judged(src, part, r).map(|j| j.content);
    let holds = judged.is_ok_and(|c| c == r.content);
    let why = match (changes.as_slice(), holds) {
        ([], true) => return (changes, None),
        ([], false) => {
            changes.push("content".to_owned());
            "its content hash isn't what that version works out, which would judge it once it is official"
        }
        ([one], true) if one == "content" => {
            "this version works out content hashes by a newer rule"
        }
        _ => return (changes, None),
    };
    let b = &r.built_with;
    let why = format!(
        "it names {} {} as its build, and {why}: withdraw it (delete the record) and propose it again with this version",
        b.product.as_deref().unwrap_or("ryucad"),
        b.ryucad
    );
    (changes, Some(why))
}

/// [`run_for`] for ryucad.
#[cfg(feature = "cad")]
pub fn run(
    src: &dyn Source,
    history: Option<History<'_>>,
    results: Option<&mut dyn Results>,
) -> Result<Vec<Finding>> {
    run_for::<crate::cad::Cad>(src, history, results)
}

/// Runs every check on the project `src` of `P` holds. With no history, only
/// what the files alone show is checked (every record is then proposed);
/// with `results`, official releases are rebuilt too.
pub fn run_for<P: Product>(
    src: &dyn Source,
    history: Option<History<'_>>,
    mut results: Option<&mut dyn Results>,
) -> Result<Vec<Finding>> {
    let config = Config::read_in(src, P::NAME)?;
    let records = Records::read_in(src, P::NAME)?;
    let none = Releases::default();
    let releases = history.as_ref().map_or(&none, |h| h.releases);
    let identity = crate::product::identity::<P>(src);
    let project: Option<ProjectId> = identity.as_ref().and_then(|i| i.project.clone());
    // Records naming the ID a fork had are its upstream's history.
    let inherited = identity.and_then(|i| i.forked_from);
    let parts: Vec<Id> = crate::product::part_ids::<P>(src)?;
    let official = |e: &Entry| releases.official.get(&e.path);
    let mut out = Vec::new();
    for part in records.parts() {
        // Records that can't be read are doctor's; the rest are checked.
        let entries: Vec<(&Entry, &Record)> = records
            .of(&part)
            .filter_map(|e| Some((e, e.record.as_ref().ok()?)))
            .collect();
        for (e, r) in &entries {
            if let Some(p) = &project
                && r.project() != p
                && Some(r.project()) != inherited.as_ref()
            {
                out.push(
                    Finding::new(
                        "release_project_mismatch",
                        &part,
                        Some(&e.label),
                        format!(
                            "{} names project {}, but this project is {p}",
                            e.path,
                            r.project()
                        ),
                    )
                    .with("path", &e.path)
                    .with("project", r.project())
                    .with("expected", p),
                );
            }
        }
        out.extend(sequence(
            &config,
            &part,
            &P::first_label(src, &part, config.revisions),
            &entries,
        ));
        let ordered = state::ordered(config.revisions, &records, &part).ok();
        let releases_of: Vec<(&Entry, &crate::record::Release)> = entries
            .iter()
            .filter_map(|(e, r)| Some((*e, r.release()?)))
            .collect();
        // Proposed releases must still be the working part.
        let content = P::content(src, &part);
        let working = props::read_for::<P>(src, &part);
        for (e, r) in releases_of.iter().filter(|(e, _)| official(e).is_none()) {
            let (changes, why) = match (&content, &working) {
                (Ok(c), Ok(p)) => proposal_changes::<P>(src, &part, r, c, &config, p),
                _ => (vec!["content".to_owned()], None),
            };
            if !changes.is_empty() {
                out.push(
                    Finding::new(
                        "release_stale",
                        &part,
                        Some(&e.label),
                        match why {
                            Some(why) => format!("{} proposes {part} {}, but {why}", e.path, e.label),
                            None => format!(
                                "{} proposes {part} {} but the part has changed since ({}): propose it again",
                                e.path,
                                e.label,
                                changes.join(", ")
                            ),
                        },
                    )
                    .with("path", &e.path)
                    .with("changes", &changes),
                );
            }
        }
        // A part that's gone must have been made obsolete first.
        if !parts.contains(&part)
            && let Some(list) = &ordered
            && let Some((last, _)) = list
                .iter()
                .rev()
                .find(|(e, _)| e.kind == Kind::Release && official(e).is_some())
            && !list.iter().any(|(e, _)| {
                e.kind == Kind::Obsolete && e.label == last.label && official(e).is_some()
            })
        {
            out.push(
                Finding::new(
                    "release_part_deleted",
                    &part,
                    Some(&last.label),
                    format!(
                        "part {part} is deleted, but its revision {} isn't obsolete: make it obsolete (`{} release obsolete {part} {}`) or restore it",
                        last.label,
                        P::NAME,
                        last.label
                    ),
                )
                .with("path", &last.path),
            );
        }
        let Some(h) = &history else {
            continue;
        };
        for (e, _) in &entries {
            let Some(o) = official(e) else {
                continue;
            };
            if releases.modified.contains_key(&e.path) {
                continue;
            }
            let at_official = h
                .repo
                .find_object(o.blob)
                .map_err(crate::history::git_error)?;
            if !same_text(&at_official.data, &e.bytes) {
                out.push(
                    Finding::new(
                        "release_modified",
                        &part,
                        Some(&e.label),
                        format!(
                            "{} differs from the record official at {}: records never change once official",
                            e.path,
                            short(&o.commit)
                        ),
                    )
                    .with("path", &e.path)
                    .with("official", &o.commit),
                );
            }
        }
        for (e, r) in &releases_of {
            let Some(o) = official(e) else {
                continue;
            };
            // The record as it became official, not this file: what it says
            // of its build picks the rule it is judged by (#2266), so an
            // edited file can't pick another. (That it was edited is
            // `release_modified`, above.)
            let blob = h
                .repo
                .find_object(o.blob)
                .map_err(crate::history::git_error)?;
            let was = std::str::from_utf8(&blob.data)
                .ok()
                .and_then(|t| ryu_doc::canonical::parse(t).ok())
                .and_then(|v| Record::from_json_in(&v, Kind::Release, P::NAME).ok());
            let then = crate::history::files_for::<P>(h.repo, &o.commit, h.prefix)?;
            // The commit's files, in this project's folder (#2270).
            let root = src.root();
            let rooted = root
                .as_deref()
                .map(|root| ryu_doc::source::Rooted { root, files: &then });
            let then: &dyn Source = match &rooted {
                Some(r) => r,
                None => &then,
            };
            let content = match &was {
                // The oldest commit a shallow clone holds needn't be where
                // the record became official: an older rule isn't granted
                // on its word.
                Some(Record::Release(was)) if !o.shallow => {
                    P::judged(then, &part, was).map(|j| j.content)
                }
                _ => P::content(then, &part),
            };
            let changes = match (
                &was,
                &content,
                Config::read_in(then, P::NAME),
                props::read_for::<P>(then, &part),
            ) {
                (Some(Record::Release(was)), Ok(c), Ok(cfg), Ok(p)) => was.changes(c, &cfg, &p),
                _ => vec!["content".to_owned()],
            };
            if !changes.is_empty() {
                out.push(
                    Finding::new(
                        "release_hash_mismatch",
                        &part,
                        Some(&e.label),
                        format!(
                            "{} doesn't describe {part} as it was at {}, where it became official ({}){}",
                            e.path,
                            short(&o.commit),
                            changes.join(", "),
                            if o.shallow {
                                "; that is the oldest commit this shallow clone holds, so it may be no fault: fetch the whole history (`git fetch --unshallow`) and check again"
                            } else {
                                ""
                            }
                        ),
                    )
                    .with("path", &e.path)
                    .with("official", &o.commit)
                    .with("changes", &changes),
                );
            }
            if e.kind == Kind::Release
                && let crate::package::attest::Verdict::Invalid(c) =
                    crate::package::attest::of_release(h.repo, releases, h.prefix, &e.path, None)
            {
                let tag = releases.name(&crate::package::attest::tag_key(&part, &e.label));
                out.push(
                    Finding::new(
                        "release_package_invalid",
                        &part,
                        Some(&e.label),
                        format!("{tag}'s package attestation {}", c.text()),
                    )
                    .with("tag", &tag)
                    .with("clause", c.name())
                    .with("official", &o.commit),
                );
            }
            if let Some(a) = releases.approvals.get(&e.path) {
                out.extend(approval_finding(&part, e, &o.commit, a, releases, P::NAME));
            } else {
                match releases.tag(&part, &e.label, &o.commit) {
                    Tag::Ok => {}
                    Tag::Missing => {
                        let name = releases.name_of(&part, &e.label, Kind::Release);
                        if let Some(other) = crate::history::tag_clash(&releases.all_tags, &name) {
                            out.push(
                                Finding::new(
                                    "release_tag_clash",
                                    &part,
                                    Some(&e.label),
                                    format!(
                                        "{part} {} can't be tagged {name}: Git already holds {other}, and one tag can't be a folder of another (#844)",
                                        e.label
                                    ),
                                )
                                .with("tag", &name)
                                .with("clashes", &other)
                                .with("official", &o.commit),
                            );
                        } else {
                        out.push(
                        Finding::new(
                            "release_tag_missing",
                            &part,
                            Some(&e.label),
                            format!(
                                "{part} {} has no tag {}: `{} release sync` makes it",
                                e.label,
                                releases.name_of(&part, &e.label, Kind::Release),
                                P::NAME
                            ),
                        )
                        .with("tag", releases.name_of(&part, &e.label, Kind::Release))
                        .with("official", &o.commit),
                    );
                        }
                    }
                    Tag::Moved(to) => out.push(
                        Finding::new(
                            "release_tag_moved",
                            &part,
                            Some(&e.label),
                            format!(
                                "tag {} points away from {}, where {part} {} became official: `{} release sync` moves it back",
                                releases.name_of(&part, &e.label, Kind::Release),
                                short(&o.commit),
                                e.label,
                                P::NAME
                            ),
                        )
                        .with("tag", releases.name_of(&part, &e.label, Kind::Release))
                        .with("official", &o.commit)
                        .with("points_at", to),
                    ),
                }
            }
            if let (Some(res), Ok(c)) = (results.as_deref_mut(), &content) {
                let at = AtCommit {
                    files: then,
                    dirs: P::RESULT_FOLDERS,
                    repo: h.repo,
                    commit: &o.commit,
                    prefix: h.prefix,
                    more: std::cell::OnceCell::new(),
                };
                let Rebuilt { bodies, failed } = res.bodies(&at, &part, c)?;
                // A feature that fails is named with why, and never hides
                // one that rebuilt to another body.
                let differ: BTreeSet<&String> = bodies
                    .keys()
                    .chain(r.results.keys())
                    .filter(|f| !failed.contains_key(*f) && bodies.get(*f) != r.results.get(*f))
                    .collect();
                let changed = differ
                    .iter()
                    .map(|f| f.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                if !failed.is_empty() {
                    let names: BTreeSet<&String> = failed.keys().chain(differ).collect();
                    let beside = if changed.is_empty() {
                        String::new()
                    } else {
                        format!("; and rebuilds {changed} to other bodies")
                    };
                    out.push(
                        Finding::new(
                            "release_result_changed",
                            &part,
                            Some(&e.label),
                            format!(
                                "this build can't rebuild {part} {}, which {} did: {}{beside}",
                                e.label,
                                r.built_with.ryucad,
                                failed
                                    .values()
                                    .map(String::as_str)
                                    .collect::<Vec<_>>()
                                    .join("; ")
                            ),
                        )
                        .with("features", &names)
                        .with("failed", &failed)
                        .with("built_with", &r.built_with.ryucad),
                    );
                } else if !differ.is_empty() {
                    out.push(
                        Finding::new(
                            "release_result_changed",
                            &part,
                            Some(&e.label),
                            format!(
                                "this build rebuilds {part} {} to other bodies than {} did ({changed})",
                                e.label, r.built_with.ryucad,
                            ),
                        )
                        .with("features", &differ)
                        .with("built_with", &r.built_with.ryucad),
                    );
                }
            }
        }
        for (e, _) in entries.iter().filter(|(e, _)| e.kind == Kind::Obsolete) {
            if let (Some(o), Some(a)) = (official(e), releases.approvals.get(&e.path)) {
                out.extend(approval_finding(&part, e, &o.commit, a, releases, P::NAME));
            }
        }
    }
    if history.is_some() {
        for (path, m) in &releases.modified {
            let mut seg = path.split('/').skip(1);
            let (Some(part), Some(file)) = (seg.next(), seg.next()) else {
                continue;
            };
            let (Ok(part), Some((label, _))) =
                (Id::parse(part, "part"), crate::record::parse_name(file))
            else {
                continue;
            };
            let what = if m.deleted { "deleted" } else { "changed" };
            out.push(
                Finding::new(
                    "release_modified",
                    &part,
                    Some(&label),
                    format!(
                        "{path} was official at {} and {what} at {} on the release branch: records never change once official",
                        short(&m.official),
                        short(&m.at)
                    ),
                )
                .with("path", path)
                .with("official", &m.official)
                .with("at", &m.at)
                .with("deleted", m.deleted),
            );
        }
        // An official record the working files no longer hold: deleted
        // in the checkout, not (yet) on the branch (#1165).
        let held: BTreeSet<&str> = records.entries.iter().map(|e| e.path.as_str()).collect();
        for (path, o) in &releases.official {
            if held.contains(path.as_str()) || releases.modified.contains_key(path) {
                continue;
            }
            let Some((part, label, _)) = crate::history::record_at(path) else {
                continue;
            };
            out.push(
                Finding::new(
                    "release_modified",
                    &part,
                    Some(&label),
                    format!(
                        "{path} was official at {} and is deleted in the working files: records never change once official (`git checkout -- {path}` restores it)",
                        short(&o.commit)
                    ),
                )
                .with("path", path)
                .with("official", &o.commit)
                .with("deleted", true)
                .with("working", true),
            );
        }
        for key in releases.orphaned_tags() {
            let name = releases.name(key);
            let (part, label) = key.split_once('/').unwrap_or((key, ""));
            let Ok(part) = Id::parse(part, "part") else {
                continue;
            };
            out.push(
                Finding::new(
                    "release_tag_orphaned",
                    &part,
                    Some(label),
                    format!(
                        "tag {name} names no official release; delete it if it is wrong (`git tag -d {name}`)"
                    ),
                )
                .with("tag", &name),
            );
        }
    }
    Ok(out)
}

/// The first twelve digits of a commit, as people read them.
fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

/// What `git fetch` brings every ryupdm tag with.
pub const FETCH_TAGS: &str = "git fetch origin 'refs/tags/ryupdm/*:refs/tags/ryupdm/*'";

/// The finding for a record under approval rules, if any: its tag's
/// verdict, or `release_tag_moved` for a tag elsewhere.
fn approval_finding(
    part: &Id,
    e: &Entry,
    commit: &str,
    a: &Approval,
    releases: &Releases,
    product: &str,
) -> Option<Finding> {
    let tag = releases.name_of(part, &e.label, e.kind);
    let rules: Vec<Value> = a
        .rules
        .iter()
        .map(crate::approvals::Rule::to_json)
        .collect();
    let what = match e.kind {
        Kind::Release => format!("{part} {}", e.label),
        Kind::Obsolete => format!("{part} {} obsolete", e.label),
    };
    let f = match &a.verdict {
        None => Finding::new(
            "release_tag_moved",
            part,
            Some(&e.label),
            format!("tag {tag} points away from {}, where {what} became official", short(commit)),
        )
        .with("tag", &tag)
        .with("official", commit)
        .with("points_at", releases.tags.get(&crate::history::tag_key(part, &e.label, e.kind))),
        Some(Verdict::Approved { .. }) => return None,
        Some(Verdict::Unapproved { attestation, key }) => Finding::new(
            "release_unapproved",
            part,
            Some(&e.label),
            format!(
                "{what} became official at {} without the approvals its rules need ({}): the service attested it unapproved",
                short(commit),
                attestation.missing.iter().map(|m| format!("{} more of {}", m.needed, m.rule.from.join(", "))).collect::<Vec<_>>().join("; ")
            ),
        )
        .with("tag", &tag)
        .with("official", commit)
        .with("key", key)
        .with("approvers", attestation.approvals.iter().map(|x| &x.github.login).collect::<Vec<_>>())
        .with("missing", attestation.missing.iter().map(crate::approvals::Unmet::to_json).collect::<Vec<_>>()),
        Some(Verdict::Invalid(clause)) => {
            let hint = match clause {
                crate::attest::Clause::Lightweight => format!(
                    " (an older {product}'s `release sync` may have made it: delete it with `git tag -d {tag}` and fetch the service's with {FETCH_TAGS})"
                ),
                _ => String::new(),
            };
            Finding::new(
                "release_attestation_invalid",
                part,
                Some(&e.label),
                format!("the attestation on {tag} {}{hint}", clause.text()),
            )
            .with("tag", &tag)
            .with("official", commit)
            .with("clause", clause.name())
        }
        Some(Verdict::Missing) => Finding::new(
            "release_attestation_missing",
            part,
            Some(&e.label),
            format!(
                "{what} is under approval rules but has no tag {tag} here: fetch it ({FETCH_TAGS}), or the service hasn't tagged it yet"
            ),
        )
        .with("tag", &tag)
        .with("official", commit)
        .with("fetch", FETCH_TAGS),
        Some(Verdict::Revoked { key, revoked }) => Finding::new(
            "release_attestation_revoked",
            part,
            Some(&e.label),
            format!(
                "the attestation on {tag} is signed by key {key}, revoked on {revoked}: {what} stays official, but its approvals have no proof"
            ),
        )
        .with("tag", &tag)
        .with("official", commit)
        .with("key", key)
        .with("revoked", revoked),
        Some(Verdict::Unknown { key, format }) => Finding::new(
            "release_attestation_unknown",
            part,
            Some(&e.label),
            format!(
                "the attestation on {tag} is format {format}, newer than this {product} reads ({}): upgrade {product} to judge it",
                crate::attest::FORMAT
            ),
        )
        .with("tag", &tag)
        .with("official", commit)
        .with("key", key)
        .with("format", format),
    };
    Some(f.with("rules", rules).with("rules_at", &a.rules_at))
}

/// `release_sequence` for a part's readable records: releases follow one
/// another in the scheme, each superseding the one before, and an
/// obsolete record names a release. `first` is the label the part's
/// first release takes ([`Product::first_label`]).
pub(crate) fn sequence(
    config: &Config,
    part: &Id,
    first: &str,
    entries: &[(&Entry, &Record)],
) -> Vec<Finding> {
    let scheme = config.revisions;
    let mut out = Vec::new();
    let mut placed: Vec<(u64, &Entry, &Record)> = Vec::new();
    for (e, r) in entries {
        match label::index(scheme, &e.label) {
            Some(n) => placed.push((n, e, r)),
            None => out.push(
                Finding::new(
                    "release_sequence",
                    part,
                    Some(&e.label),
                    format!("{}: {} isn't a {} label", e.path, e.label, scheme.as_str()),
                )
                .with("path", &e.path),
            ),
        }
    }
    placed.sort_by_key(|(n, e, _)| (*n, e.kind));
    let mut previous: Option<&str> = None;
    for (_, e, r) in &placed {
        match r {
            Record::Release(rel) => {
                let want_label = match previous {
                    None => first.to_owned(),
                    Some(p) => label::next(scheme, p).expect("placed"),
                };
                let ok = rel.supersedes.as_deref() == previous && e.label == want_label;
                if !ok {
                    out.push(
                        Finding::new(
                            "release_sequence",
                            part,
                            Some(&e.label),
                            format!(
                                "{} supersedes {} but the release before it is {}, and comes after it as {want_label}",
                                e.path,
                                rel.supersedes.as_deref().unwrap_or("nothing"),
                                previous.unwrap_or("none")
                            ),
                        )
                        .with("path", &e.path)
                        .with("supersedes", &rel.supersedes)
                        .with("expected", json!({"supersedes": previous, "label": want_label})),
                    );
                }
                previous = Some(&e.label);
            }
            Record::Obsolete(_) => {
                let released = placed
                    .iter()
                    .any(|(_, x, y)| x.label == e.label && y.kind() == Kind::Release);
                if !released {
                    out.push(
                        Finding::new(
                            "release_sequence",
                            part,
                            Some(&e.label),
                            format!(
                                "{} makes {part} {} obsolete, but no record releases {}",
                                e.path, e.label, e.label
                            ),
                        )
                        .with("path", &e.path),
                    );
                }
            }
        }
    }
    out
}

/// The project's files as Git's index stages them, read on demand.
struct Staged<'a> {
    repo: &'a gix::Repository,
    files: BTreeMap<String, gix::ObjectId>,
    /// The project's folder in the work tree: its relative paths resolve
    /// there, not where the hook runs (#1410).
    root: Option<std::path::PathBuf>,
}

impl Source for Staged<'_> {
    fn list(&self, dir: &str) -> Result<Vec<(String, ryu_doc::source::Kind)>> {
        use ryu_doc::source::Kind as K;
        let prefix = if dir.is_empty() {
            String::new()
        } else {
            format!("{dir}/")
        };
        let mut out: Vec<(String, K)> = Vec::new();
        for path in self.files.range(prefix.clone()..).map(|(p, _)| p) {
            let Some(rest) = path.strip_prefix(&prefix) else {
                break;
            };
            let entry = match rest.split_once('/') {
                Some((name, _)) => (name.to_owned(), K::Dir),
                None => (rest.to_owned(), K::File),
            };
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
        out.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(out)
    }

    fn read(&self, path: &str) -> Result<Option<Vec<u8>>> {
        match self.files.get(path) {
            None => Ok(None),
            Some(id) => Ok(Some(
                self.repo
                    .find_object(*id)
                    .map_err(crate::history::git_error)?
                    .data
                    .clone(),
            )),
        }
    }

    fn root(&self) -> Option<std::path::PathBuf> {
        self.root.clone()
    }
}

/// [`staged_for`] for ryucad.
#[cfg(feature = "cad")]
pub fn staged(repo: &gix::Repository, prefix: &str) -> Result<Vec<Finding>> {
    staged_for::<crate::cad::Cad>(repo, prefix)
}

/// The commit guard: what a commit of Git's index would get wrong about
/// releases, for the project at `prefix`. It reads only the index, `HEAD`
/// and the release branch's tip, and rebuilds nothing:
///
/// - `release_stale`: a part staged with a proposed (not official)
///   release that no longer describes it, or a release staged that
///   doesn't describe its staged part;
/// - `release_sequence` and `release_project_mismatch` for records staged
///   new or changed;
/// - `release_modified`: an official record staged changed or deleted.
///
/// A commit that stages no record and no file of a part with records is
/// passed at once. Withdrawing a proposal (deleting its record) is fine.
pub fn staged_for<P: Product>(repo: &gix::Repository, prefix: &str) -> Result<Vec<Finding>> {
    use crate::RELEASES;
    use crate::history::git_error;
    let mut index = BTreeMap::new();
    if let Ok(file) = repo.open_index() {
        for e in file.entries() {
            if e.stage() != gix::index::entry::Stage::Unconflicted {
                continue;
            }
            let path = e.path(&file).to_string();
            if let Some(rel) = path.strip_prefix(prefix) {
                index.insert(rel.to_owned(), e.id);
            }
        }
    }
    let head: BTreeMap<String, gix::ObjectId> = match repo.head_commit() {
        Ok(c) => {
            let mut all = crate::history::records_at(repo, &c.id.to_string(), prefix)?;
            // Part files, to see which parts the commit touches.
            let tree = c.tree_id().map_err(git_error)?.detach();
            for dir in P::PART_FOLDERS {
                if let Some(t) = crate::history::entry(repo, tree, prefix, dir)? {
                    crate::history::blobs(repo, t, &format!("{dir}/"), &mut all)?;
                }
            }
            // Root files, so one left as it was isn't read as changed.
            for name in P::ROOT_FILES {
                if let Some(id) = crate::history::entry(repo, tree, prefix, name)? {
                    all.insert((*name).to_owned(), id);
                }
            }
            all
        }
        Err(_) => BTreeMap::new(),
    };
    let changed = |p: &String| index.get(p) != head.get(p);
    let paths: BTreeSet<&String> = index.keys().chain(head.keys()).collect();
    let mut records_changed: Vec<String> = Vec::new();
    let mut parts_touched: BTreeSet<Id> = Default::default();
    let mut touch_all = false;
    for p in paths {
        if !changed(p) {
            continue;
        }
        let mut seg = p.split('/');
        match (seg.next(), seg.next(), seg.next()) {
            (Some(RELEASES), Some(part), Some(file)) if seg.next().is_none() => {
                if let (Ok(id), Some(_)) =
                    (Id::parse(part, "part"), crate::record::parse_name(file))
                {
                    records_changed.push(p.clone());
                    parts_touched.insert(id);
                }
            }
            _ => {
                if let Some(id) = P::part_of(p) {
                    parts_touched.insert(id);
                }
                // Both: a ryueda library component is a part in a library
                // project and placed by designs in a design project.
                if P::shared(p) {
                    touch_all = true;
                }
            }
        }
    }
    let root = repo.workdir().map(|w| {
        prefix
            .split('/')
            .filter(|s| !s.is_empty())
            .fold(w.to_path_buf(), |p, s| p.join(s))
    });
    let src = Staged {
        repo,
        files: index,
        root,
    };
    let records = Records::read_in(&src, P::NAME)?;
    if touch_all {
        parts_touched.extend(records.parts());
    }
    let has_records = |p: &Id| records.of(p).next().is_some();
    if records_changed.is_empty() && !parts_touched.iter().any(has_records) {
        return Ok(Vec::new());
    }
    let config = Config::read_in(&src, P::NAME)?;
    let official: BTreeMap<String, gix::ObjectId> =
        match crate::history::branch(repo, &config.release_branch)? {
            Some(b) => crate::history::records_at(repo, &b.tip, prefix)?,
            None => BTreeMap::new(),
        };
    let identity = crate::product::identity::<P>(&src);
    let project = identity.as_ref().and_then(|i| i.project.clone());
    let inherited = identity.and_then(|i| i.forked_from);
    let mut out = Vec::new();
    for path in &records_changed {
        let Some(blob) = official.get(path) else {
            continue;
        };
        if src.files.get(path) == Some(blob) {
            continue;
        }
        let (part, label) = path_part_label(path);
        let what = if src.files.contains_key(path) {
            "changes"
        } else {
            "deletes"
        };
        out.push(
            Finding::new(
                "release_modified",
                &part,
                Some(&label),
                format!(
                    "this commit {what} {path}, which is official: records never change once official"
                ),
            )
            .with("path", path),
        );
    }
    for part in &parts_touched {
        let entries: Vec<(&Entry, &Record)> = records
            .of(part)
            .filter_map(|e| Some((e, e.record.as_ref().ok()?)))
            .collect();
        let mine = |e: &Entry| records_changed.contains(&e.path);
        for (e, r) in &entries {
            if mine(e)
                && let Some(p) = &project
                && r.project() != p
                && Some(r.project()) != inherited.as_ref()
            {
                out.push(
                    Finding::new(
                        "release_project_mismatch",
                        part,
                        Some(&e.label),
                        format!(
                            "{} names project {}, but this project is {p}",
                            e.path,
                            r.project()
                        ),
                    )
                    .with("path", &e.path),
                );
            }
        }
        out.extend(
            sequence(
                &config,
                part,
                &P::first_label(&src, part, config.revisions),
                &entries,
            )
            .into_iter()
            .filter(|f| {
                f.details["path"]
                    .as_str()
                    .is_some_and(|p| records_changed.iter().any(|c| c == p))
            }),
        );
        let content = P::content(&src, part);
        let working = props::read_for::<P>(&src, part);
        for (e, r) in &entries {
            let Some(rel) = r.release() else {
                continue;
            };
            if official.contains_key(&e.path) {
                continue;
            }
            let (changes, why) = match (&content, &working) {
                (Ok(c), Ok(p)) => proposal_changes::<P>(&src, part, rel, c, &config, p),
                _ => (vec!["content".to_owned()], None),
            };
            if !changes.is_empty() {
                out.push(
                    Finding::new(
                        "release_stale",
                        part,
                        Some(&e.label),
                        match why {
                            Some(why) => format!("{} proposes {part} {}, but {why}", e.path, e.label),
                            None => format!(
                                "{} proposes {part} {} but the part being committed differs ({}): withdraw the proposal (delete it) and propose again, or undo the change",
                                e.path,
                                e.label,
                                changes.join(", ")
                            ),
                        },
                    )
                    .with("path", &e.path)
                    .with("changes", &changes),
                );
            }
        }
    }
    Ok(out)
}

/// The part and label a record's path names.
fn path_part_label(path: &str) -> (Id, String) {
    let mut seg = path.split('/').skip(1);
    let part = Id::parse(seg.next().unwrap_or_default(), "part").expect("a record's path");
    let (label, _) =
        crate::record::parse_name(seg.next().unwrap_or_default()).expect("a record's name");
    (part, label)
}

// ryucad's tests: they read ryucad's projects (`cad`); the core's own
// are in `crate::testing`, over a toy product.
#[cfg(all(test, feature = "cad"))]
mod tests {
    use super::*;
    use crate::history::tests::{commit, git, put};
    use crate::state::tests::{add, obsolete, project, release_now};
    use ryu_doc::source::Folder;
    use std::path::Path;

    fn codes(found: &[Finding]) -> Vec<(&'static str, String)> {
        found
            .iter()
            .map(|f| (f.code, f.label.clone().unwrap_or_default()))
            .collect()
    }

    fn write(dir: &Path, files: &BTreeMap<String, Vec<u8>>) {
        for (p, b) in files {
            put(dir, p, std::str::from_utf8(b).unwrap());
        }
    }

    /// The checks on the project in `dir`, with its history.
    fn checked(dir: &Path) -> Vec<Finding> {
        let repo = gix::open(dir).unwrap();
        let src = Folder(dir);
        let releases = Releases::read(&repo, "", &Config::read(&src).unwrap()).unwrap();
        let h = History {
            repo: &repo,
            prefix: "",
            releases: &releases,
        };
        run(&src, Some(h), None).unwrap()
    }

    #[test]
    fn the_files_alone_show_stale_proposals_and_broken_sequences() {
        let mut f = project();
        let r = release_now(&f, "A", None);
        add(&mut f, &r);
        assert!(run(&f, None, None).unwrap().is_empty());
        // The part changes after it was proposed.
        f.insert("parts/p/features/a.json".into(), b"{\"x\": 2}".to_vec());
        let found = run(&f, None, None).unwrap();
        assert_eq!(codes(&found), [("release_stale", "A".into())]);
        assert_eq!(found[0].details["changes"], json!(["content"]));
        let v = found[0].to_json();
        assert_eq!(
            (&v["source"], &v["severity"], &v["part"]),
            (&json!("release"), &json!("error"), &json!("p"))
        );
        // C supersedes A, skipping B; D is obsolete with no release; 1
        // isn't a letter; another project's record.
        let mut f = project();
        let r = release_now(&f, "A", None);
        add(&mut f, &r);
        let c = release_now(&f, "C", Some("A"));
        add(&mut f, &c);
        add(&mut f, &obsolete("D"));
        let mut one = release_now(&f, "B", Some("A"));
        if let Record::Release(x) = &mut one {
            x.label = "1".into();
            x.project = ProjectId::parse("ffffffffffffffffffffffffffffffff").unwrap();
        }
        add(&mut f, &one);
        let found = run(&f, None, None).unwrap();
        assert_eq!(
            codes(&found),
            [
                ("release_project_mismatch", "1".into()),
                ("release_sequence", "1".into()),
                ("release_sequence", "C".into()),
                ("release_sequence", "D".into()),
            ]
        );
        assert_eq!(
            found[2].details["expected"],
            json!({"supersedes": "A", "label": "B"})
        );
    }

    #[test]
    fn official_releases_are_checked_against_history_and_tags() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        write(d, &f);
        let official = commit(d, "release A");
        assert_eq!(codes(&checked(d)), [("release_tag_missing", "A".into())]);
        // #844: another project's tag where this one's would be a folder.
        git(d, &["tag", "ryupdm/p", &official]);
        let found = checked(d);
        assert_eq!(codes(&found), [("release_tag_clash", "A".into())]);
        assert_eq!(found[0].details["clashes"], "ryupdm/p");
        git(d, &["tag", "-d", "ryupdm/p"]);
        git(d, &["tag", "ryupdm/p/A", &official]);
        assert!(checked(d).is_empty());
        // Moved, and one no release accounts for.
        let later = commit(d, "later");
        git(d, &["tag", "-f", "ryupdm/p/A", &later]);
        git(d, &["tag", "ryupdm/p/B", &later]);
        let found = checked(d);
        assert_eq!(
            codes(&found),
            [
                ("release_tag_moved", "A".into()),
                ("release_tag_orphaned", "B".into())
            ]
        );
        assert_eq!(found[0].details["points_at"], later);
        git(d, &["tag", "-d", "ryupdm/p/B"]);
        git(d, &["tag", "-f", "ryupdm/p/A", &official]);
        // A record edited in the checkout, then on the branch.
        let path = a.path();
        let text = std::fs::read_to_string(d.join(&path)).unwrap();
        put(d, &path, &text.replace("agent", "someone"));
        assert_eq!(codes(&checked(d)), [("release_modified", "A".into())]);
        commit(d, "edit A");
        let found = checked(d);
        assert_eq!(codes(&found), [("release_modified", "A".into())]);
        assert_eq!(found[0].details["deleted"], false);
        assert_eq!(found[0].details["official"], official);
    }

    #[test]
    fn an_official_record_gone_from_the_checkout_is_modified() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        write(d, &f);
        let official = commit(d, "release A");
        git(d, &["tag", "ryupdm/p/A", &official]);
        assert!(checked(d).is_empty());
        // Deleted in the checkout, not on the branch (#1165).
        std::fs::remove_file(d.join(a.path())).unwrap();
        let found = checked(d);
        assert_eq!(codes(&found), [("release_modified", "A".into())]);
        assert_eq!(
            (
                found[0].details["deleted"].clone(),
                found[0].details["working"].clone(),
                found[0].details["official"].clone()
            ),
            (json!(true), json!(true), json!(official))
        );
        assert!(
            found[0].message.contains("git checkout"),
            "{}",
            found[0].message
        );
    }

    #[test]
    fn a_record_that_never_described_its_part() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        // The part changes in the commit that makes the record official.
        f.insert("parts/p/features/a.json".into(), b"{\"x\": 3}".to_vec());
        write(d, &f);
        let at = commit(d, "release A, edited");
        git(d, &["tag", "ryupdm/p/A", &at]);
        let found = checked(d);
        assert_eq!(codes(&found), [("release_hash_mismatch", "A".into())]);
        assert_eq!(found[0].details["changes"], json!(["content"]));
    }

    #[test]
    fn a_deleted_part_must_be_obsolete_first() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        write(d, &f);
        let at = commit(d, "release A");
        git(d, &["tag", "ryupdm/p/A", &at]);
        std::fs::remove_dir_all(d.join("parts/p")).unwrap();
        commit(d, "delete p");
        assert_eq!(codes(&checked(d)), [("release_part_deleted", "A".into())]);
        // Proposed obsolete isn't enough; official is.
        let o = obsolete("A");
        let mut f = BTreeMap::new();
        add(&mut f, &o);
        write(d, &f);
        assert_eq!(codes(&checked(d)), [("release_part_deleted", "A".into())]);
        commit(d, "obsolete A");
        assert!(checked(d).is_empty());
    }

    struct Fixed(BTreeMap<String, String>, usize);

    impl Results for Fixed {
        fn bodies(&mut self, _: &dyn Source, _: &Id, content: &str) -> Result<Rebuilt> {
            assert_eq!(content.len(), 64);
            self.1 += 1;
            Ok(Rebuilt {
                bodies: self.0.clone(),
                ..Rebuilt::default()
            })
        }
    }

    #[test]
    fn rebuilt_results_are_compared_on_request() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        write(d, &f);
        let at = commit(d, "release A");
        git(d, &["tag", "ryupdm/p/A", &at]);
        let repo = gix::open(d).unwrap();
        let src = Folder(d);
        let releases = Releases::read(&repo, "", &Config::default()).unwrap();
        let mut same = Fixed(BTreeMap::new(), 0);
        let h = || History {
            repo: &repo,
            prefix: "",
            releases: &releases,
        };
        assert!(run(&src, Some(h()), Some(&mut same)).unwrap().is_empty());
        assert_eq!(same.1, 1);
        let mut other = Fixed([("a".to_owned(), "h".repeat(64))].into(), 0);
        let found = run(&src, Some(h()), Some(&mut other)).unwrap();
        assert_eq!(codes(&found), [("release_result_changed", "A".into())]);
        assert_eq!(found[0].severity(), "warning");
        assert_eq!(found[0].details["features"], json!(["a"]));
        // A feature that fails says so, with why.
        struct Fails;
        impl Results for Fails {
            fn bodies(&mut self, _: &dyn Source, _: &Id, _: &str) -> Result<Rebuilt> {
                Ok(Rebuilt {
                    failed: [("a".to_owned(), "its file is missing".to_owned())].into(),
                    ..Rebuilt::default()
                })
            }
        }
        let found = run(&src, Some(h()), Some(&mut Fails)).unwrap();
        assert_eq!(codes(&found), [("release_result_changed", "A".into())]);
        assert_eq!(
            found[0].details["failed"],
            json!({"a": "its file is missing"})
        );
        assert!(found[0].message.contains("its file is missing"));
        assert_eq!(found[0].details["features"], json!(["a"]));
        // One that changed beside it is named too, not only once the
        // failure is mended.
        struct Both;
        impl Results for Both {
            fn bodies(&mut self, _: &dyn Source, _: &Id, _: &str) -> Result<Rebuilt> {
                Ok(Rebuilt {
                    failed: [("a".to_owned(), "its file is missing".to_owned())].into(),
                    bodies: [("b".to_owned(), "h".repeat(64))].into(),
                })
            }
        }
        let found = run(&src, Some(h()), Some(&mut Both)).unwrap();
        assert_eq!(codes(&found), [("release_result_changed", "A".into())]);
        assert_eq!(found[0].details["features"], json!(["a", "b"]));
        assert_eq!(
            found[0].details["failed"],
            json!({"a": "its file is missing"})
        );
        assert!(
            found[0]
                .message
                .ends_with("; and rebuilds b to other bodies"),
            "{}",
            found[0].message
        );
    }

    /// Stages everything in `dir` and runs the guard.
    fn guard(dir: &Path) -> Vec<(&'static str, String)> {
        git(dir, &["add", "-A"]);
        let repo = gix::open(dir).unwrap();
        codes(&staged(&repo, "").unwrap())
    }

    #[test]
    fn the_guard_passes_a_proposal_and_refuses_a_stale_one() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        write(d, &f);
        commit(d, "a part");
        git(d, &["switch", "-q", "-c", "work"]);
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        write(d, &f);
        assert!(guard(d).is_empty());
        commit(d, "propose A");
        // Nothing about releases staged: passed at once.
        put(d, "notes.txt", "x");
        assert!(guard(d).is_empty());
        // Editing the proposed part is refused...
        put(d, "parts/p/features/a.json", "{\"x\": 2}");
        assert_eq!(guard(d), [("release_stale", "A".into())]);
        // ...until the proposal is withdrawn.
        std::fs::remove_file(d.join(a.path())).unwrap();
        assert!(guard(d).is_empty());
    }

    #[test]
    fn the_guard_keeps_official_records_as_they_are() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        write(d, &f);
        commit(d, "release A on main");
        // The part may move on: it is work towards B.
        put(d, "parts/p/features/a.json", "{\"x\": 2}");
        assert!(guard(d).is_empty());
        git(d, &["checkout", "-q", "--", "."]);
        git(d, &["reset", "-q"]);
        let path = a.path();
        let text = std::fs::read_to_string(d.join(&path)).unwrap();
        put(d, &path, &text.replace("agent", "someone"));
        assert_eq!(guard(d), [("release_modified", "A".into())]);
        git(d, &["reset", "-q", "--hard"]);
        std::fs::remove_file(d.join(&path)).unwrap();
        let repo = gix::open(d).unwrap();
        git(d, &["add", "-A"]);
        let found = staged(&repo, "").unwrap();
        assert_eq!(codes(&found), [("release_modified", "A".into())]);
        assert!(found[0].message.contains("deletes"));
    }

    #[test]
    fn the_guard_checks_what_new_records_say() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        write(d, &f);
        commit(d, "a part");
        let mut b = release_now(&f, "B", Some("A"));
        if let Record::Release(x) = &mut b {
            x.project = ProjectId::parse("ffffffffffffffffffffffffffffffff").unwrap();
        }
        add(&mut f, &b);
        write(d, &f);
        assert_eq!(
            guard(d),
            [
                ("release_project_mismatch", "B".into()),
                ("release_sequence", "B".into())
            ]
        );
    }

    #[test]
    fn the_guard_reads_a_project_below_the_root() {
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let mut f = project();
        let a = release_now(&f, "A", None);
        add(&mut f, &a);
        f.insert("parts/p/features/a.json".into(), b"{\"x\": 5}".to_vec());
        for (p, b) in &f {
            put(d, &format!("cad/{p}"), std::str::from_utf8(b).unwrap());
        }
        git(d, &["add", "-A"]);
        let repo = gix::open(d).unwrap();
        assert_eq!(
            codes(&staged(&repo, "cad/").unwrap()),
            [("release_stale", "A".into())]
        );
        assert!(staged(&repo, "").unwrap().is_empty());
    }

    #[test]
    fn records_under_rules_are_found_unapproved_invalid_or_missing() {
        use crate::attest::{self, Outcome, TEST_SEED};
        use crate::history::tests::{attestation, tag};
        use crate::record::Kind;
        let dir = crate::history::tests::repo();
        let d = dir.path();
        let public = attest::public_key(&TEST_SEED);
        let rules = serde_json::json!({
            "approvals": {"keys": {attest::test_key_id(): attest::hex(&public)},
                          "rules": [{"count": 1, "from": ["alice", "bob"], "parts": ["*"]}]},
            "format": 2, "kind": "ryupdm.config"});
        crate::history::tests::put(d, "ryupdm.json", &ryu_doc::canonical::to_string(&rules));
        crate::history::tests::commit(d, "rules");
        let text = |l: &str| crate::history::tests::record_text("p", l, Kind::Release);
        crate::history::tests::put(d, "releases/p/A.json", &text("A"));
        let a = crate::history::tests::commit(d, "release A");
        let codes = |d: &std::path::Path| -> Vec<(&'static str, Option<String>, Value, String)> {
            let repo = gix::open(d).unwrap();
            let releases = Releases::read(&repo, "", &Config::read(&Folder(d)).unwrap()).unwrap();
            let h = History {
                repo: &repo,
                prefix: "",
                releases: &releases,
            };
            run(&Folder(d), Some(h), None)
                .unwrap()
                .into_iter()
                .filter(|f| {
                    f.code.contains("attestation")
                        || f.code == "release_unapproved"
                        || f.code.starts_with("release_tag")
                })
                .map(|f| (f.code, f.label, f.details, f.message))
                .collect()
        };
        // No tag: missing, a warning with the fetch.
        let found = codes(d);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "release_attestation_missing");
        assert!(
            found[0].2["fetch"]
                .as_str()
                .unwrap()
                .contains("refs/tags/ryupdm/*")
        );
        // Unapproved: an error naming what was missing.
        let mut at = attestation(d, "p", "A", Kind::Release, text("A").as_bytes(), &a);
        at.outcome = Outcome::Unapproved;
        at.approvals.clear();
        at.missing = vec![crate::approvals::Unmet {
            rule: at.rules[0].clone(),
            needed: 1,
        }];
        tag(d, "ryupdm/p/A", &a, &attest::sign(&at, &TEST_SEED));
        let found = codes(d);
        assert_eq!(found[0].0, "release_unapproved");
        assert_eq!(found[0].2["missing"][0]["needed"], 1);
        // Invalid: signed by a key nobody trusts.
        git(d, &["tag", "-d", "ryupdm/p/A"]);
        let at = attestation(d, "p", "A", Kind::Release, text("A").as_bytes(), &a);
        tag(d, "ryupdm/p/A", &a, &attest::sign(&at, &[8; 32]));
        let found = codes(d);
        assert_eq!(
            (found[0].0, found[0].2["clause"].as_str()),
            ("release_attestation_invalid", Some("unknown_key"))
        );
        // Lightweight, as an older ryucad's sync made: the hint says how to replace it.
        git(d, &["tag", "-d", "ryupdm/p/A"]);
        git(d, &["tag", "ryupdm/p/A", &a]);
        let found = codes(d);
        assert_eq!(found[0].2["clause"], "lightweight");
        assert!(found[0].3.contains("release sync"), "{}", found[0].3);
        // Approved: nothing at all, and no release_tag_missing either.
        git(d, &["tag", "-d", "ryupdm/p/A"]);
        tag(d, "ryupdm/p/A", &a, &attest::sign(&at, &TEST_SEED));
        assert_eq!(codes(d), vec![]);
        // An obsolete record under rules needs its own tag.
        crate::history::tests::put(
            d,
            "releases/p/A.obsolete.json",
            &crate::history::tests::record_text("p", "A", Kind::Obsolete),
        );
        let o = crate::history::tests::commit(d, "obsolete A");
        let found = codes(d);
        assert_eq!(
            (found[0].0, found[0].1.as_deref()),
            ("release_attestation_missing", Some("A"))
        );
        assert_eq!(found[0].2["tag"], "ryupdm/p/A.obsolete");
        let bytes = std::fs::read(d.join("releases/p/A.obsolete.json")).unwrap();
        let at = attestation(d, "p", "A", Kind::Obsolete, &bytes, &o);
        tag(d, "ryupdm/p/A.obsolete", &o, &attest::sign(&at, &TEST_SEED));
        assert_eq!(codes(d), vec![]);
    }
}
