//! ECOs in a catalogue (design 1027): their findings and their commands.
//! Coverage is `coverage`'s; when ECOs arrived, `eco_history`'s.

use crate::eco::{Affected, Eco};
use crate::error::{Code, Error, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::load::Catalogue;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn at(id: &Id, pointer: String, e: Error) -> Fault {
    Fault::of(
        Severity::Error,
        e.with("eco", id)
            .with("path", crate::ids::eco_path(id))
            .with("pointer", pointer),
    )
}

/// The faults of every ECO's own file, in ECO ID order: entries naming
/// parts the catalogue hasn't, item entries without their dispositions or
/// effectivity, supporting documents it hasn't, and duplicate numbers.
/// All errors: a write that adds one is refused.
pub fn judge(src: &dyn crate::source::Source, cat: &Catalogue) -> Vec<Fault> {
    // A released part deleted in a change is still named by the ECO that
    // records its deletion: its release records stay, so a missing part
    // with records is a warning, not an error (Task 19).
    let recorded: std::collections::BTreeSet<Id> =
        ryupdm::record::Records::read_in(src, crate::catalogue::NAME)
            .map(|r| r.entries.iter().map(|e| e.part.clone()).collect())
            .unwrap_or_default();
    let mut out = Vec::new();
    for (id, e) in &cat.ecos {
        for (i, a) in e.affected.iter().enumerate() {
            let p = format!("/affected/{i}");
            match a {
                Affected::Item {
                    item,
                    disposition,
                    effectivity,
                    ..
                } => {
                    if !cat.items.contains_key(item) {
                        let mut f = at(
                            id,
                            p,
                            Error::new(
                                Code::EcoAffectedMissing,
                                format!("ECO {id} names item {item}, which this catalogue hasn't"),
                            )
                            .with("part", item),
                        );
                        if recorded.contains(item) {
                            f.severity = Severity::Warning;
                        }
                        out.push(f);
                        continue;
                    }
                    let mut missing = Vec::new();
                    if disposition.is_none() {
                        missing.extend(["stock", "wip", "field"]);
                    }
                    if effectivity.is_none() {
                        missing.push("effectivity");
                    }
                    if !missing.is_empty() {
                        out.push(at(
                            id,
                            p,
                            Error::new(
                                Code::EcoDispositionMissing,
                                format!(
                                    "ECO {id}: item {item}'s entry has no {}",
                                    missing.join(", ")
                                ),
                            )
                            .with("item", item)
                            .with("missing", &missing),
                        ));
                    }
                }
                Affected::Document { document, .. } => {
                    if !cat.documents.contains_key(document) {
                        let mut f = at(id, p, Error::new(
                            Code::EcoAffectedMissing,
                            format!("ECO {id} names document {document}, which this catalogue hasn't"),
                        ).with("part", document));
                        if recorded.contains(document) {
                            f.severity = Severity::Warning;
                        }
                        out.push(f);
                    }
                }
            }
        }
        for (i, d) in e.documents.iter().enumerate() {
            if !cat.documents.contains_key(d) {
                out.push(at(
                    id,
                    format!("/documents/{i}"),
                    Error::new(
                        Code::DocumentMissing,
                        format!("ECO {id} names document {d}, which this catalogue hasn't"),
                    )
                    .with("document", d),
                ));
            }
        }
    }
    for e in crate::numbers::eco_duplicates(cat) {
        out.push(Fault::of(Severity::Error, e));
    }
    out
}

use crate::eco::{
    Category, ChangeType, Dispose, Disposition, Effectivity, Priority, Reason, Resolution,
    Resolved, Row,
};
use serde::{Deserialize, Serialize};

/// An ECO's own fields, as `eco.create` and `eco.edit` take them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct New {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub change_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason_category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn bad(msg: String) -> Error {
    Error::new(Code::InvalidParam, msg)
}

fn check_expected(what: &str, actual: &str, expected: Option<&str>) -> Result<()> {
    match expected {
        Some(e) if e != actual => Err(Error::new(
            Code::Conflict,
            format!("{what} changed; read it again and retry"),
        )
        .with("expected", e)
        .with("actual", actual)),
        _ => Ok(()),
    }
}

/// `fields` applied to `e`, then `unset`'s fields removed.
fn apply(e: &mut Eco, f: New, unset: &[String]) -> Result<()> {
    if let Some(t) = f.title {
        if !crate::document::title_ok(&t) {
            return Err(bad(
                "a title is 1 to 200 characters, no control characters".into()
            ));
        }
        e.title = t;
    }
    if let Some(d) = f.description {
        e.description = Some(d);
    }
    if let Some(p) = f.priority {
        e.priority = Priority::parse(&p)
            .ok_or_else(|| bad(format!("priority is one of {}", Priority::list())))?;
    }
    if let Some(t) = f.change_type {
        e.change_type = Some(
            ChangeType::parse(&t)
                .ok_or_else(|| bad(format!("change type is one of {}", ChangeType::list())))?,
        );
    }
    match (f.reason_category, f.reason) {
        (None, None) => {}
        (c, t) => {
            let category = match c {
                Some(c) => Category::parse(&c).ok_or_else(|| {
                    bad(format!("reason category is one of {}", Category::list()))
                })?,
                None => e
                    .reason
                    .as_ref()
                    .map(|r| r.category)
                    .unwrap_or(Category::Other),
            };
            let text = t.or_else(|| e.reason.as_ref().and_then(|r| r.text.clone()));
            e.reason = Some(Reason { category, text });
        }
    }
    for u in unset {
        match u.as_str() {
            "description" => e.description = None,
            "change_type" => e.change_type = None,
            "reason" => e.reason = None,
            other => {
                return Err(bad(format!(
                    "--unset takes description, change_type or reason, not {other:?}"
                )));
            }
        }
    }
    Ok(())
}

