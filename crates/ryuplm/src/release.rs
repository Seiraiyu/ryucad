//! Releases of items (design 734): ryupdm's records, states, tags and
//! checks, as ryueda's `pdm::release` drives them, for a product whose
//! parts have no results.

use crate::Plm;
use crate::catalogue::NAME;
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::session::Session;
use crate::write::{Writes, commit};
use ryu_session::fresh::Files;
use ryupdm::config::Config;
use ryupdm::history::Releases;
use ryupdm::product::Product;
use ryupdm::record::{BuiltWith, Record, Records, Release};
use serde_json::{Value, json};

type Repo = ryu_git::Repo<Plm>;

/// The repository and the release branch as read, kept in the session
/// while the refs don't move; `not_a_git_repo` outside one.
pub fn history(session: &mut Session) -> Result<(Repo, Releases)> {
    let repo: Repo = ryu_git::repo::repo(session.root())?;
    let config = Config::read_in(&session.snapshot(), NAME)?;
    let key = ryupdm::release::refs_key(repo.gix(), &config)?;
    if let Some((k, r)) = &session.pdm
        && *k == key
    {
        return Ok((repo, r.clone()));
    }
    let releases = Releases::read_in(repo.gix(), repo.prefix(), &config, NAME)?;
    session.pdm = Some((key, releases.clone()));
    Ok((repo, releases))
}

/// [`history`] of the catalogue at `root` whose files are `files`, read
/// once with no session to cache it in (where-used's other checkouts,
/// #1044).
pub fn history_in(root: &std::path::Path, files: &Files) -> Result<(Repo, Releases)> {
    let repo: Repo = ryu_git::repo::repo(root)?;
    let config = Config::read_in(files, NAME)?;
    let releases = Releases::read_in(repo.gix(), repo.prefix(), &config, NAME)?;
    Ok((repo, releases))
}

/// The commit `rev` names (#1081). A Git revision, as ryupdm reads one
/// (`rev_not_found`), or a release: `label:<L>` is `item`'s release L,
/// and `label:<item>/<L>` names the item (ID or number; the label is
/// after the last `/`), at the commit where its record became official.
/// `label_not_official` while only the working files hold the record,
/// `label_not_found` otherwise, and `usage` for `label:<L>` where the
/// command names no item. ryueda's `pdm::bom::commit_of` is the same rule.
pub fn commit_of(session: &mut Session, rev: &str, item: Option<&str>) -> Result<String> {
    let Some(rest) = rev.strip_prefix("label:") else {
        let (repo, _) = history(session)?;
        return crate::reps::commit_hex(repo.gix(), rev);
    };
    let (named, label) = match rest.rsplit_once('/') {
        Some((i, l)) => (Some(i), l),
        None => (item, rest),
    };
    let Some(named) = named else {
        return Err(Error::new(
            Code::Usage,
            format!("{rev} is an item's release, and this command names no item: write label:<item>/{rest}"),
        )
        .with("param", "rev")
        .with("rev", rev));
    };
    let id = crate::load::or_missing(session.catalogue().find_part(named), |e| {
        Id::parse(named, "item").map_err(|_| e)
    })?;
    let path = ryupdm::record::path(&id, label, ryupdm::record::Kind::Release);
    let (_, releases) = history(session)?;
    if let Some(o) = releases.official.get(&path) {
        return Ok(o.commit.clone());
    }
    let code = if session.files().contains_key(&path) {
        Code::LabelNotOfficial
    } else {
        Code::LabelNotFound
    };
    let kind = kind_of(session, &id);
    Err(
        Error::new(code, format!("{kind} {id} has no official release {label}"))
            .with(kind, &id)
            .with("label", label)
            .with("rev", rev),
    )
}

/// What makes each of `ids`' BOMs incomplete ([`crate::bom::incomplete`]),
/// at the working files. Representations are looked for only when one of
/// them has links.
fn incomplete(
    session: &Session,
    ids: &[Id],
) -> std::collections::BTreeMap<Id, Vec<crate::fault::Fault>> {
    let cat = session.catalogue();
    let linking: Vec<&Id> = ids
        .iter()
        .filter(|id| cat.items.get(*id).is_some_and(|i| !i.links.is_empty()))
        .collect();
    if linking.is_empty() {
        return Default::default();
    }
    let linked = crate::links::linked(cat);
    let mut reps = crate::bom::disk(session, &[]);
    linking
        .into_iter()
        .map(|id| {
            let (_, mut f) = crate::bom::of(cat, &linked, id, &mut reps, &crate::reps::At::Working);
            f.retain(crate::bom::incomplete);
            (id.clone(), f)
        })
        .filter(|(_, f)| !f.is_empty())
        .collect()
}

