//! `ryuplm review` (design 938): the hosted service's client,
//! `ryu-review`, named for ryuplm. Comments pin to references
//! (`item/<id>`, `item/<id>/line/<line>`, as `ryuplm resolve` reads
//! them). CLI only: it talks to a service, not to the session.

use crate::error::{Code, Error, Result};
use serde_json::{Value, json};

// ryuplm as the service's client names it: the ledger's (design 936),
// one `review.url` and one token for both.
use crate::ledger::PLM;
use crate::load::or_missing;

/// Runs `action` for the clone holding `here`. A comment's reference is
/// read here first, so a mistyped one never reaches the service.
pub fn run(here: &std::path::Path, action: ryu_review::Action) -> Result<Value> {
    if let ryu_review::Action::Comment { reference, .. } = &action
        && crate::refs::Ref::parse(reference).is_none()
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{reference:?} is no reference: item/<id>, item/<id>/line/<line>, eco/<id> or eco/<id>/affected/<part>"),
        )
        .with("param", "ref")
        .with("ref", reference));
    }
    ryu_review::run::<crate::Plm>(here, &PLM, action)
}

/// `ryuplm where-used <item> --org` in the catalogue at `root`: asked of
/// the service, by the catalogue's project ID and the item's ID, across
/// every repository of the organization the token can read. `item` is an
/// ID or a number of this catalogue's; an ID this catalogue no longer
/// has is still asked about.
pub fn where_used_org(root: &std::path::Path, item: &str) -> Result<Value> {
    let cat = crate::load::Catalogue::load(&crate::source::Folder(root))?;
    let id = or_missing(cat.find(item), |e| {
        crate::id::Id::parse(item, "item").map_err(|_| e)
    })?;
    let client = PLM.client()?;
    let v = client.get(&format!(
        "/where-used?project={}&item={}",
        ryu_review::escape(&cat.manifest.project.to_string()),
        ryu_review::escape(id.as_str()),
    ))?;
    schema_1(v, "where-used")
}

/// `v` when its `schema` is 1; `review_failed` naming what `what` answered
/// otherwise.
fn schema_1(v: Value, what: &str) -> Result<Value> {
    if v["schema"] != json!(1) {
        return Err(Error::new(
            Code::ReviewFailed,
            format!(
                "the review service answered {what} in schema {}, which this build doesn't read",
                v["schema"]
            ),
        )
        .with("schema", &v["schema"]));
    }
    Ok(v)
}

/// `ryuplm review eco [<eco|PR>]` (design 1027): an ECO of the catalogue
/// at `root` (by ID or number) as the service indexes it, else a pull
/// request's ECOs as the service judges them (digits, or the branch's
/// own).
pub fn eco(
    here: &std::path::Path,
    root: Option<&std::path::Path>,
    target: Option<&str>,
) -> Result<Value> {
    let s = ryu_review::Session::<crate::Plm>::open(here, &PLM)?;
    let local = match (target, root) {
        (Some(t), Some(root)) => match crate::load::Catalogue::load(&crate::source::Folder(root)) {
            Ok(cat) => or_missing(cat.find_eco(t).map(Some), |_| Ok(None))?,
            Err(_) => None,
        },
        _ => None,
    };
    if let Some(id) = local {
        let v = s.client.get(&format!(
            "/repos/{}/changes/{}",
            s.slug,
            ryu_review::escape(id.as_str())
        ))?;
        return Ok(s.with(schema_1(v, "an ECO")?, None));
    }
    let pr = match target {
        None => None,
        Some(t) => Some(t.trim_start_matches('#').parse::<u64>().map_err(|_| {
            Error::new(
                Code::InvalidParam,
                format!("{t:?} is neither an ECO of this catalogue nor a pull request"),
            )
            .with("param", "target")
        })?),
    };
    let n = s.pull(pr)?;
    let v = s.client.get(&format!("/repos/{}/pulls/{n}/ecos", s.slug))?;
    Ok(s.with(schema_1(v, "a pull request's ECOs")?, Some(n)))
}

/// The states the service gives ECOs (design 1027's States).
const SERVICE_STATES: [&str; 5] = ["draft", "approved", "implemented", "rejected", "cancelled"];

/// `ryuplm review changes`: the ECOs the service has indexed for this
/// repository, or with `org` for its owner's organization, filtered by
/// state and priority.
pub fn changes(
    here: &std::path::Path,
    state: Option<&str>,
    priority: Option<&str>,
    org: bool,
) -> Result<Value> {
    if let Some(p) = priority
        && crate::eco::Priority::parse(p).is_none()
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("priority is one of {}", crate::eco::Priority::list()),
        )
        .with("param", "priority"));
    }
    if let Some(st) = state
        && !SERVICE_STATES.contains(&st)
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("state is one of {}", SERVICE_STATES.join(", ")),
        )
        .with("param", "state"));
    }
    let s = ryu_review::Session::<crate::Plm>::open(here, &PLM)?;
    let query: Vec<String> = [("state", state), ("priority", priority)]
        .iter()
        .filter_map(|(k, v)| v.map(|v| format!("{k}={}", ryu_review::escape(v))))
        .collect();
    let q = if query.is_empty() {
        String::new()
    } else {
        format!("?{}", query.join("&"))
    };
    let path = if org {
        let owner = s.slug.split('/').next().unwrap_or_default();
        format!("/orgs/{owner}/changes{q}")
    } else {
        format!("/repos/{}/changes{q}", s.slug)
    };
    let v = s.client.get(&path)?;
    Ok(s.with(schema_1(v, "changes")?, None))
}

