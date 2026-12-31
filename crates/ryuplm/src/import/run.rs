//! `import run` (design 734): rows matched to items by `(import, key)`,
//! new keys made items, unchanged rows skipped by their digest, changed
//! fields settled three ways, BOM rows made own lines, rows gone from the
//! source reported and never deleted. Planned as a pure function over the
//! catalogue, then written through `write::commit`.

use super::history::Legacy;
use super::mapping::{Mapping, Numbers};
use super::records::Mapped;
use crate::error::{Code, Error, Result};
use crate::fault::Fault;
use crate::id::Id;
use crate::item::Item;
use crate::load::Catalogue;
use crate::session::Session;
use crate::source::Source;
use ryupdm::config::Config;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

pub const SCHEMA: u64 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Prefer {
    Source,
    Catalogue,
}

impl Prefer {
    pub fn parse(s: &str) -> Result<Prefer> {
        match s {
            "source" => Ok(Prefer::Source),
            "catalogue" => Ok(Prefer::Catalogue),
            _ => Err(Error::new(Code::Usage, "--prefer is source or catalogue")),
        }
    }
}

/// One BOM line an import made: the child's key, the find number, the
/// line's ID on the parent, and its quantity at the last import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProvLine {
    pub child: String,
    pub find: Option<String>,
    pub line: Id,
    pub quantity: String,
}

/// `source.<import>` on an item (Decision 6).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Provenance {
    pub key: String,
    pub digest: String,
    pub values: BTreeMap<String, Value>,
    pub lines: Vec<ProvLine>,
    /// A history import's legacy revisions as stored
    /// (`{label, date?, state?, change?, author?, values, extra?}`), and
    /// the carried one's label (design 935).
    pub revisions: Vec<Value>,
    pub carried: Option<String>,
}

impl Provenance {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"key": self.key, "digest": self.digest, "values": self.values});
        if !self.lines.is_empty() {
            v["lines"] = self
                .lines
                .iter()
                .map(|l| {
                    let mut x =
                        json!({"child": l.child, "line": l.line.as_str(), "quantity": l.quantity});
                    if let Some(f) = &l.find {
                        x["find"] = json!(f);
                    }
                    x
                })
                .collect();
        }
        if !self.revisions.is_empty() {
            v["revisions"] = Value::Array(self.revisions.clone());
        }
        if let Some(c) = &self.carried {
            v["carried"] = json!(c);
        }
        v
    }

    /// `source.<name>` of item `id`, or `invalid_document` at its pointer.
    pub fn of(id: &Id, item: &Item, name: &str) -> Result<Option<Provenance>> {
        let Some(v) = item.source.get(name) else {
            return Ok(None);
        };
        let bad = || {
            ryu_doc::files::invalid(
                &format!("/source/{name}"),
                "provenance is {key, digest, values, lines?, revisions?, carried?}",
            )
            .with("item", id)
        };
        let o = v.as_object().ok_or_else(bad)?;
        let text = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
        let values = o.get("values").and_then(Value::as_object).ok_or_else(bad)?;
        let mut lines = Vec::new();
        for l in o
            .get("lines")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let lt = |k: &str| l.get(k).and_then(Value::as_str).map(str::to_owned);
            lines.push(ProvLine {
                child: lt("child").ok_or_else(bad)?,
                find: lt("find"),
                line: lt("line")
                    .and_then(|s| Id::parse(&s, "line").ok())
                    .ok_or_else(bad)?,
                quantity: lt("quantity").ok_or_else(bad)?,
            });
        }
        let mut revisions = Vec::new();
        match o.get("revisions") {
            None => {}
            Some(Value::Array(list)) => {
                for (i, r) in list.iter().enumerate() {
                    if !r.get("label").is_some_and(Value::is_string)
                        || !r.get("values").is_some_and(Value::is_object)
                    {
                        return Err(ryu_doc::files::invalid(
                            &format!("/source/{name}/revisions/{i}"),
                            "a revision is {label, date?, state?, change?, author?, values, extra?}",
                        )
                        .with("item", id));
                    }
                    revisions.push(r.clone());
                }
            }
            Some(_) => return Err(bad()),
        }
        let carried = text("carried");
        if let Some(c) = &carried
            && !revisions.iter().any(|r| r["label"] == json!(c))
        {
            return Err(ryu_doc::files::invalid(
                &format!("/source/{name}/carried"),
                "carried names one of the revisions",
            )
            .with("item", id));
        }
        Ok(Some(Provenance {
            key: text("key").ok_or_else(bad)?,
            digest: text("digest").ok_or_else(bad)?,
            values: values.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
            lines,
            revisions,
            carried,
        }))
    }
}

/// BLAKE3 over the mapped values and the unmapped ones, 64 hex digits.
pub fn digest(values: &BTreeMap<String, Value>, extra: &BTreeMap<String, String>) -> String {
    let mut h = blake3::Hasher::new();
    h.update(b"ryuplm.import.1\0");
    h.update(crate::canonical::to_string(&json!({"extra": extra, "values": values})).as_bytes());
    h.finalize().to_hex().to_string()
}

/// [`digest`], with a history key's revisions and carried label in it
/// (design 935), so an unchanged history writes nothing. Without a
/// history it is [`digest`], so 0.C's digests don't move.
pub fn digest_of(
    values: &BTreeMap<String, Value>,
    extra: &BTreeMap<String, String>,
    history: Option<&Legacy>,
) -> String {
    let Some(h) = history else {
        return digest(values, extra);
    };
    let mut x = blake3::Hasher::new();
    x.update(b"ryuplm.import.history.1\0");
    x.update(
        crate::canonical::to_string(&json!({"carried": h.carried, "extra": extra,
            "revisions": h.json(), "values": values}))
        .as_bytes(),
    );
    x.finalize().to_hex().to_string()
}

/// The other history import whose revisions `item` holds, if any.
fn other_history<'a>(item: &'a Item, name: &str) -> Option<&'a str> {
    item.source
        .iter()
        .find(|(k, v)| *k != name && v.get("revisions").is_some())
        .map(|(k, _)| k.as_str())
}

/// `import_missing` for each revision `stored` holds that the source's
/// history `h` no longer has.
fn gone_revisions(id: &Id, key: &str, stored: &[Value], h: &Legacy, t: &mut Tally) {
    for s in stored {
        let label = s["label"].as_str().unwrap_or_default();
        if !h.revisions.iter().any(|r| r.label == label) {
            t.missing.push(
                Fault::warning(
                    Code::ImportMissing,
                    format!(
                        "item {id}: revision {label:?} of key {key:?} is no longer in the source; it stays"
                    ),
                )
                .with("item", id)
                .with("key", key)
                .with("revision", label)
                .to_json(),
            );
        }
    }
}

/// The item's value for target `t`, as a mapping's values hold it.
pub fn current(item: &Item, t: &str) -> Option<Value> {
    let s = |x: &Option<String>| x.clone().map(Value::from);
    match t {
        "number" => Some(json!(item.number)),
        "name" => s(&item.name),
        "description" => s(&item.description),
        "unit" => s(&item.unit),
        "make_buy" => s(&item.make_buy),
        "class" => s(&item.class),
        "aml" => (!item.aml.is_empty()).then(|| Value::Array(item.aml.clone())),
        "cost" => item.cost.as_deref().map(crate::cost::Cost::to_json),
        _ if t.starts_with("compliance.") => item
            .compliance
            .get(&t["compliance.".len()..])
            .map(crate::compliance::Declaration::to_json),
        _ => t
            .strip_prefix("properties.")
            .and_then(|p| item.properties.get(p).cloned()),
    }
}

/// Sets target `t` of `item` to `v` (`None` clears it; a number is never
/// cleared, and changes through `renumber`, keeping the old one).
pub fn set(item: &mut Item, t: &str, v: Option<&Value>) -> Result<()> {
    let s = || v.and_then(Value::as_str).map(str::to_owned);
    match t {
        "number" => {
            if let Some(n) = s()
                && n != item.number
            {
                item.renumber(&n)?;
            }
        }
        "name" => item.name = s(),
        "description" => item.description = s(),
        "unit" => item.unit = s(),
        "make_buy" => item.make_buy = s(),
        "class" => item.class = s(),
        "aml" => item.aml = v.and_then(Value::as_array).cloned().unwrap_or_default(),
        _ => {
            let p = t.strip_prefix("properties.").expect("a mapped target");
            match v {
                Some(x) => {
                    item.properties.insert(p.to_owned(), x.clone());
                }
                None => {
                    item.properties.remove(p);
                }
            }
        }
    }
    Ok(())
}

/// The regulations any AML entry of `x` declares.
fn aml_regs(x: Option<&Value>) -> BTreeSet<String> {
    x.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("compliance")?.as_object())
        .flat_map(|o| o.keys().cloned())
        .collect()
}