/// The ECO `s` names, its revision checked against `expected`.
fn current(session: &Session, s: &str, expected: Option<&str>) -> Result<(Id, Eco)> {
    let id = session.catalogue().find_eco(s)?;
    let rev = session.eco_revision(&id).unwrap_or_default();
    check_expected(&format!("ECO {id}"), &rev, expected)?;
    Ok((id.clone(), session.catalogue().ecos[&id].clone()))
}

/// Writes `e` as ECO `id`, judged as every write is (Task 21 refuses an
/// implemented one here).
fn put(session: &mut Session, id: &Id, e: &Eco, what: &str) -> Result<()> {
    crate::eco_history::refuse_implemented(session, id)?;
    commit(
        session,
        what,
        Writes(vec![(crate::ids::eco_path(id), Some(e.to_text()))]),
    )
}

/// `open`, `implemented`, `rejected` or `cancelled`, and where it arrived
/// when implemented (Task 20).
pub(crate) fn state(session: &mut Session, id: &Id) -> Value {
    let h = crate::eco_history::history(session).unwrap_or_default();
    state_in(&h, &session.catalogue().ecos[id], id)
}

/// [`state`] with the release branch already read.
fn state_in(h: &crate::eco_history::History, e: &Eco, id: &Id) -> Value {
    if let Some(r) = &e.resolution {
        return json!({"state": r.status.as_str()});
    }
    match h.arrived.get(id) {
        Some(a) => {
            json!({"state": "implemented", "commit": a.commit, "date": a.date, "releases": a.releases})
        }
        None => json!({"state": "open"}),
    }
}

/// An ECO as answers show it: its fields with its ID, path, revision and
/// state.
pub(crate) fn shown(session: &mut Session, id: &Id) -> Value {
    let e = &session.catalogue().ecos[id];
    let mut v = e.to_json();
    if let Some(o) = v.as_object_mut() {
        o.remove("format");
        o.remove("kind");
        o.insert("id".into(), json!(id));
    }
    let st = state(session, id);
    json!({
        "schema": crate::OUTPUT_SCHEMA,
        "eco": v,
        "path": crate::ids::eco_path(id),
        "revision": session.eco_revision(id),
        "state": st["state"],
        "implemented": st.get("commit").map(|_| json!({"commit": st["commit"], "date": st["date"], "releases": st["releases"]})),
    })
}

pub fn create(
    session: &mut Session,
    fields: New,
    number: Option<String>,
    next: Option<String>,
    expected: Option<&str>,
) -> Result<Value> {
    create_from(session, fields, number, next, None, expected)
}

/// [`create`], starting from a change request when `request` gives one
/// (design 1063): its title, reason category and priority where `fields`
/// has none, and its issue in `closes`. No entry is copied: the answer's
/// `request.parts` says which parts the request named.
pub fn create_from(
    session: &mut Session,
    fields: New,
    number: Option<String>,
    next: Option<String>,
    request: Option<&Value>,
    expected: Option<&str>,
) -> Result<Value> {
    check_expected("the catalogue", &session.revision(), expected)?;
    let from = match request {
        Some(v) => Some(crate::request::for_eco(
            v,
            fields.clone(),
            &[session.catalogue()],
        )?),
        None => None,
    };
    let fields = from.as_ref().map_or(fields, |f| f.fields.clone());
    let title = fields
        .title
        .clone()
        .ok_or_else(|| Error::new(Code::Usage, "an ECO needs --title"))?;
    let number = match (number, next) {
        (Some(n), None) => {
            if !crate::item::number_ok(&n) {
                return Err(bad(format!(
                    "{n:?} isn't a number: 1 to 200 characters, no control characters, no space at either end"
                )));
            }
            n
        }
        (None, Some(scheme)) => {
            let config =
                ryupdm::config::Config::read_in(&session.snapshot(), crate::catalogue::NAME)?;
            crate::numbers::next_eco(
                session.catalogue(),
                &config,
                (!scheme.is_empty()).then_some(scheme.as_str()),
            )?
        }
        _ => {
            return Err(Error::new(
                Code::Usage,
                "give --number N or --next [<scheme>], not both",
            ));
        }
    };
    let mut e = Eco::new(&number, &title);
    apply(
        &mut e,
        New {
            title: None,
            ..fields
        },
        &[],
    )?;
    if let Some(f) = &from {
        e.closes = vec![f.closes.clone()];
    }
    let id =
        crate::ids::random(|s| Id::parse(s, "eco").is_ok_and(|i| session.catalogue().taken(&i)))?;
    commit(
        session,
        &format!("adding ECO {number}"),
        Writes(vec![(crate::ids::eco_path(&id), Some(e.to_text()))]),
    )?;
    let mut out = shown(session, &id);
    if let Some(f) = from {
        out["request"] = json!({"closes": f.closes, "parts": f.parts});
    }
    Ok(out)
}

pub fn edit(
    session: &mut Session,
    eco: &str,
    fields: New,
    unset: Vec<String>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut e) = current(session, eco, expected)?;
    apply(&mut e, fields, &unset)?;
    put(session, &id, &e, &format!("editing ECO {}", e.number))?;
    Ok(shown(session, &id))
}

pub fn remove(session: &mut Session, eco: &str, expected: Option<&str>) -> Result<Value> {
    let (id, e) = current(session, eco, expected)?;
    crate::eco_history::refuse_implemented(session, &id)?;
    commit(
        session,
        &format!("removing ECO {}", e.number),
        Writes(vec![(crate::ids::eco_path(&id), None)]),
    )?;
    Ok(json!({"removed": id, "number": e.number, "revision": session.revision()}))
}