/// The states the service gives change requests (design 1063's States).
const REQUEST_STATES: [&str; 5] = ["open", "planned", "implemented", "declined", "closed"];

/// `ryuplm review requests` (design 1063): the change requests the
/// service has indexed for this repository, or with `org` for its
/// owner's organization, by state and by an item or document they pin.
/// `item` is an ID or a number of the catalogue at `root`; an ID that
/// catalogue lacks is still asked about.
pub fn requests(
    here: &std::path::Path,
    root: Option<&std::path::Path>,
    state: Option<&str>,
    item: Option<&str>,
    org: bool,
) -> Result<Value> {
    if let Some(st) = state
        && !REQUEST_STATES.contains(&st)
    {
        return Err(Error::new(
            Code::InvalidParam,
            format!("state is one of {}", REQUEST_STATES.join(", ")),
        )
        .with("param", "state"));
    }
    let item = match item {
        None => None,
        Some(i) => {
            let cat =
                root.and_then(|r| crate::load::Catalogue::load(&crate::source::Folder(r)).ok());
            let found = match &cat {
                Some(c) => or_missing(c.find(i), |e| or_missing(c.find_document(i), |_| Err(e))),
                None => Err(Error::new(
                    Code::ItemNotFound,
                    format!("no item with ID or number {i:?}"),
                )
                .with("item", i)),
            };
            Some(or_missing(found, |e| {
                crate::id::Id::parse(i, "item").map_err(|_| e)
            })?)
        }
    };
    let s = ryu_review::Session::<crate::Plm>::open(here, &PLM)?;
    let item = item.map(|i| i.to_string());
    let query: Vec<String> = [("state", state), ("item", item.as_deref())]
        .iter()
        .filter_map(|(k, v)| v.map(|v| format!("{k}={}", ryu_review::escape(v))))
        .collect();
    let q = if query.is_empty() {
        String::new()
    } else {
        format!("?{}", query.join("&"))
    };
    let path = if org {
        let owner = s.slug.split('/').next().unwrap_or_default();
        format!("/orgs/{owner}/requests{q}")
    } else {
        format!("/repos/{}/requests{q}", s.slug)
    };
    let v = s.client.get(&path)?;
    Ok(s.with(schema_1(v, "change requests")?, None))
}

/// `ryuplm review request <N | #N | owner/repo#N>` (design 1063): one
/// change request as the service reads it, with `closes` added: how an
/// ECO of this repository names it (`#N` here, `owner/repo#N`
/// elsewhere), so `eco create --request` takes the answer as it is.
pub fn request(here: &std::path::Path, target: &str) -> Result<Value> {
    let bad = || {
        Error::new(
            Code::InvalidParam,
            format!(
                "{target:?} is no change request: <number>, #<number> or <owner>/<repo>#<number>"
            ),
        )
        .with("param", "request")
    };
    let (repo, n) = match target.rsplit_once('#') {
        Some((r, n)) => (r, n),
        None => ("", target),
    };
    // The same shape an ECO's `closes` takes.
    let written = format!("{repo}#{n}");
    if !crate::eco::issue_ok(&written) {
        return Err(bad());
    }
    let s = ryu_review::Session::<crate::Plm>::open(here, &PLM)?;
    let here_too = repo.is_empty() || repo.eq_ignore_ascii_case(&s.slug);
    let slug = if here_too {
        s.slug.clone()
    } else {
        repo.to_owned()
    };
    let v = s.client.get(&format!("/repos/{slug}/requests/{n}"))?;
    let mut v = schema_1(v, "a change request")?;
    if v["request"].is_object() {
        v["request"]["closes"] = json!(if here_too {
            format!("#{n}")
        } else {
            format!("{slug}#{n}")
        });
    }
    Ok(s.with(v, None))
}

/// `ryuplm review approve [<PR>] --self` (design 1027): the proposer's own
/// approval of the pull request's ECOs, which GitHub won't let them give,
/// for an organization with `approvals.self`. It names the head this
/// clone has checked out, so the service refuses (`review_head_moved`)
/// when the pull request has moved past it.
pub fn approve_self(here: &std::path::Path, pr: Option<u64>) -> Result<Value> {
    let s = ryu_review::Session::<crate::Plm>::open(here, &PLM)?;
    let n = s.pull(pr)?;
    let repo: ryu_git::Repo<crate::Plm> = ryu_git::repo::repo(here)?;
    let head = repo
        .head_commit()
        .ok_or_else(|| Error::new(Code::InvalidParam, "no commit checked out"))?;
    let v = s.client.post(
        &format!("/repos/{}/pulls/{n}/self-approval", s.slug),
        &json!({"commit": head}),
    )?;
    Ok(s.with(schema_1(v, "a self-approval")?, Some(n)))
}