/// The catalogue's value `c` of target `t` as the import sees it
/// (Decision 17): a declaration or cost restricted to the parts the
/// base or the source names; AML entries' declarations without
/// evidence and notes, under the regulations the base or the source
/// declares. Anything else as it is.
fn seen(t: &str, c: Value, b: Option<&Value>, n: Option<&Value>) -> Value {
    let parts = |x: Option<&Value>| -> BTreeSet<String> {
        x.and_then(Value::as_object)
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    if t == "cost" || t.starts_with("compliance.") {
        let keep: BTreeSet<String> = parts(b).into_iter().chain(parts(n)).collect();
        return match c {
            Value::Object(o) => {
                Value::Object(o.into_iter().filter(|(k, _)| keep.contains(k)).collect())
            }
            other => other,
        };
    }
    if t != "aml" {
        return c;
    }
    let regs: BTreeSet<String> = aml_regs(b).into_iter().chain(aml_regs(n)).collect();
    let Value::Array(list) = c else { return c };
    Value::Array(
        list.into_iter()
            .map(|mut e| {
                if let Some(o) = e.as_object_mut()
                    && let Some(Value::Object(dc)) = o.remove("compliance")
                {
                    let kept: Map<String, Value> = dc
                        .into_iter()
                        .filter(|(r, _)| regs.contains(r))
                        .map(|(r, mut d)| {
                            if let Some(x) = d.as_object_mut() {
                                x.remove("evidence");
                                x.remove("notes");
                            }
                            (r, d)
                        })
                        .collect();
                    if !kept.is_empty() {
                        o.insert("compliance".into(), Value::Object(kept));
                    }
                }
                e
            })
            .collect(),
    )
}

/// Whether the item's declaration under `compliance.<reg>` cites
/// evidence or carries notes: what an import never carries.
fn cited(item: &Item, t: &str) -> bool {
    t.strip_prefix("compliance.")
        .and_then(|r| item.compliance.get(r))
        .is_some_and(|d| !d.evidence.is_empty() || d.notes.is_some())
}

/// Takes the source's `n` for a declaration or cost: the parts the base
/// or the source names replaced, every other part kept. A status that
/// isn't `exempt` drops exemptions, one that isn't `contains` drops
/// substances; no status (or no amount) clears it.
fn set_partial(item: &mut Item, t: &str, b: Option<&Value>, n: Option<&Value>) -> Result<()> {
    let names = |x: Option<&Value>| -> Vec<String> {
        x.and_then(Value::as_object)
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    let mut o = current(item, t)
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for k in names(b).into_iter().chain(names(n)) {
        o.remove(&k);
    }
    if let Some(Value::Object(m)) = n {
        for (k, x) in m {
            o.insert(k.clone(), x.clone());
        }
    }
    if t == "cost" {
        item.cost = match o.contains_key("amount") {
            true => Some(Box::new(crate::cost::Cost::from_json(
                &Value::Object(o),
                "/cost",
            )?)),
            false => None,
        };
        return Ok(());
    }
    let reg = &t["compliance.".len()..];
    match o.get("status").and_then(Value::as_str).map(str::to_owned) {
        None => {
            item.compliance.remove(reg);
        }
        Some(s) => {
            if s != "exempt" {
                o.remove("exemptions");
            }
            if s != "contains" {
                o.remove("substances");
            }
            let d = crate::compliance::Declaration::from_json(
                &Value::Object(o),
                &format!("/compliance/{reg}"),
            )?;
            item.compliance.insert(reg.to_owned(), d);
        }
    }
    Ok(())
}

/// Takes the source's AML list `n`, carrying from the catalogue's
/// entries (by manufacturer and MPN) each declaration's evidence and
/// notes, and whole declarations under regulations neither the base nor
/// the source declares.
fn set_aml(item: &mut Item, b: Option<&Value>, n: Option<&Value>) {
    let regs: BTreeSet<String> = aml_regs(b).into_iter().chain(aml_regs(n)).collect();
    let old = std::mem::take(&mut item.aml);
    let key = |e: &Value| (e["manufacturer"].clone(), e["mpn"].clone());
    let mut list: Vec<Value> = n.and_then(Value::as_array).cloned().unwrap_or_default();
    for e in list.iter_mut() {
        let Some(was) = old.iter().find(|o| key(o) == key(e)) else {
            continue;
        };
        let Some(Value::Object(wc)) = was.get("compliance") else {
            continue;
        };
        let Some(o) = e.as_object_mut() else { continue };
        let mut dc = o
            .remove("compliance")
            .and_then(|c| c.as_object().cloned())
            .unwrap_or_default();
        for (r, wd) in wc {
            match dc.get_mut(r) {
                Some(Value::Object(nd)) => {
                    for k in ["evidence", "notes"] {
                        if let Some(x) = wd.get(k) {
                            nd.insert(k.to_owned(), x.clone());
                        }
                    }
                }
                Some(_) => {}
                None if !regs.contains(r) => {
                    dc.insert(r.clone(), wd.clone());
                }
                None => {}
            }
        }
        if !dc.is_empty() {
            o.insert("compliance".into(), Value::Object(dc));
        }
    }
    item.aml = list;
}

/// Sets target `t` to the source's `n`, its base `b`: declarations and
/// costs part by part, the AML list with what the catalogue added kept,
/// anything else as [`set`].
fn put(item: &mut Item, t: &str, b: Option<&Value>, n: Option<&Value>) -> Result<()> {
    if t == "cost" || t.starts_with("compliance.") {
        set_partial(item, t, b, n)
    } else if t == "aml" {
        set_aml(item, b, n);
        Ok(())
    } else {
        set(item, t, n)
    }
}

/// Where a BOM row puts its child: (parent, child key, find number).
type Place = (Id, String, Option<String>);

/// What a run decided, to report.
#[derive(Default)]
struct Tally {
    created: Vec<Value>,
    adopted: Vec<Value>,
    updated: Vec<Value>,
    unchanged: usize,
    conflicts: Vec<Value>,
    missing: Vec<Value>,
    lines_added: Vec<Value>,
    lines_changed: Vec<Value>,
    lines_unchanged: usize,
    /// The lines this run placed, (parent, child key, find), with the
    /// quantity and designators of the row that placed each.
    placed: BTreeMap<Place, (String, Option<String>)>,
}

/// What the three-way rule (Decision 7) makes of one value: `Take` sets
/// the source's, `Keep` leaves the catalogue's (either way the base
/// becomes the source's), `Conflict` leaves the value and the base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Settled {
    Take,
    Keep,
    Conflict,
}

/// The rule for base `b`, the catalogue's `c` and the source's `n`.
pub fn settle(
    b: Option<&Value>,
    c: Option<&Value>,
    n: Option<&Value>,
    prefer: Option<Prefer>,
) -> Settled {
    if n == b {
        Settled::Keep
    } else if c == b {
        Settled::Take
    } else if c == n {
        Settled::Keep
    } else {
        match prefer {
            Some(Prefer::Source) => Settled::Take,
            Some(Prefer::Catalogue) => Settled::Keep,
            None => Settled::Conflict,
        }
    }
}

/// An `import_conflict` warning, with all three values.
#[allow(clippy::too_many_arguments)]
fn conflict(
    id: &Id,
    key: &str,
    row: u64,
    field: &str,
    b: Option<&Value>,
    c: Option<&Value>,
    n: Option<&Value>,
) -> Value {
    Fault::warning(Code::ImportConflict, format!("item {id}: {field} changed in the source and in the catalogue; --prefer source|catalogue, or edit it"))
        .with("item", id)
        .with("key", key)
        .with("row", row)
        .with("field", field)
        .with("base", b)
        .with("catalogue", c)
        .with("source", n)
        .to_json()
}

/// The rule over every target `base` or `new` names: changes `item`,
/// returns the values to store as the new base and the fields changed,
/// and adds each conflict to `conflicts`.
#[allow(clippy::too_many_arguments)]
fn three_way(
    id: &Id,
    item: &mut Item,
    key: &str,
    row: u64,
    base: &BTreeMap<String, Value>,
    new: &BTreeMap<String, Value>,
    prefer: Option<Prefer>,
    conflicts: &mut Vec<Value>,
) -> Result<(BTreeMap<String, Value>, Vec<String>)> {
    let targets: BTreeSet<&String> = base.keys().chain(new.keys()).collect();
    let mut stored = BTreeMap::new();
    let mut changed = Vec::new();
    for t in targets {
        let (b, n) = (base.get(t), new.get(t));
        let c = current(item, t).map(|c| seen(t, c, b, n));
        let mut settled = settle(b, c.as_ref(), n, prefer);
        // A source that stops declaring never drops a citation silently:
        // a conflict, unless --prefer says which side wins.
        if settled == Settled::Take && n.is_none() && cited(item, t) {
            settled = match prefer {
                None => Settled::Conflict,
                Some(Prefer::Catalogue) => Settled::Keep,
                Some(Prefer::Source) => Settled::Take,
            };
        }
        let keep = match settled {
            Settled::Take => {
                if c.as_ref() != n {
                    put(item, t, b, n)?;
                    changed.push(t.clone());
                }
                n
            }
            Settled::Keep => n,
            Settled::Conflict => {
                conflicts.push(conflict(id, key, row, t, b, c.as_ref(), n));
                b
            }
        };

        if let Some(x) = keep {
            stored.insert(t.clone(), x.clone());
        }
    }
    Ok((stored, changed))
}

/// What a run plans: every item it changes or makes, and the report.
pub struct Outcome {
    pub items: BTreeMap<Id, Item>,
    pub report: Value,
    /// Per scheme `assign` used: `{scheme, template, count, floor}`, what
    /// a ledger catalogue's run asks the ledger for (`would_reserve`).
    pub assign: Vec<Value>,
}

fn row_json(id: &Id, item: &Item, r: &Mapped) -> Value {
    json!({"item": id, "number": item.number, "key": r.record.key, "row": r.record.at})
}

pub fn plan(
    src: &dyn Source,
    cat: &Catalogue,
    config: &Config,
    m: &Mapping,
    rows: &[Mapped],
    prefer: Option<Prefer>,
    limit: usize,
) -> Result<Outcome> {
    plan_with(src, cat, config, m, rows, prefer, limit, &BTreeMap::new())
}

/// [`plan`] with `given`: numbers the ledger handed out, by scheme, used in
/// order for the items `assign` creates instead of the local sequence.
/// `conflict` when a scheme needs more than were given.
#[allow(clippy::too_many_arguments)]
pub fn plan_with(
    src: &dyn Source,
    cat: &Catalogue,
    config: &Config,
    m: &Mapping,
    rows: &[Mapped],
    prefer: Option<Prefer>,
    limit: usize,
    given: &BTreeMap<String, Vec<String>>,
) -> Result<Outcome> {
    let name = m.name.as_str();
    // The items this import made before, by key.
    let mut by_key: BTreeMap<String, Id> = BTreeMap::new();
    let mut prov: BTreeMap<Id, Provenance> = BTreeMap::new();
    for (id, item) in &cat.items {
        if let Some(p) = Provenance::of(id, item, name)? {
            if !p.key.is_empty() {
                by_key.insert(p.key.clone(), id.clone());
            }
            prov.insert(id.clone(), p);
        }
    }
    // The items this import hasn't touched, by current number in ID order:
    // what a new key may adopt (Decision 9), looked up once per row rather
    // than by a scan of the catalogue.
    let mut untouched: BTreeMap<&str, Vec<&Id>> = BTreeMap::new();
    for (id, item) in &cat.items {
        if !item.source.contains_key(name) {
            untouched.entry(item.number.as_str()).or_default().push(id);
        }
    }
    // Items with records keep their carried label (design 935).
    let released = super::history::released(src)?;
    // Rows reaching an item another history import holds.
    let mut refused: Vec<super::rows::Refusal> = Vec::new();
    let one_history = |id: &Id, r: &Mapped, refused: &mut Vec<super::rows::Refusal>| {
        let other = r
            .history
            .as_ref()
            .and_then(|_| other_history(&cat.items[id], name))?;
        refused.push(super::rows::Refusal::at(
            r.record.at,
            Some(m.key.as_str()),
            format!("item {id} holds import {other}'s revisions; an item takes one history"),
        ));
        Some(())
    };
    let mut work: BTreeMap<Id, Item> = BTreeMap::new();
    let mut t = Tally::default();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut taken: BTreeSet<String> = cat
        .items
        .keys()
        .chain(cat.documents.keys())
        .chain(cat.ecos.keys())
        .map(|i| i.as_str().to_owned())
        .collect();
    let mut seqs: BTreeMap<String, (ryupdm::config::Template, u64, u64, usize)> = BTreeMap::new();
    for r in rows {
        let key = &r.record.key;
        if !seen.insert(key.clone()) {
            continue; // a BOM's later row for the same item: its line only
        }
        let new_digest = digest_of(&r.values, &r.extra, r.history.as_ref());
        if let Some(id) = by_key.get(key).cloned() {
            if one_history(&id, r, &mut refused).is_some() {
                continue;
            }
            let p = prov.get_mut(&id).expect("indexed with its provenance");
            if let Some(h) = &r.history {
                gone_revisions(&id, key, &p.revisions, h, &mut t);
            }
            if p.digest == new_digest {
                t.unchanged += 1;
                continue;
            }
            let mut item = work
                .remove(&id)
                .unwrap_or_else(|| Item::clone(&cat.items[&id]));
            let (stored, changed) = three_way(
                &id,
                &mut item,
                key,
                r.record.at,
                &p.values,
                &r.values,
                prefer,
                &mut t.conflicts,
            )?;
            p.values = stored;
            if let Some(h) = &r.history {
                p.revisions = super::history::merged(&p.revisions, &h.json());
                if !released.contains(&id) {
                    p.carried = h.carried.clone();
                }
            }
            p.digest = digest_of(&p.values, &r.extra, r.history.as_ref());
            set_extra(&mut item, name, &r.extra);
            item.source.insert(name.to_owned(), p.to_json());
            if item != *cat.items[&id] {
                let mut v = row_json(&id, &item, r);
                v["fields"] = json!(changed);
                t.updated.push(v);
            } else {
                t.unchanged += 1;
            }
            work.insert(id, item);
            continue;
        }
        // A key this import hasn't seen: adopt an untouched item holding
        // its number (Decision 9), or make one.
        let number = r.values.get("number").and_then(Value::as_str);
        let adopt = match (&m.numbers, number) {
            (Numbers::Keep, Some(n)) => untouched
                .get(n)
                .and_then(|ids| ids.iter().find(|i| !work.contains_key(**i)))
                .map(|i| (*i).clone()),
            _ => None,
        };
        let (id, mut item, stored) = match adopt {
            Some(id) => {
                if one_history(&id, r, &mut refused).is_some() {
                    continue;
                }
                let mut item = Item::clone(&cat.items[&id]);
                let (stored, _) = three_way(
                    &id,
                    &mut item,
                    key,
                    r.record.at,
                    &BTreeMap::new(),
                    &r.values,
                    prefer,
                    &mut t.conflicts,
                )?;
                t.adopted.push(row_json(&id, &item, r));
                (id, item, stored)
            }
            None => {
                let n = match &m.numbers {
                    Numbers::Keep => number
                        .expect("keep maps number; an empty one is refused when read")
                        .to_owned(),
                    Numbers::Assign(scheme) => {
                        let class = r.values.get("class").and_then(Value::as_str);
                        let s = crate::numbers::scheme(config, scheme.as_deref(), class)?;
                        let entry = match seqs.get_mut(&s.name) {
                            Some(e) => e,
                            None => {
                                let (_, tpl) =
                                    crate::numbers::template(config, Some(&s.name), class)?;
                                let floor = crate::numbers::highest(src, cat, tpl);
                                seqs.entry(s.name.clone()).or_insert((
                                    tpl.clone(),
                                    floor + 1,
                                    floor,
                                    0,
                                ))
                            }
                        };
                        let n = if given.is_empty() {
                            entry.0.fill(entry.1)
                        } else {
                            given
                                .get(&s.name)
                                .and_then(|v| v.get(entry.3))
                                .cloned()
                                .ok_or_else(|| {
                                    Error::new(
                                        Code::Conflict,
                                        format!(
                                            "import {name} needs more numbers of scheme {:?} than the ledger handed out; run it again",
                                            s.name
                                        ),
                                    )
                                    .with("scheme", &s.name)
                                })?
                        };
                        entry.1 += 1;
                        entry.3 += 1;
                        n
                    }
                };
                let mut item = Item::new(&n);
                for (k, v) in &r.values {
                    put(&mut item, k, None, Some(v))?;
                }
                let id = crate::ids::random(|s| taken.contains(s))?;
                taken.insert(id.as_str().to_owned());
                t.created.push(row_json(&id, &item, r));
                (id, item, r.values.clone())
            }
        };
        let (revisions, carried) = match &r.history {
            Some(h) if !released.contains(&id) => (h.json(), h.carried.clone()),
            Some(h) => (h.json(), None),
            None => (Vec::new(), None),
        };
        let p = Provenance {
            key: key.clone(),
            digest: digest_of(&stored, &r.extra, r.history.as_ref()),
            values: stored,
            lines: Vec::new(),
            revisions,
            carried,
        };
        set_extra(&mut item, name, &r.extra);
        item.source.insert(name.to_owned(), p.to_json());
        by_key.insert(key.clone(), id.clone());
        prov.insert(id.clone(), p);
        work.insert(id, item);
    }
    if !refused.is_empty() {
        let first = refused[0].message.clone();
        return Err(Error::new(
            Code::InvalidDocument,
            format!(
                "{} row(s) of {name} reach items another history holds: {first}",
                refused.len()
            ),
        )
        .with("import", name)
        .with("refusals", &refused));
    }
    lines(cat, m, rows, &by_key, &mut prov, &mut work, prefer, &mut t)?;
    missing(cat, name, &seen, &by_key, &mut t);
    let cap = |v: &[Value]| -> Vec<Value> { v.iter().take(limit).cloned().collect() };
    let mut report = json!({
        "schema": SCHEMA,
        "import": name,
        "rows": rows.len(),
        "created": {"count": t.created.len(), "first": cap(&t.created)},
        "adopted": {"count": t.adopted.len(), "first": cap(&t.adopted)},
        "updated": {"count": t.updated.len(), "first": cap(&t.updated)},
        "unchanged": t.unchanged,
        "lines": {"added": {"count": t.lines_added.len(), "first": cap(&t.lines_added)},
                  "changed": {"count": t.lines_changed.len(), "first": cap(&t.lines_changed)},
                  "unchanged": t.lines_unchanged},
        "conflicts": t.conflicts,
        "missing": t.missing,
    });
    // Rows imported without an AML group (#1445): counted in full, listed
    // to the limit; left out when none, so other reports keep their bytes.
    let incomplete: Vec<Value> = rows
        .iter()
        .flat_map(|r| r.incomplete.iter().cloned())
        .collect();
    if !incomplete.is_empty() {
        report["aml_incomplete"] = json!({"count": incomplete.len(), "first": cap(&incomplete)});
    }
    // Only what changed is written.
    work.retain(|id, item| cat.items.get(id).map(|i| &**i) != Some(item));
    let assign: Vec<Value> = seqs
        .iter()
        .map(|(scheme, (t, _, floor, used))| {
            json!({"scheme": scheme, "template": t.text(), "count": used, "floor": floor})
        })
        .collect();
    Ok(Outcome {
        items: work,
        report,
        assign,
    })
}

fn set_extra(item: &mut Item, name: &str, extra: &BTreeMap<String, String>) {
    if extra.is_empty() {
        item.extra.remove(name);
    } else {
        item.extra.insert(
            name.to_owned(),
            Value::Object(
                extra
                    .iter()
                    .map(|(k, v)| (k.clone(), json!(v)))
                    .collect::<Map<_, _>>(),
            ),
        );
    }
}

/// BOM rows as own lines of their parents (Decision 8), matched by
/// (parent key, child key, find number) through the parent's provenance;
/// the quantity by the three-way rule, refdes replaced.
#[allow(clippy::too_many_arguments)]
fn lines(
    cat: &Catalogue,
    m: &Mapping,
    rows: &[Mapped],
    by_key: &BTreeMap<String, Id>,
    prov: &mut BTreeMap<Id, Provenance>,
    work: &mut BTreeMap<Id, Item>,
    prefer: Option<Prefer>,
    t: &mut Tally,
) -> Result<()> {
    let Some(b) = &m.bom else { return Ok(()) };
    let name = m.name.as_str();
    let mut refusals = Vec::new();
    if b.level.is_some() {
        refusals.extend(listings_differ(rows));
    }
    let root: Option<Id> = match &b.root {
        Some(r) => Some(
            by_key
                .get(r)
                .cloned()
                .map_or_else(|| cat.find(r), Ok)
                .map_err(|e| {
                    if e.code == Code::AmbiguousRef {
                        return e;
                    }
                    Error::new(
                        Code::InvalidParam,
                        format!(
                            "bom.root {r:?} is no item of the catalogue or key of this import: {}",
                            e.message
                        ),
                    )
                    .with("import", name)
                })?,
        ),
        None => None,
    };
    for r in rows {
        let parent = match &r.record.parent {
            Some(pk) => match by_key.get(pk) {
                Some(id) => id.clone(),
                None => {
                    refusals.push(super::rows::Refusal::at(
                        r.record.at,
                        b.parent.as_deref(),
                        format!("parent {pk:?} is no row of this import"),
                    ));
                    continue;
                }
            },
            None => match &root {
                Some(id) => id.clone(),
                None => continue, // a top row: an item only
            },
        };
        let child = by_key[&r.record.key].clone();
        let quantity = r
            .record
            .quantity
            .clone()
            .expect("a line's quantity is required when read");
        let place = (parent.clone(), r.record.key.clone(), r.record.find.clone());
        let placed_as = (quantity.clone(), r.record.refdes.clone());
        if let Some(before) = t.placed.get(&place) {
            // An indented BOM lists a subassembly's children again under
            // each place the subassembly is used: the same line, met again.
            // A parent/child BOM lists each line once, so there a repeat is
            // refused, as is a repeat that says something else.
            if b.level.is_some() && *before == placed_as {
                continue;
            }
            refusals.push(super::rows::Refusal::at(
                r.record.at,
                None,
                format!(
                    "{:?} is placed under {} with find number {:?} twice",
                    r.record.key, parent, r.record.find
                ),
            ));
            continue;
        }
        t.placed.insert(place, placed_as);
        let mut item = work
            .remove(&parent)
            .unwrap_or_else(|| Item::clone(&cat.items[&parent]));
        let p = prov.entry(parent.clone()).or_insert_with(|| Provenance {
            key: String::new(),
            ..Default::default()
        });
        let at = p
            .lines
            .iter()
            .position(|l| l.child == r.record.key && l.find == r.record.find);
        let shown = json!({"item": parent, "child": r.record.key, "row": r.record.at});
        match at {
            None => {
                // A line this import never made, beside one of the same
                // child and find number that the parent holds from elsewhere
                // (another mapping, or made by hand): adding it would count
                // the child twice. Lines aren't adopted (#1164).
                let own = &cat.manifest.project;
                if let Some(other) = item.bom.iter().find(|l| {
                    crate::bom::local(own, &l.item) == Some(&child)
                        && l.find == r.record.find
                        && !p.lines.iter().any(|pl| pl.line == l.line)
                }) {
                    refusals.push(super::rows::Refusal::at(
                        r.record.at,
                        None,
                        format!(
                            "{:?} with find number {:?} is placed under {parent} by line {}, which isn't this import's; remove that line, or give the rows find numbers",
                            r.record.key, r.record.find, other.line
                        ),
                    ));
                    work.insert(parent, item);
                    continue;
                }
                let line = crate::ids::random(|s| item.bom.iter().any(|l| l.line.as_str() == s))?;
                item.bom.push(crate::item::Line {
                    line: line.clone(),
                    item: crate::item::ItemRef {
                        catalogue: None,
                        item: child,
                    },
                    quantity: quantity.clone(),
                    unit: None,
                    find: r.record.find.clone(),
                    refdes: r.record.refdes.clone(),
                    notes: None,
                });
                p.lines.push(ProvLine {
                    child: r.record.key.clone(),
                    find: r.record.find.clone(),
                    line,
                    quantity,
                });
                t.lines_added.push(shown);
            }
            Some(i) => {
                let pl = p.lines[i].clone();
                let cur = item.bom.iter().position(|l| l.line == pl.line);
                let before = cur.map(|k| item.bom[k].clone());
                let c = cur.map(|k| json!(item.bom[k].quantity));
                let (b, n) = (json!(pl.quantity), json!(quantity));
                match settle(Some(&b), c.as_ref(), Some(&n), prefer) {
                    Settled::Take => {
                        if let Some(k) = cur {
                            item.bom[k].quantity = quantity.clone();
                        }
                        p.lines[i].quantity = quantity.clone();
                    }
                    Settled::Keep => p.lines[i].quantity = quantity.clone(),
                    Settled::Conflict => {
                        let mut v = conflict(
                            &parent,
                            &r.record.key,
                            r.record.at,
                            "quantity",
                            Some(&b),
                            c.as_ref(),
                            Some(&n),
                        );
                        v["details"]["line"] = json!(pl.line);
                        v["details"]["child"] = json!(r.record.key);
                        t.conflicts.push(v);
                    }
                }
                // refdes is the source's own data: replaced, never settled.
                if let Some(k) = cur
                    && r.record.refdes.is_some()
                {
                    item.bom[k].refdes = r.record.refdes.clone();
                }
                if cur.map(|k| &item.bom[k]) != before.as_ref() {
                    t.lines_changed.push(shown);
                } else {
                    t.lines_unchanged += 1;
                }
            }
        }
        item.source.insert(name.to_owned(), p.to_json());
        work.insert(parent, item);
    }
    if !refusals.is_empty() {
        let first = refusals[0].message.clone();
        return Err(Error::new(
            Code::InvalidDocument,
            format!(
                "{} BOM row(s) of {name} don't place: {first}",
                refusals.len()
            ),
        )
        .with("import", name)
        .with("refusals", &refusals));
    }
    Ok(())
}

/// An indented BOM lists a subassembly's children again under each place
/// it is used. Each later listing must name the same children under the
/// same find numbers as the first listing that has any; a listing with
/// none only names the subassembly again (question 1220). Quantities and
/// refdes of a repeated placement are [`lines`]' own check, so one row is
/// refused once. Refused at the first row that differs, or at the repeat's
/// own row when it leaves a child out.
fn listings_differ(rows: &[Mapped]) -> Vec<super::rows::Refusal> {
    type Child<'a> = (&'a str, Option<&'a str>);
    type Listing<'a> = (u64, Vec<(Child<'a>, u64)>);
    // Each row opens a listing of its own key; a row with a parent joins
    // the parent's latest listing.
    let mut listings: BTreeMap<&str, Vec<Listing>> = BTreeMap::new();
    for r in rows {
        let rec = &r.record;
        if let Some(pk) = &rec.parent
            && let Some(open) = listings.get_mut(pk.as_str()).and_then(|v| v.last_mut())
        {
            open.1
                .push(((rec.key.as_str(), rec.find.as_deref()), rec.at));
        }
        listings
            .entry(rec.key.as_str())
            .or_default()
            .push((rec.at, Vec::new()));
    }
    let mut out = Vec::new();
    for (key, ls) in &mut listings {
        for (_, l) in ls.iter_mut() {
            l.sort();
        }
        let mut listed = ls.iter().filter(|(_, l)| !l.is_empty());
        let Some((_, first)) = listed.next() else {
            continue;
        };
        let names: Vec<Child> = first.iter().map(|(c, _)| *c).collect();
        let child = |c: &Child| format!("{:?} (find {:?})", c.0, c.1);
        for (at, again) in listed {
            if let Some((c, row)) = again.iter().find(|(c, _)| names.binary_search(c).is_err()) {
                out.push(super::rows::Refusal::at(
                    *row,
                    None,
                    format!(
                        "{key:?} is listed again with {}, which its first listing doesn't have",
                        child(c)
                    ),
                ));
            } else if let Some(c) = names
                .iter()
                .find(|c| again.binary_search_by(|(a, _)| a.cmp(c)).is_err())
            {
                out.push(super::rows::Refusal::at(
                    *at,
                    None,
                    format!(
                        "{key:?} is listed again without {}, which its first listing has",
                        child(c)
                    ),
                ));
            }
        }
    }
    out.sort_by_key(|r| r.row);
    out
}