/// `eco.show`: [`shown`], each entry with its part's number and name (or
/// `missing: true`), and the ECO's own faults. Not its impact: that reads
/// other checkouts, and is `eco impact`'s.
pub fn show(session: &mut Session, eco: &str) -> Result<Value> {
    let id = session.catalogue().find_eco(eco)?;
    let mut v = shown(session, &id);
    let cat = session.catalogue();
    let entries: Vec<Value> = cat.ecos[&id]
        .affected
        .iter()
        .map(|a| {
            let mut x = a.to_json();
            let p = a.part();
            match (cat.items.get(p), cat.documents.get(p)) {
                (Some(i), _) => {
                    x["number"] = json!(i.number);
                    if let Some(n) = &i.name {
                        x["name"] = json!(n);
                    }
                    // #1322: an own row by its child's number and quantity,
                    // the row a person knows; a representation's keeps its
                    // key alone.
                    for r in x["rows"].as_array_mut().into_iter().flatten() {
                        let Some(line) = r["row"].as_str().and_then(|k| k.strip_prefix("own:"))
                        else {
                            continue;
                        };
                        if let Some(l) = i.bom.iter().find(|l| l.line.as_str() == line) {
                            let own = l
                                .item
                                .catalogue
                                .as_ref()
                                .is_none_or(|c| *c == cat.manifest.project);
                            if let Some(c) = cat.items.get(&l.item.item).filter(|_| own) {
                                r["child"] = json!(c.number);
                            }
                            r["quantity"] = json!(l.quantity);
                        }
                    }
                }
                (None, Some(d)) => {
                    x["number"] = json!(d.number);
                    x["name"] = json!(d.title);
                }
                (None, None) => x["missing"] = json!(true),
            }
            x
        })
        .collect();
    v["affected"] = json!(entries);
    let faults: Vec<Value> =
        crate::judge::all(&session.files(), session.catalogue(), &Default::default())
            .into_iter()
            .filter(|f| f.error.details["eco"] == json!(id))
            .map(|f| f.to_json())
            .collect();
    v["faults"] = json!(faults);
    let judged = crate::eco_approvals::implemented(session)?;
    let tip = tip_approvals(session);
    let st = json!({"state": v["state"].clone()});
    let files = session.files();
    if let Some(a) = approval_of(
        &judged,
        tip.as_ref(),
        &files,
        &id,
        &session.catalogue().ecos[&id],
        &st,
    ) {
        v["approval"] = a;
    }
    Ok(v)
}

/// The approval rules at the release branch's tip, as this clone has it:
/// what an open ECO will be judged by. `None` outside Git.
fn tip_approvals(session: &mut Session) -> Option<ryupdm::approvals::Approvals> {
    crate::release::history(session)
        .ok()
        .and_then(|(_, r)| r.tip_approvals)
}