/// The release branch, or nothing official outside a repository.
pub fn releases_or_none(session: &mut Session) -> Releases {
    history(session).map(|(_, r)| r).unwrap_or_default()
}

/// `release_branch_missing` (#1167): ryupdm's, shared with ryueda (#1473).
fn branch_finding(session: &Session, repo: &Repo, releases: &Releases) -> Option<Value> {
    ryupdm::release::branch_finding(
        &session.snapshot(),
        NAME,
        "ryuplm settings edit",
        repo,
        releases,
    )
}

/// `item` or `document`: what `id` is in the catalogue now.
fn kind_of(session: &Session, id: &Id) -> &'static str {
    if session.catalogue().documents.contains_key(id) {
        "document"
    } else {
        "item"
    }
}

fn check_expected(session: &Session, expected: Option<&str>) -> Result<()> {
    match expected {
        Some(e) if e != session.revision() => Err(Error::new(
            Code::Conflict,
            "the catalogue changed; read it again and retry",
        )
        .with("expected", e)
        .with("actual", session.revision())),
        _ => Ok(()),
    }
}

/// Every reason `id` can't be released: its error faults, then each
/// required property an item lacks, then each of an item's documents with
/// no release of its current content that isn't in `proposing`, the
/// documents of the same proposal already found ready (design 937).
pub fn problems(
    session: &Session,
    config: &Config,
    id: &Id,
    proposing: &[Id],
    rolled: Option<&crate::rollup::Rollup>,
) -> Vec<Value> {
    let files = session.snapshot();
    let mut out: Vec<Value> = crate::judge::all(&files, session.catalogue(), &Default::default())
        .into_iter()
        .filter(|f| {
            f.is_error()
                && (f.error.details["item"] == json!(id)
                    || (f.error.details["document"] == json!(id)
                        && f.error.details.get("item").is_none()))
        })
        .map(|f| f.to_json())
        .collect();
    let Some(item) = session.catalogue().items.get(id) else {
        return out; // a document: its own faults only
    };
    // As ryueda writes a missing property: `property_invalid`, `missing`.
    for name in crate::judge::missing(session.catalogue(), config, id) {
        let message = if name == "amount" {
            let unit = item.unit.as_deref().unwrap_or("each");
            format!(
                "item {id}: amount is required to release an item counted in {unit}: how much of it one use takes, a string such as `ryuplm item edit {id} --property \"amount=600 mm\"`"
            )
        } else {
            format!("item {id}: {name} is required to release")
        };
        let mut v = json!(
            Error::new(Code::PropertyInvalid, message)
                .with("item", id)
                .with("property", &name)
                .with("missing", true)
        );
        v["severity"] = json!("error");
        out.push(v);
    }
    // Under a required regulation, an item in scope needs a known status
    // (design 1028); not_compliant may release.
    if let Some(r) = rolled {
        for (i, k) in r.regulations.iter().enumerate() {
            let required = session
                .catalogue()
                .manifest
                .compliance
                .regulations
                .get(k)
                .is_some_and(|x| x.required);
            let s = r.standing(id, i);
            if required && s.effective == crate::compliance::Status::Unknown {
                let mut v = json!(crate::rollup::undeclared(id, k, s));
                v["severity"] = json!("error");
                out.push(v);
            }
        }
    }
    // An item is never released against a draft document (design 937):
    // each of its own documents needs a release record of its current
    // content, official or proposed, or to be proposed with it.
    let own = &session.catalogue().manifest.project;
    let records = Records::read_in(&files, NAME).unwrap_or_default();
    for (i, r) in item.documents.iter().enumerate() {
        let d = &r.document;
        if !r.is_in(own) || !session.catalogue().documents.contains_key(d) || proposing.contains(d)
        {
            continue;
        }
        let Ok(content) = <Plm as Product>::content(&files, d) else {
            continue;
        };
        let released = records.entries.iter().any(|e| {
            e.record
                .as_ref()
                .ok()
                .and_then(|x| x.release())
                .is_some_and(|x| x.part == *d && x.content == content)
        });
        if !released {
            let mut v = json!(
                Error::new(
                    Code::DocumentUnreleased,
                    format!(
                        "item {id}: document {d} has no release of its current content; release it with the item, or first"
                    ),
                )
                .with("item", id)
                .with("document", d)
                .with("pointer", format!("/documents/{i}"))
            );
            v["severity"] = json!("error");
            out.push(v);
        }
    }
    out
}