/// `import_missing` for each item this import made whose key the source
/// no longer has, and each line it made that no row placed again (Task
/// 15 fills `placed`). Nothing is deleted.
fn missing(
    cat: &Catalogue,
    name: &str,
    seen: &BTreeSet<String>,
    by_key: &BTreeMap<String, Id>,
    t: &mut Tally,
) {
    for (key, id) in by_key {
        if seen.contains(key) {
            continue;
        }
        let number = cat
            .items
            .get(id)
            .map(|i| i.number.clone())
            .unwrap_or_default();
        t.missing.push(
            Fault::warning(
                Code::ImportMissing,
                format!("item {id} ({number}): key {key:?} is no longer in the source; it stays"),
            )
            .with("item", id)
            .with("key", key)
            .to_json(),
        );
    }
    for (id, item) in &cat.items {
        let Ok(Some(p)) = Provenance::of(id, item, name) else {
            continue;
        };
        for l in &p.lines {
            if !t
                .placed
                .contains_key(&(id.clone(), l.child.clone(), l.find.clone()))
            {
                t.missing.push(
                    Fault::warning(
                        Code::ImportMissing,
                        format!(
                            "item {id}: the line placing {:?} is no longer in the source; it stays",
                            l.child
                        ),
                    )
                    .with("item", id)
                    .with("line", &l.line)
                    .with("child", &l.child)
                    .to_json(),
                );
            }
        }
    }
}