#[cfg(test)]
thread_local! {
    /// Open ECOs' files read for their approval, for the cost tests.
    pub(crate) static OPEN_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// An ECO's `approval` (plan 4.B): its attestation's when it is
/// implemented under rules, the tip's rules when it is open and some
/// apply, else none.
fn approval_of(
    judged: &crate::eco_approvals::Judgements,
    tip: Option<&ryupdm::approvals::Approvals>,
    files: &dyn crate::source::Source,
    id: &Id,
    e: &Eco,
    state: &Value,
) -> Option<Value> {
    if let Some(j) = judged.get(id) {
        return Some(crate::eco_approvals::json(j));
    }
    if state["state"] != "open" {
        return None;
    }
    // No ECO rule at the tip: nothing to require, nothing read (#1222).
    let tip = tip.filter(|a| a.rules.iter().any(ryupdm::approvals::Rule::is_eco))?;
    #[cfg(test)]
    OPEN_READS.with(|r| r.set(r.get() + 1));
    let bytes = files.read(&crate::ids::eco_path(id)).ok().flatten()?;
    crate::eco_approvals::required_for(Some(tip), e, &bytes)
}

/// How `eco.list` asks.
#[derive(Clone, Debug, Default)]
pub struct ListAsk {
    pub state: Option<String>,
    pub priority: Option<String>,
    /// Only ECOs that list this item or document (ID or number).
    pub item: Option<String>,
}

/// `eco.list`: `{schema, count, ecos: [{id, number, title, priority,
/// change_type?, state, affected}]}` in number order, then ID.
pub fn list(session: &mut Session, ask: &ListAsk) -> Result<Value> {
    let part = ask
        .item
        .as_deref()
        .map(|p| session.catalogue().find_part(p))
        .transpose()?;
    if let Some(p) = &ask.priority
        && Priority::parse(p).is_none()
    {
        return Err(bad(format!("priority is one of {}", Priority::list())));
    }
    // The release branch read once for every ECO's state and approval.
    let history = crate::eco_history::history(session)?;
    let judged = crate::eco_approvals::implemented(session)?;
    let tip = tip_approvals(session);
    let files = session.files();
    let ecos = &session.catalogue().ecos;
    let mut ids: Vec<&Id> = ecos.keys().collect();
    ids.sort_by(|a, b| (&ecos[*a].number, a).cmp(&(&ecos[*b].number, b)));
    let mut rows = Vec::new();
    for id in ids {
        let e = &ecos[id];
        if ask
            .priority
            .as_deref()
            .is_some_and(|p| p != e.priority.as_str())
            || part.as_ref().is_some_and(|p| !e.lists(p))
        {
            continue;
        }
        let st = state_in(&history, e, id);
        if ask.state.as_deref().is_some_and(|s| st["state"] != s) {
            continue;
        }
        let mut row = json!({"id": id, "number": e.number, "title": e.title,
            "priority": e.priority.as_str(), "state": st["state"], "affected": e.affected.len()});
        if let Some(t) = e.change_type {
            row["change_type"] = json!(t.as_str());
        }
        if let Some(a) = approval_of(&judged, tip.as_ref(), &files, id, e, &st) {
            row["approval"] = a;
        }
        rows.push(row);
    }
    Ok(json!({"schema": crate::OUTPUT_SCHEMA, "count": rows.len(), "ecos": rows}))
}

/// Dispositions and effectivity as the CLI and protocol give them, each
/// optional: absent keeps an entry's own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dispositions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stock: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// `immediate`, `date:YYYY-MM-DD`, `serial:<text>` or `lot:<text>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effectivity: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

fn dispose(s: &Option<String>, what: &str) -> Result<Option<Dispose>> {
    s.as_deref()
        .map(|x| {
            Dispose::parse(x).ok_or_else(|| bad(format!("--{what} is one of {}", Dispose::list())))
        })
        .transpose()
}

impl Dispositions {
    /// The disposition these give over `old`: all three needed between
    /// them, else `None`.
    fn over(&self, old: Option<Disposition>) -> Result<Option<Disposition>> {
        let (s, w, f) = (
            dispose(&self.stock, "stock")?,
            dispose(&self.wip, "wip")?,
            dispose(&self.field, "field")?,
        );
        Ok(
            match (
                s.or(old.map(|o| o.stock)),
                w.or(old.map(|o| o.wip)),
                f.or(old.map(|o| o.field)),
            ) {
                (Some(stock), Some(wip), Some(field)) => Some(Disposition { stock, wip, field }),
                _ => None,
            },
        )
    }

    fn effectivity(&self) -> Result<Option<Effectivity>> {
        self.effectivity
            .as_deref()
            .map(Effectivity::parse_arg)
            .transpose()
    }
}

/// Adds or updates the entries of `parts` (items or documents, by ID or
/// number). An item's first entry needs all three dispositions and an
/// effectivity (`eco_disposition_missing` from the write's judge).
pub fn affect(
    session: &mut Session,
    eco: &str,
    parts: &[String],
    d: &Dispositions,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut e) = current(session, eco, expected)?;
    if parts.is_empty() {
        return Err(Error::new(
            Code::Usage,
            "name the items or documents it affects, or --uncovered",
        ));
    }
    for p in parts {
        let part = session.catalogue().find_part(p)?;
        if session.catalogue().documents.contains_key(&part) {
            let notes = d.notes.clone().or_else(|| match e.entry(&part) {
                Some(Affected::Document { notes, .. }) => notes.clone(),
                _ => None,
            });
            e.put(Affected::Document {
                document: part,
                notes,
            });
            continue;
        }
        let (old_d, old_e, rows, old_notes) = match e.entry(&part) {
            Some(Affected::Item {
                disposition,
                effectivity,
                rows,
                notes,
                ..
            }) => (
                *disposition,
                effectivity.clone(),
                rows.clone(),
                notes.clone(),
            ),
            _ => (None, None, Vec::new(), None),
        };
        e.put(Affected::Item {
            item: part,
            disposition: d.over(old_d)?,
            effectivity: d.effectivity()?.or(old_e),
            rows,
            notes: d.notes.clone().or(old_notes),
        });
    }
    put(
        session,
        &id,
        &e,
        &format!("ECO {}: affected parts", e.number),
    )?;
    Ok(shown(session, &id))
}

/// Sets (or with `remove`, removes) item `item`'s override of BOM row
/// `key`. The item must already have an entry.
#[allow(clippy::too_many_arguments)]
pub fn row(
    session: &mut Session,
    eco: &str,
    item: &str,
    key: &str,
    d: &Dispositions,
    remove: bool,
    expected: Option<&str>,
) -> Result<Value> {
    // #1233: a row's override has no notes; they belong to the item's
    // entry. Refused, never dropped.
    if d.notes.is_some() {
        return Err(bad(
            "a BOM row has no notes of its own: give them to the item's entry with \
             `ryuplm eco affect <eco> <item> --notes <text>`"
                .to_owned(),
        )
        .with("eco", eco)
        .with("item", item)
        .with("row", key));
    }
    let (id, mut e) = current(session, eco, expected)?;
    let part = session.catalogue().find(item)?;
    let Some(Affected::Item {
        item: i,
        disposition,
        effectivity,
        rows,
        notes,
    }) = e.entry(&part).cloned()
    else {
        return Err(bad(format!(
            "ECO {} doesn't list item {part}: eco affect it first",
            e.number
        )));
    };
    let mut rows = rows;
    // An update keeps what it isn't told; removing an absent override is
    // not an error.
    let old = rows.iter().find(|r| r.row == key).map(|r| r.disposition);
    rows.retain(|r| r.row != key);
    if !remove {
        let disposition_of_row = d.over(old)?.ok_or_else(|| {
            Error::new(
                Code::EcoDispositionMissing,
                "a row's override needs --stock, --wip and --field",
            )
            .with("eco", &id)
            .with("item", &part)
            .with("missing", ["stock", "wip", "field"])
        })?;
        rows.push(Row {
            row: key.to_owned(),
            disposition: disposition_of_row,
            effectivity: d.effectivity()?,
        });
        rows.sort_by(|a, b| a.row.cmp(&b.row));
    }
    e.put(Affected::Item {
        item: i,
        disposition,
        effectivity,
        rows,
        notes,
    });
    put(
        session,
        &id,
        &e,
        &format!("ECO {}: a row override", e.number),
    )?;
    Ok(shown(session, &id))
}