fn not_ready(id: &Id, problems: Vec<Value>) -> Error {
    let text: Vec<&str> = problems
        .iter()
        .filter_map(|p| p["message"].as_str())
        .collect();
    Error::new(
        Code::ReleaseNotReady,
        format!("{id} can't be released as it is: {}", text.join("; ")),
    )
    .with("item", id)
    .with("problems", &problems)
}

#[allow(clippy::too_many_arguments)]
pub fn propose(
    session: &mut Session,
    items: &[String],
    all: bool,
    dry_run: bool,
    note: Option<String>,
    me: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    check_expected(session, expected)?;
    let (repo, releases) = history(session)?;
    ryupdm::history::check_folder(repo.prefix())?;
    let mut ids: Vec<Id> = items
        .iter()
        .map(|s| session.catalogue().find_part(s))
        .collect::<Result<_>>()?;
    let files = session.snapshot();
    if all {
        for (id, s) in ryupdm::state::derive_all_for::<Plm>(&files, &releases) {
            if matches!(s.status.name(), "in_work" | "modified") && session.catalogue().holds(&id) {
                ids.push(id);
            }
        }
    }
    ids.sort();
    ids.dedup();
    if ids.is_empty() && !all {
        return Err(Error::new(
            Code::Usage,
            "name an item or document to release, or pass --all",
        ));
    }
    let alone = ids.len() == 1 && !all;
    let config = Config::read_in(&files, NAME)?;
    let records = Records::read_in(&files, NAME)?;
    let (mut ready, mut refused) = (Vec::new(), Vec::new());
    // Documents first, then items: an item proposed beside one of its
    // documents is exempt from `document_unreleased` only when that
    // document is itself ready, never when it is refused (design 937).
    let (docs, items): (Vec<&Id>, Vec<&Id>) = ids
        .iter()
        .partition(|id| session.catalogue().documents.contains_key(*id));
    let mut ready_docs: Vec<Id> = Vec::new();
    let rolled = session
        .catalogue()
        .manifest
        .compliance
        .regulations
        .values()
        .any(|r| r.required)
        .then(|| {
            let others = crate::numbers::others(session.root(), &crate::check::elsewhere(&[]));
            let world = crate::rollup::World::load(session.catalogue(), &others);
            crate::rollup::of(
                &world,
                &mut crate::bom::disk(session, &[]),
                &crate::reps::At::Working,
            )
        });
    // A BOM short of what a file it can't read places isn't released
    // (#2550). A link that can't be read at all may only be of a project
    // that isn't here, and nothing mends copies that can't be counted
    // here: both are said beside the proposal, not refused.
    let short = incomplete(session, &ids);
    let told = |id: &Id, v: &mut Value| {
        if let Some(f) = short.get(id) {
            v["findings"] = crate::fault::list(f);
        }
    };
    for id in docs.into_iter().chain(items) {
        let next = ryupdm::release::next_for::<Plm>(&files, &config, &records, &releases, id);
        let mut p = problems(session, &config, id, &ready_docs, rolled.as_ref());
        p.extend(
            short
                .get(id)
                .into_iter()
                .flatten()
                .filter(|f| f.is_error())
                .map(crate::fault::Fault::to_json),
        );
        let outcome = match next {
            Err(e) => Err(e),
            Ok(_) if !p.is_empty() => Err(not_ready(id, p)),
            Ok(n) => Ok(n),
        };
        match outcome {
            Ok(n) => {
                if session.catalogue().documents.contains_key(id) {
                    ready_docs.push(id.clone());
                }
                ready.push((id.clone(), n));
            }
            Err(e) if alone && !dry_run => return Err(e),
            Err(e) => refused.push((id.clone(), e)),
        }
    }
    // Answers keep ID order, as before documents.
    ready.sort_by(|a, b| a.0.cmp(&b.0));
    refused.sort_by(|a, b| a.0.cmp(&b.0));
    if dry_run {
        let mut out: Vec<Value> = ready
            .iter()
            .map(|(id, n)| {
                let mut v = json!({"item": id, "kind": kind_of(session, id), "label": n.label, "supersedes": n.supersedes, "ready": true, "problems": []});
                told(id, &mut v);
                v
            })
            .collect();
        for (id, e) in &refused {
            let problems = match e.code {
                Code::ReleaseNotReady => e.details["problems"]
                    .as_array()
                    .cloned()
                    .unwrap_or_default(),
                _ => vec![json!(e)],
            };
            out.push(json!({"item": id, "kind": kind_of(session, id), "label": null, "supersedes": null, "ready": false, "problems": problems}));
        }
        out.sort_by(|a, b| a["item"].as_str().cmp(&b["item"].as_str()));
        return Ok(json!({"items": out}));
    }
    if ready.is_empty() && !refused.is_empty() && !all {
        let first = refused.remove(0).1;
        return Err(first.with(
            "refused",
            refused
                .iter()
                .map(|(p, e)| json!({"item": p, "error": e}))
                .collect::<Vec<_>>(),
        ));
    }
    let project = session.catalogue().manifest.project.clone();
    let v = crate::proto::VersionInfo::current();
    let by = ryupdm::release::released_by(repo.gix(), me.unwrap_or("agent"));
    let made: Vec<Record> = ready
        .into_iter()
        .map(|(id, n)| -> Result<Record> {
            let props = ryupdm::props::read_for::<Plm>(&files, &id)?;
            Ok(Record::Release(Release {
                project: project.clone(),
                content: <Plm as Product>::content(&files, &id)?,
                properties: ryupdm::record::revising(&config, &props),
                part: id,
                label: n.label,
                results: Default::default(),
                built_with: BuiltWith::of_product(NAME, &v.ryuplm, &v.commit),
                released_by: by.clone(),
                supersedes: n.supersedes,
                note: note.clone(),
            }))
        })
        .collect::<Result<_>>()?;
    if !made.is_empty() {
        commit(
            session,
            "the release",
            Writes(
                made.iter()
                    .map(|r| (r.path(), Some(crate::canonical::to_string(&r.to_json()))))
                    .collect(),
            ),
        )?;
    }
    let (_, releases) = history(session)?;
    let files = session.snapshot();
    let proposed: Vec<Value> = made
        .iter()
        .map(|r| {
            let s = ryupdm::state::derive_for::<Plm>(&files, r.part(), &releases);
            let mut v = json!({"item": r.part(), "kind": kind_of(session, r.part()), "label": r.label(), "path": r.path(), "record": r.to_json(), "state": s.to_json()});
            if let Some(a) = ryupdm::release::required(r.part(), &releases) {
                v["approval"] = a;
            }
            told(r.part(), &mut v);
            v
        })
        .collect();
    Ok(json!({
        "proposed": proposed,
        "refused": refused.iter().map(|(p, e)| json!({"item": p, "error": e})).collect::<Vec<_>>(),
        "revision": session.revision(),
    }))
}