/// Each item's path and checked text, in order, on up to eight threads:
/// checking an item's text parses it again, a second at 100,000 items.
fn texts(items: &BTreeMap<Id, Item>) -> Result<Vec<(String, Option<String>)>> {
    let list: Vec<(&Id, &Item)> = items.iter().collect();
    let one = |(id, it): &(&Id, &Item)| -> Result<(String, Option<String>)> {
        Ok((
            crate::ids::item_path(id),
            Some(crate::items::text_of(id, it)?),
        ))
    };
    if list.len() < 256 {
        return list.iter().map(one).collect();
    }
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(8);
    let per = list.len().div_ceil(threads);
    let parts: Vec<Result<Vec<_>>> = std::thread::scope(|s| {
        let handles: Vec<_> = list
            .chunks(per)
            .map(|c| s.spawn(move || c.iter().map(one).collect::<Result<Vec<_>>>()))
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("a text thread doesn't panic"))
            .collect()
    });
    let mut out = Vec::with_capacity(list.len());
    for p in parts {
        out.extend(p?);
    }
    Ok(out)
}

/// `import.run`.
#[allow(clippy::too_many_arguments)]
pub fn run(
    session: &mut Session,
    name: &str,
    file: &Path,
    dry_run: bool,
    prefer: Option<Prefer>,
    limit: Option<usize>,
    numbers: &BTreeMap<String, Vec<String>>,
    expected: Option<&str>,
) -> Result<Value> {
    crate::items::check_expected("the catalogue", &session.revision(), expected)?;
    let p = super::prepare(session, name, file)?;
    if !p.refusals.is_empty() {
        return Err(super::refused(name, file, p.refusals));
    }
    let out = plan_with(
        &session.snapshot(),
        session.catalogue(),
        &p.config,
        &p.mapping,
        &p.rows,
        prefer,
        limit.unwrap_or(100),
        numbers,
    )?;
    let mut report = out.report;
    report["file"] = json!(file);
    report["dry_run"] = json!(dry_run);
    let writes = crate::write::Writes(texts(&out.items)?);
    report["written"] = json!(if dry_run { 0 } else { writes.0.len() });
    if dry_run {
        let refused = crate::write::would_add(session, &writes)?;
        report["would_refuse"] = crate::fault::list(&refused);
        // A ledger catalogue's dry run says what a run would reserve.
        if p.config.ledger {
            report["would_reserve"] = json!(out.assign);
        }
        return Ok(report);
    }
    if !writes.0.is_empty() {
        crate::write::commit(session, &format!("importing {name}"), writes)?;
    }
    Ok(report)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::import::mapping::Mapping;
    use crate::import::rows::Table;

    /// A catalogue's files with the classes, properties and the `mech`
    /// scheme the tests use, and `items`.
    pub(crate) fn files(items: &[(&str, Item)]) -> BTreeMap<String, Vec<u8>> {
        let config = json!({"format": 5, "kind": "ryupdm.config",
            "part_number": {"schemes": [{"name": "mech", "pattern": "MECH-\\d{5}", "next": "MECH-{seq:5}"}, {"name": "legacy", "pattern": ".*"}]},
            "properties": {"thread": {"type": "string"}}});
        crate::judge::tests::files(
            &[("fastener", None), ("machined", None)],
            Some(config),
            items,
        )
    }

    pub(crate) fn rows(m: &Mapping, csv: &str) -> Vec<Mapped> {
        let table = Table::from_raw(crate::import::csv::parse(csv, ',').unwrap(), 1).unwrap();
        let config = Config::from_json_in(&json!({"format": 5, "kind": "ryupdm.config", "properties": {"thread": {"type": "string"}}}), "ryuplm").unwrap();
        let (rows, refusals) =
            crate::import::records::map(&table, m, &config, crate::units::Unit::Mm).unwrap();
        assert_eq!(refusals, vec![]);
        rows
    }

    pub(crate) fn master() -> Mapping {
        Mapping::from_json("erp", &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "PN"}, "description": {"from": "Desc"}, "properties.thread": {"from": "Thread"}},
            "class": [{"when": {"Kind": "S"}, "class": "fastener"}, {"class": "machined"}]})).unwrap()
    }

    pub(crate) fn planned(
        f: &BTreeMap<String, Vec<u8>>,
        m: &Mapping,
        csv: &str,
        prefer: Option<Prefer>,
    ) -> (Catalogue, Outcome) {
        // SAFETY: tests that read the seed set the same value.
        unsafe { std::env::set_var(crate::ids::SEED_VAR, "test") };
        let cat = Catalogue::load(f).unwrap();
        let config = Config::read_in(f, "ryuplm").unwrap();
        let out = plan(f, &cat, &config, m, &rows(m, csv), prefer, 100).unwrap();
        (cat, out)
    }

    /// `f` with `out`'s items written.
    pub(crate) fn apply(f: &mut BTreeMap<String, Vec<u8>>, out: &Outcome) {
        for (id, it) in &out.items {
            f.insert(crate::ids::item_path(id), it.to_text().into_bytes());
        }
    }

    const CSV: &str = "ID,PN,Desc,Thread,Kind,Old\n1,100-0001,Screw,M3,S,a\n2,100-0002,Plate,,P,\n";

    #[test]
    fn a_first_import_creates_items_with_provenance() {
        let (_, out) = planned(&files(&[]), &master(), CSV, None);
        assert_eq!(out.report["created"]["count"], 2);
        assert_eq!(out.items.len(), 2);
        let screw = out.items.values().find(|i| i.number == "100-0001").unwrap();
        assert_eq!(screw.class.as_deref(), Some("fastener"));
        assert_eq!(screw.properties["thread"], "M3");
        assert_eq!(screw.extra["erp"], json!({"Old": "a"}));
        let p = &screw.source["erp"];
        assert_eq!(p["key"], "1");
        assert_eq!(p["values"]["description"], "Screw");
        assert_eq!(p["digest"].as_str().unwrap().len(), 64);
        let plate = out.items.values().find(|i| i.number == "100-0002").unwrap();
        assert!(plate.extra.is_empty());
        assert_eq!(plate.class.as_deref(), Some("machined"));
    }

    #[test]
    fn numbers_are_assigned_by_scheme() {
        let m = Mapping::from_json(
            "erp",
            &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"description": {"from": "Desc"}}, "numbers": "assign", "scheme": "mech"}),
        )
        .unwrap();
        let mut existing = Item::new("MECH-00007");
        existing.description = Some("already here".into());
        let (_, out) = planned(
            &files(&[("0000000000001", existing)]),
            &m,
            "ID,Desc\na,One\nb,Two\n",
            None,
        );
        let mut numbers: Vec<&str> = out.items.values().map(|i| i.number.as_str()).collect();
        numbers.sort();
        assert_eq!(numbers, ["MECH-00008", "MECH-00009"]);
    }

    #[test]
    fn numbers_from_the_ledger_are_used_in_order_and_counted() {
        let m = Mapping::from_json(
            "erp",
            &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"description": {"from": "Desc"}}, "numbers": "assign", "scheme": "mech"}),
        )
        .unwrap();
        let f = files(&[("0000000000001", Item::new("MECH-00007"))]);
        // SAFETY: tests that read the seed set the same value.
        unsafe { std::env::set_var(crate::ids::SEED_VAR, "test") };
        let cat = Catalogue::load(&f).unwrap();
        let config = Config::read_in(&f, "ryuplm").unwrap();
        let rows = rows(&m, "ID,Desc\na,One\nb,Two\n");
        let local = plan(&f, &cat, &config, &m, &rows, None, 100).unwrap();
        assert_eq!(
            local.assign,
            vec![json!({"scheme": "mech", "template": "MECH-{seq:5}", "count": 2, "floor": 7})]
        );
        let given = BTreeMap::from([(
            "mech".to_owned(),
            vec!["MECH-00100".to_owned(), "MECH-00101".to_owned()],
        )]);
        let out = plan_with(&f, &cat, &config, &m, &rows, None, 100, &given).unwrap();
        let by_desc: BTreeMap<&str, &str> = out
            .items
            .values()
            .map(|i| (i.description.as_deref().unwrap(), i.number.as_str()))
            .collect();
        assert_eq!(
            by_desc,
            BTreeMap::from([("One", "MECH-00100"), ("Two", "MECH-00101")])
        );
        // Fewer numbers than new items: refused, nothing planned.
        let short = BTreeMap::from([("mech".to_owned(), vec!["MECH-00100".to_owned()])]);
        let e = plan_with(&f, &cat, &config, &m, &rows, None, 100, &short)
            .err()
            .unwrap();
        assert_eq!(e.code, Code::Conflict);
    }

    #[test]
    fn an_existing_number_is_adopted() {
        let mut mine = Item::new("100-0001");
        mine.description = Some("Screw".into());
        mine.properties.insert("thread".into(), json!("M4"));
        let (_, out) = planned(&files(&[("0000000000001", mine)]), &master(), CSV, None);
        assert_eq!(out.report["adopted"]["count"], 1);
        assert_eq!(out.report["created"]["count"], 1);
        let adopted = &out.items[&Id::parse("0000000000001", "item").unwrap()];
        assert_eq!(adopted.description.as_deref(), Some("Screw"), "equal: fine");
        assert_eq!(
            adopted.class.as_deref(),
            Some("fastener"),
            "empty: takes the source's"
        );
        assert_eq!(adopted.properties["thread"], "M4", "different: left alone");
        let c = &out.report["conflicts"][0];
        assert_eq!(
            (c["code"].as_str(), c["details"]["field"].as_str()),
            (Some("import_conflict"), Some("properties.thread"))
        );
        assert_eq!(c["details"]["base"], Value::Null);
        assert!(
            adopted.source["erp"]["values"]
                .get("properties.thread")
                .is_none(),
            "the conflict keeps no base"
        );
    }

    #[test]
    fn a_dry_run_writes_nothing_and_a_bad_run_is_refused() {
        let (_d, root) = crate::server::tests::catalogue();
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::write(root.join("imports/erp.json"), master().to_text()).unwrap();
        for c in ["fastener", "machined"] {
            crate::server::tests::ask(
                &root,
                crate::proto::Request::SettingsEdit {
                    change: serde_json::from_value(json!({"class": c})).unwrap(),
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        crate::server::tests::ask(
            &root,
            crate::proto::Request::SettingsEdit {
                change: serde_json::from_value(
                    json!({"property": "thread", "declaration": {"type": "string"}}),
                )
                .unwrap(),
                expected_revision: None,
            },
        )
        .unwrap();
        let src = root.join("items.csv");
        std::fs::write(&src, CSV).unwrap();
        let ask = |dry: bool| {
            crate::server::tests::ask(
                &root,
                crate::proto::Request::ImportRun {
                    name: "erp".into(),
                    file: src.display().to_string(),
                    dry_run: dry,
                    prefer: None,
                    limit: None,
                    numbers: Default::default(),
                    expected_revision: None,
                },
            )
        };
        let dry = ask(true).unwrap();
        assert_eq!(
            (dry["created"]["count"].clone(), dry["written"].clone()),
            (json!(2), json!(0))
        );
        assert_eq!(dry["would_refuse"], json!([]));
        assert!(!root.join("items").exists());
        let run = ask(false).unwrap();
        assert_eq!(run["written"], 2);
        assert!(root.join("items").is_dir());
        // Two rows with one number: the write would add part_number_duplicate.
        std::fs::write(
            &src,
            "ID,PN,Desc,Thread,Kind,Old\n3,100-0003,A,,P,\n4,100-0003,B,,P,\n",
        )
        .unwrap();
        let e = ask(false).unwrap_err();
        assert_eq!(e.code, Code::PartNumberDuplicate);
    }

    fn declaring() -> Mapping {
        Mapping::from_json(
            "erp",
            &json!({"format": 3, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
          "fields": {"number": {"from": "PN"},
              "compliance.rohs.status": {"from": "RoHS"},
              "compliance.rohs.exemptions": {"from": "Ex", "split": ";"},
              "aml.0.manufacturer": {"from": "Mfr"}, "aml.0.mpn": {"from": "MPN"},
              "aml.0.compliance.rohs.status": {"from": "Mfr RoHS"},
              "cost.amount": {"from": "Price"}, "cost.currency": {"from": "Cur"}},
          "class": [{"class": "machined"}]}),
        )
        .unwrap()
    }

    /// `files(&[])` declaring `rohs`.
    fn regulated() -> BTreeMap<String, Vec<u8>> {
        let mut f = files(&[]);
        let mut m = crate::catalogue::Manifest::read(&f[crate::catalogue::MANIFEST]).unwrap();
        m.compliance.regulations.insert(
            "rohs".into(),
            crate::regulation::Regulation {
                title: "RoHS".into(),
                ..Default::default()
            },
        );
        f.insert(
            crate::catalogue::MANIFEST.to_owned(),
            m.to_text().into_bytes(),
        );
        f
    }

    const DECL: &str = "ID,PN,RoHS,Ex,Mfr,MPN,Mfr RoHS,Price,Cur\n1,100-0001,exempt,7(a),Acme,A1,compliant,2.50,USD\n";

    #[test]
    fn declarations_and_costs_import_and_keep_what_the_mapping_doesnt_map() {
        let mut f = regulated();
        let (cat, first) = planned(&f, &declaring(), DECL, None);
        let _ = cat;
        apply(&mut f, &first);
        let cat = Catalogue::load(&f).unwrap();
        let (sid, s) = cat.items.iter().next().unwrap();
        assert_eq!(s.compliance["rohs"].exemptions, ["7(a)"]);
        assert_eq!(s.aml[0]["compliance"]["rohs"]["status"], "compliant");
        assert_eq!(s.cost.as_ref().unwrap().amount, "2.50");
        // The catalogue adds notes and a source the mapping doesn't map, to
        // the item's declaration, its AML entry's, and its cost.
        let mut s = crate::item::Item::clone(s);
        s.compliance.get_mut("rohs").unwrap().notes = Some("checked by QA".into());
        s.aml[0]["compliance"]["rohs"]["notes"] = json!("supplier CoC on file");
        s.cost.as_mut().unwrap().source = Some("Quote Q-1".into());
        f.insert(crate::ids::item_path(sid), s.to_text().into_bytes());
        // Unchanged source: nothing.
        let (_, again) = planned(&f, &declaring(), DECL, None);
        assert_eq!(
            (again.report["unchanged"].clone(), again.items.len()),
            (json!(1), 0)
        );
        // The source changes status, AML status and price: taken, and
        // the catalogue's own parts kept.
        let csv2 = "ID,PN,RoHS,Ex,Mfr,MPN,Mfr RoHS,Price,Cur\n1,100-0001,compliant,,Acme,A1,not_applicable,3,USD\n";
        let (_, out) = planned(&f, &declaring(), csv2, None);
        assert_eq!(out.report["conflicts"], json!([]), "{}", out.report);
        let s2 = &out.items[sid];
        let d = &s2.compliance["rohs"];
        assert_eq!(
            (d.status, d.exemptions.len(), d.notes.as_deref()),
            (
                crate::compliance::Status::Compliant,
                0,
                Some("checked by QA")
            )
        );
        assert_eq!(s2.aml[0]["compliance"]["rohs"]["status"], "not_applicable");
        assert_eq!(
            s2.aml[0]["compliance"]["rohs"]["notes"],
            "supplier CoC on file"
        );
        assert_eq!(s2.cost.as_ref().unwrap().amount, "3");
        assert_eq!(
            s2.cost.as_ref().unwrap().source.as_deref(),
            Some("Quote Q-1")
        );
    }

    #[test]
    fn a_source_that_stops_declaring_never_drops_a_citation_silently() {
        let mut f = regulated();
        let (_, first) = planned(&f, &declaring(), DECL, None);
        apply(&mut f, &first);
        let cat = Catalogue::load(&f).unwrap();
        let (sid, s) = cat.items.iter().next().unwrap();
        let mut s = crate::item::Item::clone(s);
        s.compliance.get_mut("rohs").unwrap().notes = Some("checked by QA".into());
        f.insert(crate::ids::item_path(sid), s.to_text().into_bytes());
        let gone =
            "ID,PN,RoHS,Ex,Mfr,MPN,Mfr RoHS,Price,Cur\n1,100-0001,,,Acme,A1,compliant,2.50,USD\n";
        let (_, out) = planned(&f, &declaring(), gone, None);
        let c = out.report["conflicts"].as_array().unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0]["details"]["field"], "compliance.rohs");
        let (_, forced) = planned(&f, &declaring(), gone, Some(Prefer::Source));
        assert!(
            !forced.items[sid].compliance.contains_key("rohs"),
            "--prefer source clears it"
        );
        // --prefer catalogue keeps it, evidence and notes with it, silently
        // as the catalogue asked.
        let (_, kept) = planned(&f, &declaring(), gone, Some(Prefer::Catalogue));
        assert_eq!(kept.report["conflicts"], json!([]));
        assert!(
            kept.items
                .get(sid)
                .is_none_or(|i| i.compliance["rohs"].notes.as_deref() == Some("checked by QA")),
            "--prefer catalogue keeps the cited declaration"
        );
    }

    #[test]
    fn re_import_takes_source_changes_keeps_catalogue_changes_and_reports_both() {
        let mut f = files(&[]);
        let (_, first) = planned(&f, &master(), CSV, None);
        apply(&mut f, &first);
        // Unchanged: nothing.
        let (_, again) = planned(&f, &master(), CSV, None);
        assert_eq!(
            (again.report["unchanged"].clone(), again.items.len()),
            (json!(2), 0)
        );
        // The catalogue edits the screw's description and the plate's thread.
        let cat = Catalogue::load(&f).unwrap();
        let (sid, _) = cat
            .items
            .iter()
            .find(|(_, i)| i.number == "100-0001")
            .unwrap();
        let (pid, _) = cat
            .items
            .iter()
            .find(|(_, i)| i.number == "100-0002")
            .unwrap();
        let mut s = crate::item::Item::clone(&cat.items[sid]);
        s.description = Some("Screw, zinc".into());
        f.insert(crate::ids::item_path(sid), s.to_text().into_bytes());
        // The source changes the screw's thread (only the source: taken),
        // the plate's description (only the source: taken), and the screw's
        // description to something else (both: a conflict).
        let csv2 =
            "ID,PN,Desc,Thread,Kind,Old\n1,100-0001,Screw M4,M4,S,b\n2,100-0002,Plate 2,,P,\n";
        let (_, out) = planned(&f, &master(), csv2, None);
        let s2 = &out.items[sid];
        assert_eq!(s2.properties["thread"], "M4");
        assert_eq!(
            s2.description.as_deref(),
            Some("Screw, zinc"),
            "the conflict leaves it"
        );
        assert_eq!(s2.extra["erp"], json!({"Old": "b"}));
        assert_eq!(out.items[pid].description.as_deref(), Some("Plate 2"));
        let c = &out.report["conflicts"];
        assert_eq!(c.as_array().unwrap().len(), 1);
        assert_eq!(
            c[0]["details"],
            json!({"item": sid, "key": "1", "row": 2, "field": "description",
            "base": "Screw", "catalogue": "Screw, zinc", "source": "Screw M4"})
        );
        apply(&mut f, &out);
        // Run again: the conflict is reported again, nothing else moves.
        let (_, again) = planned(&f, &master(), csv2, None);
        assert_eq!(again.report["conflicts"].as_array().unwrap().len(), 1);
        assert!(
            again.items.is_empty()
                || again
                    .items
                    .values()
                    .all(|i| i.description.as_deref() != Some("Screw M4"))
        );
        // --prefer source settles it.
        let (_, settled) = planned(&f, &master(), csv2, Some(Prefer::Source));
        assert_eq!(settled.items[sid].description.as_deref(), Some("Screw M4"));
        assert_eq!(settled.report["conflicts"], json!([]));
        apply(&mut f, &settled);
        let (_, quiet) = planned(&f, &master(), csv2, None);
        assert_eq!(
            (quiet.report["unchanged"].clone(), quiet.items.len()),
            (json!(2), 0)
        );
    }

    #[test]
    fn a_renumber_by_import_keeps_the_old_number_and_rows_gone_are_missing() {
        let mut f = files(&[]);
        let (_, first) = planned(&f, &master(), CSV, None);
        apply(&mut f, &first);
        let (_, out) = planned(
            &f,
            &master(),
            "ID,PN,Desc,Thread,Kind,Old\n1,100-0101,Screw,M3,S,a\n",
            None,
        );
        let s = out.items.values().find(|i| i.number == "100-0101").unwrap();
        assert_eq!(s.previous_numbers, ["100-0001"]);
        let missing = &out.report["missing"];
        assert_eq!(missing.as_array().unwrap().len(), 1);
        assert_eq!(missing[0]["code"], "import_missing");
        assert_eq!(missing[0]["details"]["key"], "2");
        assert_eq!(missing[0]["severity"], "warning");
        assert_eq!(
            out.items.len(),
            1,
            "the missing plate isn't touched, let alone deleted"
        );
    }

    fn pcba() -> Mapping {
        Mapping::from_json(
            "bom",
            &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "MPN",
            "fields": {"description": {"from": "Desc"}}, "numbers": "assign", "scheme": "mech",
            "bom": {"root": "PCBA-100", "quantity": "Qty", "refdes": "Ref"}}),
        )
        .unwrap()
    }

    #[test]
    fn a_flat_bom_becomes_the_root_items_own_lines() {
        let mut f = files(&[("0000000000001", Item::new("PCBA-100"))]);
        let csv = "MPN,Desc,Qty,Ref\nR-10K,Resistor,3,\"R1,R2,R3\"\nC-1U,Cap,2,\"C1,C2\"\n";
        let (_, out) = planned(&f, &pcba(), csv, None);
        let root = &out.items[&Id::parse("0000000000001", "item").unwrap()];
        assert_eq!(root.bom.len(), 2);
        assert_eq!(
            (root.bom[0].quantity.as_str(), root.bom[0].refdes.as_deref()),
            ("3", Some("R1,R2,R3"))
        );
        assert_eq!(root.source["bom"]["lines"].as_array().unwrap().len(), 2);
        assert_eq!(out.report["lines"]["added"]["count"], 2);
        apply(&mut f, &out);
        // The catalogue edits one line, the source the other: both kept.
        let cat = Catalogue::load(&f).unwrap();
        let rid = Id::parse("0000000000001", "item").unwrap();
        let mut r = crate::item::Item::clone(&cat.items[&rid]);
        r.bom[1].quantity = "4".into();
        f.insert(crate::ids::item_path(&rid), r.to_text().into_bytes());
        let csv2 = "MPN,Desc,Qty,Ref\nR-10K,Resistor,5,\"R1,R2,R3,R4,R5\"\n";
        let (_, out) = planned(&f, &pcba(), csv2, None);
        let r2 = &out.items[&rid];
        assert_eq!(r2.bom[0].quantity, "5");
        assert_eq!(r2.bom[0].refdes.as_deref(), Some("R1,R2,R3,R4,R5"));
        assert_eq!(r2.bom[1].quantity, "4", "the line the source dropped stays");
        let missing: Vec<&str> = out.report["missing"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["details"]["child"].as_str().unwrap_or("item"))
            .collect();
        assert_eq!(
            missing,
            ["item", "C-1U"],
            "the capacitor's item and its line"
        );
    }

    #[test]
    fn a_parent_child_bom_and_a_line_conflict() {
        let m = Mapping::from_json("pc", &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"}}, "bom": {"parent": "Parent", "quantity": "Qty", "find": "Find"}})).unwrap();
        let csv =
            "Parent,PN,Qty,Find\n,KIT-1,,\nKIT-1,BOX-1,1,10\nKIT-1,LBL-1,2,20\nKIT-1,LBL-1,1,30\n";
        let mut f = files(&[]);
        let (_, out) = planned(&f, &m, csv, None);
        let kit = out.items.values().find(|i| i.number == "KIT-1").unwrap();
        let finds: Vec<(Option<&str>, &str)> = kit
            .bom
            .iter()
            .map(|l| (l.find.as_deref(), l.quantity.as_str()))
            .collect();
        assert_eq!(
            finds,
            [(Some("10"), "1"), (Some("20"), "2"), (Some("30"), "1")]
        );
        apply(&mut f, &out);
        let cat = Catalogue::load(&f).unwrap();
        let (kid, k) = cat.items.iter().find(|(_, i)| i.number == "KIT-1").unwrap();
        let mut k = crate::item::Item::clone(k);
        k.bom[0].quantity = "3".into();
        f.insert(crate::ids::item_path(kid), k.to_text().into_bytes());
        let (_, out) = planned(&f, &m, &csv.replace("BOX-1,1,10", "BOX-1,2,10"), None);
        let c = &out.report["conflicts"][0]["details"];
        assert_eq!(
            (
                c["field"].as_str(),
                c["base"].as_str(),
                c["catalogue"].as_str(),
                c["source"].as_str()
            ),
            (Some("quantity"), Some("1"), Some("3"), Some("2"))
        );
        assert!(out.items.get(kid).is_none_or(|i| i.bom[0].quantity == "3"));
        // The same (parent, child, find) twice is refused.
        let e = Catalogue::load(&f).and_then(|cat| {
            let config = Config::read_in(&f, "ryuplm").unwrap();
            plan(
                &f,
                &cat,
                &config,
                &m,
                &rows(
                    &m,
                    "Parent,PN,Qty,Find\n,KIT-1,,\nKIT-1,BOX-1,1,10\nKIT-1,BOX-1,1,10\n",
                ),
                None,
                100,
            )
        });
        assert_eq!(e.err().map(|e| e.code), Some(Code::InvalidDocument));
    }

    fn indented() -> Mapping {
        Mapping::from_json("ind", &json!({"format": 1, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "PN",
            "fields": {"number": {"from": "PN"}}, "bom": {"level": "Lvl", "quantity": "Qty", "find": "Find"}})).unwrap()
    }

    #[test]
    fn an_indented_bom_may_use_a_subassembly_twice() {
        // A is used at the top and inside B; each place lists A's child again.
        let csv = "Lvl,PN,Qty,Find\n0,TOP,,\n1,A,1,10\n2,A1,2,10\n1,B,1,20\n2,A,1,10\n3,A1,2,10\n";
        let (_, out) = planned(&files(&[]), &indented(), csv, None);
        let lines = |n: &str| {
            out.items
                .values()
                .find(|i| i.number == n)
                .unwrap()
                .bom
                .len()
        };
        assert_eq!((lines("TOP"), lines("A"), lines("B")), (2, 1, 1));
        assert_eq!(out.report["lines"]["added"]["count"], 4);
        // The same place with another quantity is still refused.
        let f = files(&[]);
        let cat = Catalogue::load(&f).unwrap();
        let config = Config::read_in(&f, "ryuplm").unwrap();
        let bad = csv.replace("3,A1,2,10", "3,A1,5,10");
        let e = plan(
            &f,
            &cat,
            &config,
            &indented(),
            &rows(&indented(), &bad),
            None,
            100,
        )
        .err()
        .map(|e| e.code);
        assert_eq!(e, Some(Code::InvalidDocument));
    }

    #[test]
    fn an_indented_bom_refuses_a_subassembly_listed_two_ways() {
        let f = files(&[]);
        let cat = Catalogue::load(&f).unwrap();
        let config = Config::read_in(&f, "ryuplm").unwrap();
        let run = |csv: &str| {
            plan(
                &f,
                &cat,
                &config,
                &indented(),
                &rows(&indented(), csv),
                None,
                100,
            )
        };
        let refused_at = |csv: &str| {
            run(csv)
                .err()
                .map(|e| (e.code, e.details["refusals"][0]["row"].clone()))
        };
        // Rows: header 1, TOP 2, A 3, A1 4, A2 5, B 6, A again 7.
        let head = "Lvl,PN,Qty,Find\n0,TOP,,\n1,A,1,10\n2,A1,2,10\n2,A2,1,20\n1,B,1,20\n2,A,1,10\n";
        // The same children, in another order: one subassembly.
        assert!(run(&format!("{head}3,A2,1,20\n3,A1,2,10\n")).is_ok());
        // Listed once with its children, then only named: it passes.
        assert!(run(head).is_ok());
        // A child under another find number.
        assert_eq!(
            refused_at(&format!("{head}3,A1,2,30\n3,A2,1,20\n")),
            Some((Code::InvalidDocument, json!(8)))
        );
        // An extra child.
        assert_eq!(
            refused_at(&format!("{head}3,A1,2,10\n3,A2,1,20\n3,A3,1,30\n")),
            Some((Code::InvalidDocument, json!(10)))
        );
        // A missing child: refused at the repeat's own row.
        assert_eq!(
            refused_at(&format!("{head}3,A1,2,10\n")),
            Some((Code::InvalidDocument, json!(7)))
        );
    }

    #[test]
    fn items_sharing_a_number_are_adopted_in_id_order() {
        let a = Item::new("100-0001");
        let b = Item::new("100-0001");
        let csv = "ID,PN,Desc,Thread,Kind,Old\n1,100-0001,Screw,,S,\n2,100-0001,Screw,,S,\n3,100-0001,Screw,,S,\n";
        let (_, out) = planned(
            &files(&[("0000000000002", b), ("0000000000001", a)]),
            &master(),
            csv,
            None,
        );
        let adopted: Vec<&str> = out.report["adopted"]["first"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["item"].as_str().unwrap())
            .collect();
        assert_eq!(adopted, ["0000000000001", "0000000000002"]);
        assert_eq!(
            out.report["created"]["count"], 1,
            "the third has none left to adopt"
        );
    }

    #[test]
    fn an_empty_number_is_refused_by_check_and_run() {
        let (_d, root) = crate::server::tests::catalogue();
        std::fs::create_dir_all(root.join("imports")).unwrap();
        std::fs::write(root.join("imports/erp.json"), master().to_text()).unwrap();
        for c in ["fastener", "machined"] {
            crate::server::tests::ask(
                &root,
                crate::proto::Request::SettingsEdit {
                    change: serde_json::from_value(json!({"class": c})).unwrap(),
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        crate::server::tests::ask(
            &root,
            crate::proto::Request::SettingsEdit {
                change: serde_json::from_value(
                    json!({"property": "thread", "declaration": {"type": "string"}}),
                )
                .unwrap(),
                expected_revision: None,
            },
        )
        .unwrap();
        let src = root.join("items.csv");
        std::fs::write(&src, "ID,PN,Desc,Thread,Kind,Old\n1,,Screw,M3,S,a\n").unwrap();
        let file = src.display().to_string();
        let e = crate::server::tests::ask(
            &root,
            crate::proto::Request::ImportCheck {
                name: "erp".into(),
                file: file.clone(),
                limit: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, Code::CheckFailed);
        assert_eq!(
            e.details["report"]["refusals"],
            json!([{"row": 2, "column": "PN", "message": "the part number is empty"}])
        );
        let e = crate::server::tests::ask(
            &root,
            crate::proto::Request::ImportRun {
                name: "erp".into(),
                file,
                dry_run: false,
                prefer: None,
                limit: None,
                numbers: Default::default(),
                expected_revision: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
    }

    #[test]
    fn provenance_keeps_revisions_and_the_carried_label() {
        let id = Id::parse("k3v9q2m8x4c1p", "item").unwrap();
        let mut item = Item::new("A-1");
        let p = Provenance {
            key: "A-1".into(),
            digest: "ff".into(),
            values: BTreeMap::new(),
            lines: Vec::new(),
            revisions: vec![
                json!({"label": "A", "values": {}}),
                json!({"label": "B", "date": "2020-11-02", "values": {"number": "A-1"}}),
            ],
            carried: Some("B".into()),
        };
        item.source.insert("hist".into(), p.to_json());
        assert_eq!(item.source["hist"]["carried"], "B");
        assert_eq!(Provenance::of(&id, &item, "hist").unwrap(), Some(p));
        let bad = |v: Value| {
            let mut i = Item::new("A-1");
            i.source.insert("hist".into(), v);
            Provenance::of(&id, &i, "hist").unwrap_err().details["pointer"].clone()
        };
        assert_eq!(
            bad(
                json!({"key": "A-1", "digest": "ff", "values": {}, "revisions": [{"label": "A", "values": {}}], "carried": "C"})
            ),
            "/source/hist/carried"
        );
        assert_eq!(
            bad(json!({"key": "A-1", "digest": "ff", "values": {}, "revisions": [{"values": {}}]})),
            "/source/hist/revisions/0"
        );
        assert_eq!(
            bad(json!({"key": "A-1", "digest": "ff", "values": {}, "revisions": {}})),
            "/source/hist"
        );
    }

    const HIST: &str = "PN,Rev,Released,Lifecycle,ECO,By\n\
        100-0001,A,07/03/2019,Released,E1,Jo\n\
        100-0001,B,2020-11-02,Released,E2,Jo\n\
        100-0001,C,,In Work,E3,Al\n";

    fn hist() -> Mapping {
        Mapping::from_json("hist", &crate::import::mapping::tests::hist()).unwrap()
    }

    /// The master imported, then `HIST` on it.
    fn with_history() -> BTreeMap<String, Vec<u8>> {
        let mut f = files(&[]);
        let (_, out) = planned(&f, &master(), CSV, None);
        apply(&mut f, &out);
        let (_, h) = planned(&f, &hist(), HIST, None);
        apply(&mut f, &h);
        f
    }

    fn labels(item: &Item, name: &str) -> Vec<String> {
        item.source[name]["revisions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["label"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn a_history_joins_the_master_by_number_and_imports_again_writing_nothing() {
        let mut f = files(&[]);
        let (_, out) = planned(&f, &master(), CSV, None);
        apply(&mut f, &out);
        let (_, h) = planned(&f, &hist(), HIST, None);
        assert_eq!(
            (
                h.report["adopted"]["count"].clone(),
                h.report["created"]["count"].clone()
            ),
            (json!(1), json!(0)),
            "{}",
            h.report
        );
        let screw = h.items.values().find(|i| i.number == "100-0001").unwrap();
        assert_eq!(labels(screw, "hist"), ["A", "B", "C"]);
        assert_eq!(screw.source["hist"]["carried"], "B");
        assert_eq!(screw.source["hist"]["revisions"][0]["date"], "2019-03-07");
        assert!(
            screw.source.contains_key("erp"),
            "the master's provenance stays"
        );
        apply(&mut f, &h);
        let (_, again) = planned(&f, &hist(), HIST, None);
        assert_eq!(
            (again.items.len(), again.report["unchanged"].clone()),
            (0, json!(1))
        );
        assert_eq!(again.report["missing"], json!([]));
    }

    #[test]
    fn revisions_follow_the_source_by_label_and_a_gone_one_stays() {
        let f = with_history();
        let changed = "PN,Rev,Released,Lifecycle,ECO,By\n\
            100-0001,B,2020-11-03,Released,E2,Jo\n\
            100-0001,C,09/01/2023,Released,E3,Al\n\
            100-0001,D,,In Work,E4,Al\n";
        let (_, out) = planned(&f, &hist(), changed, None);
        let item = out.items.values().next().unwrap();
        assert_eq!(labels(item, "hist"), ["A", "B", "C", "D"]);
        assert_eq!(
            item.source["hist"]["revisions"][1]["date"], "2020-11-03",
            "replaced"
        );
        assert_eq!(item.source["hist"]["carried"], "C");
        let missing = out.report["missing"].as_array().unwrap();
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert_eq!(missing[0]["details"]["revision"], "A");
        let mut g = f.clone();
        apply(&mut g, &out);
        let (_, again) = planned(&g, &hist(), changed, None);
        assert_eq!(again.items.len(), 0);
        assert_eq!(
            again.report["missing"].as_array().unwrap().len(),
            1,
            "reported every run"
        );
    }

    #[test]
    fn a_released_item_keeps_its_carried_label() {
        let mut f = with_history();
        let cat = Catalogue::load(&f).unwrap();
        let (id, _) = cat
            .items
            .iter()
            .find(|(_, i)| i.number == "100-0001")
            .unwrap();
        f.insert(format!("releases/{id}/C.json"), b"{}".to_vec());
        let more = format!("{HIST}100-0001,D,2024-02-01,Released,E4,Al\n");
        let (_, out) = planned(&f, &hist(), &more, None);
        let item = &out.items[id];
        assert_eq!(labels(item, "hist"), ["A", "B", "C", "D"]);
        assert_eq!(item.source["hist"]["carried"], "B", "held once released");
    }

    #[test]
    fn an_item_takes_one_history_import() {
        let f = with_history();
        let other = Mapping::from_json("hist2", &crate::import::mapping::tests::hist()).unwrap();
        let cat = Catalogue::load(&f).unwrap();
        let config = Config::read_in(&f, "ryuplm").unwrap();
        let e = plan(&f, &cat, &config, &other, &rows(&other, HIST), None, 100)
            .err()
            .unwrap();
        assert_eq!(e.code, Code::InvalidDocument);
        assert_eq!(
            (
                e.details["refusals"][0]["row"].clone(),
                e.details["refusals"][0]["column"].clone()
            ),
            (json!(2), json!("PN"))
        );
    }

    /// #1445: rows imported without a group are counted in full and listed
    /// to the limit; an entry an earlier import wrote that the source no
    /// longer completes goes only where the catalogue still has the base.
    #[test]
    fn a_skipped_group_is_reported_and_settled_three_ways() {
        let m = Mapping::from_json(
            "erp",
            &json!({"format": 4, "kind": "ryuplm.import", "reader": {"type": "csv"}, "key": "ID",
            "fields": {"number": {"from": "PN"}, "make_buy": {"value": "buy"},
                "aml.0.manufacturer": {"from": "Mfr"}, "aml.0.mpn": {"from": "MPN"}},
            "class": "machined", "aml": {"incomplete": "skip"}}),
        )
        .unwrap();
        let mut f = files(&[]);
        let first = "ID,PN,Mfr,MPN\n1,100-0001,Acme,X-1\n2,100-0002,Acme,X-2\n3,100-0003,,\n";
        let (_, out) = planned(&f, &m, first, None);
        assert!(out.report.get("aml_incomplete").is_none(), "none: left out");
        assert!(
            out.items
                .values()
                .all(|i| i.make_buy.as_deref() == Some("buy"))
        );
        apply(&mut f, &out);
        // Someone edits 100-0002's AML in the catalogue.
        let (id2, two) = Catalogue::load(&f)
            .unwrap()
            .items
            .into_iter()
            .find(|(_, i)| i.number == "100-0002")
            .unwrap();
        let mut two = std::sync::Arc::unwrap_or_clone(two);
        two.aml[0]["status"] = json!("active");
        f.insert(crate::ids::item_path(&id2), two.to_text().into_bytes());
        // The source stops completing both groups.
        let second = "ID,PN,Mfr,MPN\n1,100-0001,,X-1\n2,100-0002,Acme,\n3,100-0003,,\n";
        // SAFETY: tests that read the seed set the same value.
        unsafe { std::env::set_var(crate::ids::SEED_VAR, "test") };
        let cat = Catalogue::load(&f).unwrap();
        let config = Config::read_in(&f, "ryuplm").unwrap();
        let out = plan(&f, &cat, &config, &m, &rows(&m, second), None, 1).unwrap();
        assert_eq!(out.report["aml_incomplete"]["count"], 2);
        assert_eq!(
            out.report["aml_incomplete"]["first"]
                .as_array()
                .unwrap()
                .len(),
            1,
            "to the limit"
        );
        assert_eq!(
            out.report["aml_incomplete"]["first"][0]["details"]["missing"],
            "manufacturer"
        );
        let one = out.items.values().find(|i| i.number == "100-0001").unwrap();
        assert!(one.aml.is_empty(), "the base: removed");
        assert!(
            !out.items.values().any(|i| i.number == "100-0002"),
            "edited: left alone"
        );
        let fields: Vec<&Value> = out.report["conflicts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| &c["details"]["field"])
            .collect();
        assert_eq!(fields, [&json!("aml")]);
    }
}