pub fn unaffect(
    session: &mut Session,
    eco: &str,
    parts: &[String],
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut e) = current(session, eco, expected)?;
    for p in parts {
        // A part gone from the catalogue is still named by its ID.
        let part = session
            .catalogue()
            .find_part(p)
            .or_else(|_| Id::parse(p, "item"))?;
        if !e.remove(&part) {
            return Err(bad(format!("ECO {} doesn't list {p}", e.number)));
        }
    }
    put(
        session,
        &id,
        &e,
        &format!("ECO {}: parts no longer affected", e.number),
    )?;
    Ok(shown(session, &id))
}

/// Attaches (or with `detach`, detaches) supporting documents.
pub fn documents(
    session: &mut Session,
    eco: &str,
    docs: &[String],
    detach: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut e) = current(session, eco, expected)?;
    for d in docs {
        let doc = session.catalogue().find_document(d)?;
        e.documents.retain(|x| *x != doc);
        if !detach {
            e.documents.push(doc);
        }
    }
    e.documents.sort();
    put(
        session,
        &id,
        &e,
        &format!("ECO {}: supporting documents", e.number),
    )?;
    Ok(shown(session, &id))
}

/// Adds (or with `remove`, removes) change requests it closes.
pub fn closes(
    session: &mut Session,
    eco: &str,
    issues: &[String],
    remove: bool,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut e) = current(session, eco, expected)?;
    for i in issues {
        if !crate::eco::issue_ok(i) {
            return Err(bad(format!(
                "{i:?} isn't an issue: #<number> or <owner>/<repo>#<number>"
            ))
            .with("issue", i));
        }
        e.closes.retain(|x| x != i);
        if !remove {
            e.closes.push(i.clone());
        }
    }
    e.closes.sort();
    put(
        session,
        &id,
        &e,
        &format!("ECO {}: change requests", e.number),
    )?;
    Ok(shown(session, &id))
}

/// Writes a resolution (`rejected` or `cancelled`, with its text), or with
/// no status clears it.
pub fn resolve(
    session: &mut Session,
    eco: &str,
    status: Option<&str>,
    text: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let (id, mut e) = current(session, eco, expected)?;
    e.resolution = match status {
        None => None,
        Some(s) => Some(Resolution {
            status: Resolved::parse(s)
                .ok_or_else(|| bad("a resolution is rejected or cancelled".into()))?,
            text: text
                .filter(|t| !t.is_empty())
                .ok_or_else(|| Error::new(Code::Usage, "a resolution needs --text"))?
                .to_owned(),
        }),
    };
    put(session, &id, &e, &format!("ECO {}: resolution", e.number))?;
    Ok(shown(session, &id))
}

/// [`affect`] with every part the change leaves uncovered against the base
/// (`against`, else the merge-base with the release branch).
pub fn affect_uncovered(
    session: &mut Session,
    eco: &str,
    against: Option<&str>,
    d: &Dispositions,
    expected: Option<&str>,
) -> Result<Value> {
    let b = match crate::coverage::base(session, against)? {
        crate::coverage::Judged::Base(b) => b,
        crate::coverage::Judged::None(why) => {
            return Err(bad(format!(
                "no base to judge coverage against: {why}; give --against REV"
            )));
        }
    };
    let c = crate::coverage::of_session(session, &b, &[])?;
    let parts: Vec<String> = c
        .judged
        .iter()
        .filter(|j| !j.covered())
        .map(|j| j.change.part.to_string())
        .collect();
    if parts.is_empty() {
        let id = session.catalogue().find_eco(eco)?;
        return Ok(shown(session, &id));
    }
    // A deleted part is named by its ID, which `affect` can't find in the
    // catalogue: such parts are entered directly.
    let (gone, here): (Vec<String>, Vec<String>) = parts
        .into_iter()
        .partition(|p| Id::parse(p, "item").is_ok_and(|i| !session.catalogue().holds(&i)));
    let mut expected = expected;
    if !gone.is_empty() {
        let (id, mut e) = current(session, eco, expected)?;
        for g in &gone {
            let gid = Id::parse(g, "item")?;
            let doc = b
                .cat
                .as_ref()
                .is_some_and(|c| c.documents.contains_key(&gid));
            if doc {
                e.put(Affected::Document {
                    document: gid,
                    notes: d.notes.clone(),
                });
            } else {
                e.put(Affected::Item {
                    item: gid,
                    disposition: d.over(None)?,
                    effectivity: d.effectivity()?,
                    rows: Vec::new(),
                    notes: d.notes.clone(),
                });
            }
        }
        put(
            session,
            &id,
            &e,
            &format!("ECO {}: parts deleted in this change", e.number),
        )?;
        // Checked once, before the first write.
        expected = None;
        if here.is_empty() {
            return Ok(shown(session, &id));
        }
    }
    affect(session, eco, &here, d, expected)
}