pub fn obsolete(
    session: &mut Session,
    item: &str,
    label: &str,
    note: Option<String>,
    me: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    check_expected(session, expected)?;
    // The item may be gone: an ID names it then.
    let id = crate::load::or_missing(session.catalogue().find_part(item), |e| {
        Id::parse(item, "item").map_err(|_| e)
    })?;
    let (repo, releases) = history(session)?;
    ryupdm::history::check_folder(repo.prefix())?;
    let files = session.snapshot();
    let config = Config::read_in(&files, NAME)?;
    let records = Records::read_in(&files, NAME)?;
    ryupdm::release::obsolete_target(&config, &records, &releases, &id, label)?;
    let record = Record::Obsolete(ryupdm::record::Obsolete {
        project: session.catalogue().manifest.project.clone(),
        part: id.clone(),
        label: label.to_owned(),
        released_by: ryupdm::release::released_by(repo.gix(), me.unwrap_or("agent")),
        note,
    });
    commit(
        session,
        "the obsolete record",
        Writes(vec![(
            record.path(),
            Some(crate::canonical::to_string(&record.to_json())),
        )]),
    )?;
    let (_, releases) = history(session)?;
    let s = ryupdm::state::derive_for::<Plm>(&session.snapshot(), &id, &releases);
    Ok(
        json!({"path": record.path(), "record": record.to_json(), "state": s.to_json(), "revision": session.revision()}),
    )
}