/// `eco.impact`: for each part the ECO affects, where it is used (an item:
/// `where-used`'s working and released rows; a document: `document
/// where-used`'s items), each parent row with whether that parent has an
/// official release here. Information only: no finding.
pub fn impact(
    session: &mut Session,
    eco: &str,
    within: &[String],
    no_dependents: bool,
) -> Result<Value> {
    let id = session.catalogue().find_eco(eco)?;
    let e = session.catalogue().ecos[&id].clone();
    let releases = crate::release::releases_or_none(session);
    let released: std::collections::BTreeSet<Id> = releases
        .official
        .keys()
        .filter_map(|p| ryupdm::history::record_at(p).map(|(id, _, _)| id))
        .collect();
    let project = json!(session.catalogue().manifest.project);
    let mark = |rows: &Value| -> Value {
        let mut rows = rows.clone();
        if let Some(a) = rows.as_array_mut() {
            for r in a {
                let own = r["catalogue"] == project;
                let rid = r["item"].as_str().and_then(|s| Id::parse(s, "item").ok());
                if own && let Some(rid) = rid {
                    r["released"] = json!(released.contains(&rid));
                }
            }
        }
        rows
    };
    let mut out = Vec::new();
    let mut parents = std::collections::BTreeSet::new();
    // Every affected item's where-used in one search (the bar: 100 items in
    // a second among 100,000).
    let items: Vec<Id> = e
        .affected
        .iter()
        .filter(|a| matches!(a, Affected::Item { .. }))
        .map(|a| a.part().clone())
        .filter(|p| session.catalogue().items.contains_key(p))
        .collect();
    let mut used: BTreeMap<Id, Value> = items
        .iter()
        .cloned()
        .zip(crate::where_used::answers(
            session,
            &items,
            within,
            no_dependents,
            false,
        )?)
        .collect();
    for a in &e.affected {
        let p = a.part().to_string();
        let v = match a {
            Affected::Item { .. } if used.contains_key(a.part()) => {
                used.remove(a.part()).expect("asked above")
            }
            Affected::Document { .. } if session.catalogue().documents.contains_key(a.part()) => {
                let ask = crate::documents::Ask {
                    document: &p,
                    within,
                    no_dependents,
                    working: false,
                };
                crate::documents::where_used(session, &ask)?
            }
            _ => {
                out.push(json!({"part": p, "missing": true}));
                continue;
            }
        };
        for r in v["working"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(v["released"].as_array().into_iter().flatten())
        {
            parents.insert(format!(
                "{}:{}",
                r["catalogue"].as_str().unwrap_or(""),
                r["item"].as_str().unwrap_or("")
            ));
        }
        out.push(json!({
            "part": p,
            "kind": if matches!(a, Affected::Document { .. }) { "document" } else { "item" },
            "number": v["number"],
            "working": mark(&v["working"]),
            "released": mark(&v["released"]),
            "problems": v["problems"],
        }));
    }
    Ok(
        json!({"schema": crate::OUTPUT_SCHEMA, "eco": id, "number": e.number, "affected": out, "parents": parents.len()}),
    )
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::eco::{Dispose, Disposition, Eco, Effectivity};
    use std::collections::BTreeMap;

    pub(crate) fn iid(s: &str) -> Id {
        Id::parse(s, "item").unwrap()
    }

    /// A catalogue with items A-1 (0000000000001) and A-2 (0000000000002),
    /// and `eco` as ECO e000000000001.
    pub(crate) fn with(eco: &Eco) -> BTreeMap<String, Vec<u8>> {
        let mut f =
            crate::load::tests::files(&[("0000000000001", "A-1"), ("0000000000002", "A-2")]);
        f.insert(
            crate::ids::eco_path(&Id::parse("e000000000001", "eco").unwrap()),
            eco.to_text().into_bytes(),
        );
        f
    }

    #[test]
    fn an_ecos_file_faults_name_it() {
        let mut e = Eco::new("ECO-00001", "T");
        e.put_item(
            &iid("0000000000001"),
            Some(Disposition::all(Dispose::Scrap)),
            Some(Effectivity::Immediate),
        );
        e.put_item(&iid("0000000000002"), None, None);
        e.put_item(
            &iid("0000000000099"),
            Some(Disposition::all(Dispose::Scrap)),
            Some(Effectivity::Immediate),
        );
        e.documents
            .push(Id::parse("d000000000001", "document").unwrap());
        let f = with(&e);
        let cat = Catalogue::load(&f).unwrap();
        let found: Vec<(Code, String)> = judge(&f, &cat)
            .iter()
            .map(|x| {
                (
                    x.error.code,
                    x.error.details["pointer"].as_str().unwrap_or("").to_owned(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (Code::EcoDispositionMissing, "/affected/1".to_owned()),
                (Code::EcoAffectedMissing, "/affected/2".to_owned()),
                (Code::DocumentMissing, "/documents/0".to_owned()),
            ]
        );
        assert!(judge(&f, &cat).iter().all(|x| x.is_error()));
        let all = crate::judge::all(&f, &cat, &Default::default());
        assert!(all.iter().any(|x| x.error.code == Code::EcoAffectedMissing));
    }

    fn session() -> (tempfile::TempDir, Session) {
        let d = tempfile::tempdir().unwrap();
        crate::server::init(d.path(), None).unwrap();
        let mut s = Session::open(d.path()).unwrap();
        for n in ["A-1", "A-2"] {
            crate::items::create(&mut s, Default::default(), Some(n.into()), None, None).unwrap();
        }
        (d, s)
    }

    #[test]
    fn open_ecos_without_eco_rules_read_nothing() {
        let (_d, mut s) = session();
        create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap();
        OPEN_READS.with(|r| r.set(0));
        let l = list(&mut s, &ListAsk::default()).unwrap();
        assert_eq!(l["count"], 1);
        assert!(l["ecos"][0].get("approval").is_none());
        let id = l["ecos"][0]["id"].as_str().unwrap().to_owned();
        assert!(show(&mut s, &id).unwrap().get("approval").is_none());
        assert_eq!(
            OPEN_READS.with(|r| r.get()),
            0,
            "no ECO rule at the tip: no ECO file read (#1222)"
        );
    }

    #[test]
    fn ecos_are_created_edited_listed_and_removed() {
        unsafe { std::env::set_var(crate::ids::SEED_VAR, "test") };
        let (_d, mut s) = session();
        let made = create(
            &mut s,
            New {
                title: Some("Thicker bracket".into()),
                priority: Some("high".into()),
                ..Default::default()
            },
            None,
            Some(String::new()),
            None,
        )
        .unwrap();
        assert_eq!(made["eco"]["number"], "ECO-00001");
        assert_eq!(made["eco"]["priority"], "high");
        assert_eq!(made["state"], "open");
        let id = made["eco"]["id"].as_str().unwrap().to_owned();
        assert!(!s.catalogue().holds(&Id::parse(&id, "eco").unwrap()));
        let second = create(
            &mut s,
            New {
                title: Some("Label".into()),
                ..Default::default()
            },
            None,
            Some(String::new()),
            None,
        )
        .unwrap();
        assert_eq!(second["eco"]["number"], "ECO-00002");
        assert_eq!(second["eco"]["priority"], "medium");
        let e = edit(
            &mut s,
            "ECO-00001",
            New {
                change_type: Some("corrective".into()),
                reason_category: Some("defect".into()),
                reason: Some("Cracks".into()),
                ..Default::default()
            },
            vec![],
            None,
        )
        .unwrap();
        assert_eq!(
            e["eco"]["reason"],
            json!({"category": "defect", "text": "Cracks"})
        );
        let e = edit(
            &mut s,
            &id,
            New::default(),
            vec!["reason".into(), "change_type".into()],
            None,
        )
        .unwrap();
        assert!(e["eco"].get("reason").is_none());
        let bad = edit(
            &mut s,
            &id,
            New {
                priority: Some("urgent".into()),
                ..Default::default()
            },
            vec![],
            None,
        )
        .unwrap_err();
        assert_eq!(bad.code, Code::InvalidParam);
        let l = list(
            &mut s,
            &ListAsk {
                priority: Some("high".into()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(l["count"], 1);
        assert_eq!(l["ecos"][0]["number"], "ECO-00001");
        assert_eq!(l["schema"], 1);
        remove(&mut s, "ECO-00002", None).unwrap();
        assert_eq!(
            show(&mut s, "ECO-00002").unwrap_err().code,
            Code::EcoNotFound
        );
        let stale = edit(
            &mut s,
            &id,
            New::default(),
            vec![],
            Some("0".repeat(32).as_str()),
        )
        .unwrap_err();
        assert_eq!(stale.code, Code::Conflict);
    }

    #[test]
    fn entries_are_added_overridden_and_removed() {
        let (_d, mut s) = session();
        let id = create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        // A first entry needs its dispositions and effectivity.
        let e = affect(&mut s, &id, &["A-1".into()], &Dispositions::default(), None).unwrap_err();
        assert_eq!(e.code, Code::EcoDispositionMissing);
        let d = Dispositions {
            stock: Some("use_as_is".into()),
            wip: Some("rework".into()),
            field: Some("use_as_is".into()),
            effectivity: Some("date:2026-12-01".into()),
            notes: None,
        };
        let v = affect(&mut s, &id, &["A-1".into(), "A-2".into()], &d, None).unwrap();
        let a1 = s.catalogue().find_part("A-1").unwrap().to_string();
        let of = |v: &Value| -> Value {
            v["eco"]["affected"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["item"] == a1.as_str())
                .unwrap()
                .clone()
        };
        assert_eq!(v["eco"]["affected"].as_array().unwrap().len(), 2);
        // An update keeps what it isn't told.
        let v = affect(
            &mut s,
            &id,
            &["A-1".into()],
            &Dispositions {
                stock: Some("scrap".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(
            of(&v)["disposition"],
            json!({"stock": "scrap", "wip": "rework", "field": "use_as_is"})
        );
        assert_eq!(of(&v)["effectivity"], json!({"date": "2026-12-01"}));
        let r = row(&mut s, &id, "A-1", "own:8x2m4c1pk3v9q", &d, false, None).unwrap();
        assert_eq!(of(&r)["rows"][0]["row"], "own:8x2m4c1pk3v9q");
        let r = row(
            &mut s,
            &id,
            "A-1",
            "own:8x2m4c1pk3v9q",
            &Dispositions::default(),
            true,
            None,
        )
        .unwrap();
        assert!(of(&r).get("rows").is_none());
        let u = unaffect(&mut s, &id, &["A-2".into()], None).unwrap();
        assert_eq!(u["eco"]["affected"].as_array().unwrap().len(), 1);
        assert_eq!(
            unaffect(&mut s, &id, &["A-2".into()], None)
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
        assert_eq!(
            affect(&mut s, &id, &["Z-9".into()], &d, None)
                .unwrap_err()
                .code,
            Code::ItemNotFound
        );
        let c = closes(&mut s, &id, &["#12".into(), "acme/w#3".into()], false, None).unwrap();
        assert_eq!(c["eco"]["closes"], json!(["#12", "acme/w#3"]));
        assert_eq!(
            closes(&mut s, &id, &["12".into()], false, None)
                .unwrap_err()
                .code,
            Code::InvalidParam
        );
        let v = resolve(&mut s, &id, Some("cancelled"), Some("Superseded"), None).unwrap();
        assert_eq!(v["state"], "cancelled");
        let v = resolve(&mut s, &id, None, None, None).unwrap();
        assert_eq!(v["state"], "open", "no status clears the resolution");
    }

    /// #1322: `eco show` gives an own BOM row's child, by number, and its
    /// quantity, so a reader names the row a person knows.
    #[test]
    fn a_row_is_shown_with_its_child_and_quantity() {
        let (_d, mut s) = session();
        crate::bom::add(
            &mut s,
            "A-1",
            crate::bom::LineFields {
                child: Some("A-2".into()),
                quantity: Some("4".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let a1 = s.catalogue().find_part("A-1").unwrap();
        let line = s.catalogue().items[&a1].bom[0].line.to_string();
        let id = create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let d = Dispositions {
            stock: Some("use_as_is".into()),
            wip: Some("rework".into()),
            field: Some("use_as_is".into()),
            effectivity: Some("immediate".into()),
            notes: None,
        };
        affect(&mut s, &id, &["A-1".into()], &d, None).unwrap();
        let key = format!("own:{line}");
        row(&mut s, &id, "A-1", &key, &d, false, None).unwrap();
        let v = show(&mut s, &id).unwrap();
        let r = &v["affected"][0]["rows"][0];
        assert_eq!(
            (&r["row"], &r["child"], &r["quantity"]),
            (&json!(key), &json!("A-2"), &json!("4")),
            "{v}"
        );
    }

    /// #1233: a BOM row has no notes of its own, so `eco row` refuses
    /// them rather than dropping them, and writes nothing.
    #[test]
    fn a_rows_notes_are_refused() {
        let (_d, mut s) = session();
        let id = create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let d = Dispositions {
            stock: Some("use_as_is".into()),
            wip: Some("rework".into()),
            field: Some("use_as_is".into()),
            effectivity: Some("date:2026-12-01".into()),
            notes: Some("the entry's own".into()),
        };
        affect(&mut s, &id, &["A-1".into()], &d, None).unwrap();
        let before = s.revision();
        let with_notes = Dispositions {
            notes: Some("rework the old batch first".into()),
            ..d.clone()
        };
        let e = row(
            &mut s,
            &id,
            "A-1",
            "own:8x2m4c1pk3v9q",
            &with_notes,
            false,
            None,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidParam, "{e:?}");
        assert!(e.message.contains("eco affect"), "{}", e.message);
        assert_eq!(s.revision(), before, "nothing written");
        // Without notes the same row is taken.
        let without = Dispositions { notes: None, ..d };
        row(
            &mut s,
            &id,
            "A-1",
            "own:8x2m4c1pk3v9q",
            &without,
            false,
            None,
        )
        .unwrap();
    }

    #[test]
    fn uncovered_needs_a_base() {
        let (_d, mut s) = session();
        let id = create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let e = affect_uncovered(&mut s, &id, None, &Dispositions::default(), None).unwrap_err();
        assert_eq!(e.code, Code::InvalidParam);
        assert!(
            e.message.contains("not in a Git repository"),
            "{}",
            e.message
        );
    }

    #[test]
    fn a_deleted_released_item_is_a_warning() {
        let mut e = Eco::new("ECO-00001", "T");
        e.put_item(
            &iid("0000000000099"),
            Some(Disposition::all(Dispose::Scrap)),
            Some(Effectivity::Immediate),
        );
        let mut f = with(&e);
        let cat = Catalogue::load(&f).unwrap();
        assert!(judge(&f, &cat).iter().all(|x| x.is_error()));
        // Its release records stay when a released item is deleted.
        f.insert("releases/0000000000099/A.json".into(), b"{}".to_vec());
        let cat = Catalogue::load(&f).unwrap();
        let found = judge(&f, &cat);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].error.code, Code::EcoAffectedMissing);
        assert!(!found[0].is_error());
    }

    #[test]
    fn impact_is_where_what_it_affects_is_used() {
        let (_d, mut s) = session();
        let a1 = s.catalogue().find("A-1").unwrap();
        crate::bom::add(
            &mut s,
            "A-2",
            crate::bom::LineFields {
                child: Some(a1.to_string()),
                quantity: Some("2".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let id = create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let d = Dispositions {
            stock: Some("scrap".into()),
            wip: Some("scrap".into()),
            field: Some("use_as_is".into()),
            effectivity: Some("immediate".into()),
            notes: None,
        };
        affect(&mut s, &id, &["A-1".into()], &d, None).unwrap();
        let v = impact(&mut s, &id, &[], true).unwrap();
        assert_eq!(v["schema"], 1);
        let parents = &v["affected"][0]["working"];
        assert_eq!(parents[0]["number"], "A-2");
        assert_eq!(parents[0]["via"], "own");
        assert_eq!(v["parents"], 1);
    }

    #[test]
    fn an_items_ecos_are_named_and_its_history_listed() {
        let (_d, mut s) = session();
        let id = create(
            &mut s,
            New {
                title: Some("T".into()),
                ..Default::default()
            },
            Some("ECO-1".into()),
            None,
            None,
        )
        .unwrap()["eco"]["id"]
            .as_str()
            .unwrap()
            .to_owned();
        let d = Dispositions {
            stock: Some("scrap".into()),
            wip: Some("scrap".into()),
            field: Some("scrap".into()),
            effectivity: Some("immediate".into()),
            notes: None,
        };
        affect(&mut s, &id, &["A-1".into()], &d, None).unwrap();
        assert_eq!(
            crate::items::show(&mut s, "A-1").unwrap()["ecos"],
            json!([id])
        );
        assert!(
            crate::items::show(&mut s, "A-2")
                .unwrap()
                .get("ecos")
                .is_none(),
            "only when there are any"
        );
        let h = crate::items::history(&mut s, "A-1").unwrap();
        assert_eq!(h["implemented"], json!([]), "none on a release branch here");
        assert_eq!(h["open"][0]["number"], "ECO-1");
    }

    #[test]
    fn where_used_of_many_items_is_each_ones() {
        let (_d, mut s) = session();
        let a1 = s.catalogue().find("A-1").unwrap();
        let a2 = s.catalogue().find("A-2").unwrap();
        crate::bom::add(
            &mut s,
            "A-2",
            crate::bom::LineFields {
                child: Some(a1.to_string()),
                quantity: Some("2".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        let one = |s: &mut Session, item: &str| {
            let ask = crate::where_used::Ask {
                item,
                within: &[],
                no_dependents: true,
                working: false,
            };
            crate::where_used::answer(s, &ask).unwrap()
        };
        let each = vec![one(&mut s, "A-1"), one(&mut s, "A-2"), one(&mut s, "A-1")];
        let many =
            crate::where_used::answers(&mut s, &[a1.clone(), a2, a1], &[], true, false).unwrap();
        assert_eq!(many, each);
        assert_eq!(many[0]["working"].as_array().unwrap().len(), 1);
    }
}