pub fn list(session: &mut Session, item: Option<&str>) -> Result<Value> {
    let id = item
        .map(|s| {
            crate::load::or_missing(session.catalogue().find_part(s), |e| {
                Id::parse(s, "item").map_err(|_| e)
            })
        })
        .transpose()?;
    let (has_repo, releases, missing) = match history(session) {
        Ok((repo, r)) => {
            let m = branch_finding(session, &repo, &r);
            (true, r, m)
        }
        Err(e) if e.code == Code::NotAGitRepo => (false, Releases::default(), None),
        Err(e) => return Err(e),
    };
    let files = session.snapshot();
    let config = Config::read_in(&files, NAME)?;
    let records = Records::read_in(&files, NAME)?;
    let mine = |p: &Id| id.as_ref().is_none_or(|x| x == p);
    let shown: Vec<Value> = records
        .entries
        .iter()
        .filter(|e| mine(&e.part))
        .map(|e| ryupdm::release::listed(e, &releases, has_repo))
        .collect();
    let items: Vec<Value> = ryupdm::state::derive_all_for::<Plm>(&files, &releases)
        .into_iter()
        .filter(|(p, _)| mine(p))
        .map(|(p, s)| {
            let mut v = s.to_json();
            v["item"] = json!(p);
            v["kind"] = json!(kind_of(session, &p));
            v
        })
        .collect();
    let mut v = json!({
        "schema": crate::OUTPUT_SCHEMA,
        "repository": has_repo,
        "release_branch": config.release_branch,
        "records": shown,
        "items": items,
        "revision": session.revision(),
    });
    if let Some(item) = id.as_ref().and_then(|i| session.catalogue().items.get(i)) {
        let legacy = crate::import::history::legacy(item);
        if !legacy.is_empty() {
            v["legacy"] = json!(legacy);
        }
    }
    if let Some(f) = missing {
        v["findings"] = json!([f]);
    }
    Ok(v)
}

/// ryupdm's release findings (`source: release`).
pub fn findings(session: &mut Session) -> Result<Vec<Value>> {
    let files = session.files();
    let mut extra = None;
    let found = match history(session) {
        Ok((repo, releases)) => {
            extra = branch_finding(session, &repo, &releases);
            let h = ryupdm::check::History {
                repo: repo.gix(),
                prefix: repo.prefix(),
                releases: &releases,
            };
            ryupdm::check::run_for::<Plm>(&*files, Some(h), None)?
        }
        Err(e) if e.code == Code::NotAGitRepo => {
            ryupdm::check::run_for::<Plm>(&*files, None, None)?
        }
        Err(e) => return Err(e),
    };
    let mut out: Vec<Value> = found
        .iter()
        .map(|f| {
            let mut v = f.to_json();
            v["source"] = json!("release");
            v
        })
        .collect();
    out.extend(extra);
    Ok(out)
}

pub fn check(session: &mut Session) -> Result<Value> {
    let f = findings(session)?;
    let errors = f.iter().filter(|x| x["severity"] == "error").count();
    let report = json!({"schema": ryupdm::check::SCHEMA, "passed": errors == 0, "errors": errors,
        "warnings": f.len() - errors, "findings": f});
    if errors > 0 {
        return Err(Error {
            code: Code::CheckFailed,
            message: format!("{errors} release check(s) failed"),
            details: report,
        });
    }
    Ok(report)
}

pub fn sync(session: &mut Session) -> Result<Value> {
    let (repo, releases) = history(session)?;
    let missing = branch_finding(session, &repo, &releases);
    let mut v = ryupdm::release::sync(repo.gix(), &releases, NAME)?;
    if let Some(f) = missing {
        v["findings"] = json!([f]);
    }
    Ok(v)
}
