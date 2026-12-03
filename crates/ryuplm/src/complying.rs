//! The compliance commands (design 1028): declare and clear here, and
//! show, list and diff over the rollup.

use crate::compliance::{Declaration, Status};
use crate::error::{Code, Error, Result};
use crate::id::Id;
use crate::ids::item_path;
use crate::items::current;
use crate::session::Session;
use crate::write::{Writes, commit};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// A declaration as `compliance declare` asks for it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Declare {
    pub status: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exemptions: Vec<String>,
    /// Each `NAME[,CAS[,FRACTION]]`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub substances: Vec<String>,
    /// Documents by ID or number, or `<project>:<id>`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub as_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

fn bad_at(pointer: &str, e: Error) -> Error {
    Error::new(Code::InvalidParam, e.message).with("pointer", pointer)
}

impl Declare {
    /// The declaration, its faults `invalid_param` at the field's pointer
    /// (`/exemptions`, `/substances/0/cas`), read by the file's own rules.
    fn declaration(&self, session: &Session) -> Result<Declaration> {
        let mut v = json!({"status": self.status});
        if !self.exemptions.is_empty() {
            v["exemptions"] = json!(self.exemptions);
        }
        if !self.substances.is_empty() {
            v["substances"] = self
                .substances
                .iter()
                .map(|s| {
                    let mut parts = s.splitn(3, ',').map(str::trim);
                    let mut x = json!({"name": parts.next().unwrap_or("")});
                    if let Some(c) = parts.next().filter(|c| !c.is_empty()) {
                        x["cas"] = json!(c);
                    }
                    if let Some(f) = parts.next().filter(|f| !f.is_empty()) {
                        x["fraction"] = json!(f);
                    }
                    x
                })
                .collect();
        }
        if !self.evidence.is_empty() {
            let refs: Vec<String> = self
                .evidence
                .iter()
                .map(|s| match s.contains(':') {
                    true => Ok(s.clone()),
                    false => session
                        .catalogue()
                        .find_document(s)
                        .map(|id| id.to_string()),
                })
                .collect::<Result<_>>()?;
            v["evidence"] = json!(refs);
        }
        for (k, x) in [
            ("as_of", &self.as_of),
            ("source", &self.source),
            ("notes", &self.notes),
        ] {
            if let Some(x) = x {
                v[k] = json!(x);
            }
        }
        Declaration::from_json(&v, "").map_err(|e| {
            let at = e.details["pointer"].as_str().unwrap_or("").to_owned();
            bad_at(&at, e)
        })
    }
}

/// The AML entry `aml` (`MANUFACTURER:MPN`) names on `item`: its index.
fn entry_of(id: &Id, item: &crate::item::Item, aml: &str) -> Result<usize> {
    let (mf, mpn) = aml.split_once(':').ok_or_else(|| {
        Error::new(Code::InvalidParam, "--aml is MANUFACTURER:MPN").with("param", "aml")
    })?;
    item.aml
        .iter()
        .position(|a| a["manufacturer"] == mf && a["mpn"] == mpn)
        .ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!("item {id} has no AML entry {mf} {mpn}"),
            )
            .with("param", "aml")
            .with("item", id)
        })
}

fn regulation_known(session: &Session, key: &str) -> Result<()> {
    if session
        .catalogue()
        .manifest
        .compliance
        .regulations
        .contains_key(key)
    {
        return Ok(());
    }
    Err(Error::new(
        Code::ComplianceRegulationUnknown,
        format!("regulation {key:?} isn't declared in ryuplm.json; `ryuplm settings edit --regulation {key} --title …`"),
    )
    .with("regulation", key))
}

/// Sets (`Some`) or clears (`None`) `regulation`'s declaration on each
/// item, or on its AML entry `aml`: one change, every item or none.
fn put(
    session: &mut Session,
    items: &[String],
    regulation: &str,
    decl: Option<Declaration>,
    aml: Option<&str>,
    expected: Option<&str>,
    what: &str,
) -> Result<Value> {
    regulation_known(session, regulation)?;
    if items.is_empty() {
        return Err(Error::new(Code::Usage, "name at least one item"));
    }
    let mut ids = Vec::new();
    let mut writes = Vec::new();
    for s in items {
        let (id, mut it) = current(session, s, if items.len() == 1 { expected } else { None })?;
        match aml {
            None => match &decl {
                Some(d) => {
                    it.compliance.insert(regulation.to_owned(), d.clone());
                }
                None => {
                    it.compliance.remove(regulation);
                }
            },
            Some(a) => {
                let i = entry_of(&id, &it, a)?;
                let e = &mut it.aml[i];
                let o = e.as_object_mut().expect("an AML entry is an object");
                let mut c = o
                    .remove("compliance")
                    .and_then(|c| c.as_object().cloned())
                    .unwrap_or_default();
                match &decl {
                    Some(d) => {
                        c.insert(regulation.to_owned(), d.to_json());
                    }
                    None => {
                        c.remove(regulation);
                    }
                }
                if !c.is_empty() {
                    o.insert("compliance".into(), Value::Object(c));
                }
            }
        }
        writes.push((item_path(&id), Some(crate::items::text_of(&id, &it)?)));
        ids.push(id);
    }
    if items.len() > 1 {
        crate::items::check_expected("the catalogue", &session.revision(), expected)?;
    }
    commit(
        session,
        &format!("{what} {regulation} on {} item(s)", ids.len()),
        Writes(writes),
    )?;
    let shown: Vec<Value> = ids
        .iter()
        .map(|id| crate::items::shown(session, id)["item"].take())
        .collect();
    Ok(json!({"schema": crate::OUTPUT_SCHEMA, "regulation": regulation, "items": shown}))
}

pub fn declare(
    session: &mut Session,
    items: &[String],
    regulation: &str,
    ask: &Declare,
    aml: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    let d = ask.declaration(session)?;
    put(
        session,
        items,
        regulation,
        Some(d),
        aml,
        expected,
        "declaring",
    )
}

pub fn clear(
    session: &mut Session,
    items: &[String],
    regulation: &str,
    aml: Option<&str>,
    expected: Option<&str>,
) -> Result<Value> {
    put(session, items, regulation, None, aml, expected, "clearing")
}

/// What `compliance show` lists per kind, at most.
pub const SHOWN: usize = 100;

/// Item `id`'s standing under each regulation (or `only`), with what is
/// behind it: exemptions and substances from the nodes that declare them,
/// unknown leaves with why, each with the first path to it (item IDs below
/// `id`, `id` itself excluded), at most [`SHOWN`] of each, then counts;
/// the AML's declarations; evidence with validity at `day`.
pub fn show_of(
    world: &crate::rollup::World,
    r: &crate::rollup::Rollup,
    id: &Id,
    only: Option<&str>,
    day: &crate::day::Day,
) -> Value {
    use crate::rollup::{Child, Key, child_text};
    let cat = world.own;
    let item = &cat.items[id];
    let root: Key = (cat.manifest.project.clone(), id.clone());
    let mut regs = Vec::new();
    for (ri, k) in r.regulations.iter().enumerate() {
        if only.is_some_and(|o| o != k) {
            continue;
        }
        let s = r.standing(id, ri);
        let (mut ex, mut subs, mut unknown): (Vec<Value>, Vec<Value>, Vec<Value>) =
            Default::default();
        let mut counted = (0usize, 0usize, 0usize);
        let mut seen: std::collections::HashSet<Key> = Default::default();
        // Depth first, each node once: (node, path below the root).
        let mut todo: Vec<(Key, Vec<String>)> = vec![(root.clone(), vec![])];
        while let Some((key, path)) = todo.pop() {
            if !seen.insert(key.clone()) {
                continue;
            }
            let Some(st) = r.of_key(&key).map(|v| &v[ri]) else {
                continue;
            };
            let c = world.catalogue(&key.0).expect("in the world");
            let it = &c.items[&key.1];
            // A node's own claim stands: what it declares, and nothing below.
            let decls: Vec<&crate::compliance::Declaration> = match it.compliance.get(k) {
                Some(d) => vec![d],
                None => Vec::new(),
            };
            for d in &decls {
                for e in &d.exemptions {
                    counted.0 += 1;
                    if ex.len() < SHOWN {
                        ex.push(json!({"exemption": e, "path": path}));
                    }
                }
                for x in &d.substances {
                    counted.1 += 1;
                    if subs.len() < SHOWN {
                        subs.push(json!({"name": x.name, "cas": x.cas, "fraction": x.fraction, "path": path}));
                    }
                }
            }
            if !decls.is_empty() && key != root {
                continue;
            }
            if st.effective == Status::Unknown
                && st.rolled.is_none()
                && st.supplied.is_none()
                && key != root
            {
                counted.2 += 1;
                if unknown.len() < SHOWN {
                    unknown.push(json!({"path": path, "why": "undeclared"}));
                }
                continue;
            }
            let mut kids: Vec<(Key, Vec<String>)> = Vec::new();
            for ch in r.children_of(&key).map(Vec::as_slice).unwrap_or(&[]) {
                match ch {
                    Child::Item(ck) => {
                        let mut p = path.clone();
                        p.push(child_text(world, ck));
                        kids.push((ck.clone(), p));
                    }
                    Child::Unknown(cause) => {
                        counted.2 += 1;
                        if unknown.len() < SHOWN {
                            let mut p = path.clone();
                            if let Some(c) = &cause.child {
                                p.push(c.clone());
                            }
                            unknown.push(json!({"path": p, "why": cause.why.as_str()}));
                        }
                    }
                }
            }
            // Pushed in reverse, so children are visited in their order.
            todo.extend(kids.into_iter().rev());
        }
        let own = item.compliance.get(k);
        let evidence: Vec<Value> = own
            .map(|d| d.evidence.iter().map(|ref_| {
                let doc = ref_.is_in(&cat.manifest.project).then(|| cat.documents.get(&ref_.document)).flatten();
                json!({"document": ref_.text(), "number": doc.map(|d| d.number.clone()),
                       "valid_from": doc.and_then(|d| d.valid_from.as_ref().map(|x| x.as_str().to_owned())),
                       "valid_until": doc.and_then(|d| d.valid_until.as_ref().map(|x| x.as_str().to_owned())),
                       "valid": doc.map(|d| d.valid_at(day))})
            }).collect())
            .unwrap_or_default();
        let aml: Vec<Value> = item.aml.iter().enumerate().filter_map(|(i, v)| crate::aml::Entry::from_json(v, &format!("/aml/{i}")).ok())
            .map(|e| json!({"manufacturer": e.manufacturer, "mpn": e.mpn, "status": e.status.as_str(),
                            "declaration": e.compliance.get(k).map(crate::compliance::Declaration::to_json)}))
            .collect();
        let reg = &cat.manifest.compliance.regulations[k];
        regs.push(json!({
            "regulation": k, "title": reg.title, "in_scope": s.in_scope,
            "own": own.map(crate::compliance::Declaration::to_json),
            "supplied": s.supplied.map(Status::as_str), "rolled": s.rolled.map(Status::as_str),
            "effective": s.effective.as_str(),
            "exemptions": ex, "substances": subs, "unknown": unknown,
            "counts": {"exemptions": counted.0, "substances": counted.1, "unknown": counted.2},
            "aml": aml, "evidence": evidence,
        }));
    }
    // #1322: the numbers of this catalogue's items the paths step through,
    // so a reader shows numbers, not IDs.
    let mut numbers = serde_json::Map::new();
    for r in &regs {
        for list in ["exemptions", "substances", "unknown"] {
            for x in r[list].as_array().into_iter().flatten() {
                for step in x["path"].as_array().into_iter().flatten() {
                    let Some(s) = step.as_str() else { continue };
                    if let Some(i) = Id::parse(s, "item").ok().and_then(|i| cat.items.get(&i)) {
                        numbers.insert(s.to_owned(), json!(i.number));
                    }
                }
            }
        }
    }
    json!({"schema": crate::OUTPUT_SCHEMA, "item": id, "number": item.number, "as_of": day.as_str(),
           "regulations": regs, "numbers": numbers})
}

pub fn show(
    session: &mut Session,
    item: &str,
    regulation: Option<&str>,
    rev: Option<&str>,
    day: &crate::day::Day,
    within: &[String],
) -> Result<Value> {
    let (cat, at) = crate::bom::at_rev(session, rev, Some(item))?;
    let id = cat.find(item)?;
    if let Some(k) = regulation
        && !cat.manifest.compliance.regulations.contains_key(k)
    {
        return Err(Error::new(
            Code::ComplianceRegulationUnknown,
            format!("regulation {k:?} isn't declared"),
        )
        .with("regulation", k));
    }
    if cat.manifest.compliance.regulations.is_empty() {
        // Nothing to roll up: no walk of every item (the window asks this
        // whenever an item opens, regulations or not).
        let item = &cat.items[&id];
        return Ok(
            json!({"schema": crate::OUTPUT_SCHEMA, "item": id, "number": item.number,
            "as_of": day.as_str(), "regulations": [], "rev": rev.unwrap_or("working"),
            "findings": []}),
        );
    }
    let mut reps = crate::bom::disk(session, within);
    let others = crate::numbers::others(session.root(), &crate::check::elsewhere(within));
    let world = crate::rollup::World::load(&cat, &others);
    let r = crate::rollup::of(&world, &mut reps, &at);
    let mut v = show_of(&world, &r, &id, regulation, day);
    v["rev"] = json!(rev.unwrap_or("working"));
    let mut faults: Vec<Value> = crate::rollup::findings(&cat, &r)
        .into_iter()
        .chain(crate::compliance::evidence(&cat, day))
        .filter(|f| f.error.details["item"] == json!(id))
        .map(|f| f.to_json())
        .collect();
    faults.sort_by(|a, b| a["regulation"].as_str().cmp(&b["regulation"].as_str()));
    v["findings"] = json!(faults);
    Ok(v)
}

/// How `compliance.list` asks.
#[derive(Clone, Debug, Default)]
pub struct ListAsk {
    pub regulation: Option<String>,
    pub status: Option<String>,
    pub declared: Option<String>,
    pub expiring: bool,
    pub fresh: bool,
    pub limit: Option<usize>,
    pub within: Vec<String>,
}

fn bad_param(param: &str, value: &str, allowed: &str) -> Error {
    Error::new(
        Code::InvalidParam,
        format!("{param} {value:?}: one of {allowed}"),
    )
    .with("param", param)
}

/// `compliance list`: own items in ID order by effective status, under
/// one regulation or each, with counts over every item.
pub fn list(session: &mut Session, ask: &ListAsk, day: &crate::day::Day) -> Result<Value> {
    if let Some(k) = &ask.regulation {
        regulation_known(session, k)?;
    }
    let status = match &ask.status {
        None => None,
        Some(s) => Some(Status::parse(s).ok_or_else(|| {
            bad_param(
                "status",
                s,
                "compliant, exempt, contains, not_compliant, not_applicable, unknown",
            )
        })?),
    };
    if let Some(d) = &ask.declared
        && !["own", "supplied", "rolled", "none"].contains(&d.as_str())
    {
        return Err(bad_param("declared", d, "own, supplied, rolled, none"));
    }
    let r = if ask.fresh {
        let mut reps = crate::bom::disk(session, &ask.within);
        let others = crate::numbers::others(session.root(), &crate::check::elsewhere(&ask.within));
        let world = crate::rollup::World::load(session.catalogue(), &others);
        std::sync::Arc::new(crate::rollup::of(
            &world,
            &mut reps,
            &crate::reps::At::Working,
        ))
    } else {
        session.rollup(&ask.within)
    };
    let cat = session.catalogue();
    let regs: Vec<(usize, &String)> = r
        .regulations
        .iter()
        .enumerate()
        .filter(|(_, k)| ask.regulation.as_ref().is_none_or(|o| o == *k))
        .collect();
    let evidence: Vec<crate::fault::Fault> = if ask.expiring {
        crate::compliance::evidence(cat, day)
            .into_iter()
            .filter(|f| {
                matches!(
                    f.error.code,
                    Code::ComplianceEvidenceExpired | Code::ComplianceEvidenceExpiring
                ) && ask
                    .regulation
                    .as_ref()
                    .is_none_or(|k| f.error.details["regulation"] == json!(k))
            })
            .collect()
    } else {
        Vec::new()
    };
    let expiring: std::collections::BTreeSet<&str> = evidence
        .iter()
        .filter_map(|f| f.error.details["item"].as_str())
        .collect();
    let mut counts = serde_json::Map::new();
    for (i, k) in &regs {
        let mut c: std::collections::BTreeMap<&str, u64> = Default::default();
        for id in cat.items.keys() {
            *c.entry(r.standing(id, *i).effective.as_str()).or_default() += 1;
        }
        counts.insert((*k).clone(), json!(c));
    }
    let limit = ask.limit.unwrap_or(1000);
    let mut total = 0usize;
    let mut rows = Vec::new();
    for (id, item) in &cat.items {
        let st: Vec<(&String, &crate::rollup::Standing)> =
            regs.iter().map(|(i, k)| (*k, r.standing(id, *i))).collect();
        let fits = st.iter().any(|(_, s)| {
            status.is_none_or(|x| s.effective == x)
                && ask.declared.as_deref().is_none_or(|d| match d {
                    "own" => s.own.is_some(),
                    "supplied" => s.supplied.is_some(),
                    "rolled" => s.rolled.is_some(),
                    _ => s.own.is_none() && s.supplied.is_none() && s.rolled.is_none(),
                })
        }) && (!ask.expiring || expiring.contains(id.as_str()));
        if !fits {
            continue;
        }
        total += 1;
        if rows.len() >= limit {
            continue;
        }
        let mut c = serde_json::Map::new();
        for (k, s) in st {
            let mut x = json!({"effective": s.effective.as_str()});
            if let Some(o) = s.own {
                x["own"] = json!(o.as_str());
            }
            if let Some(o) = s.supplied {
                x["supplied"] = json!(o.as_str());
            }
            if let Some(o) = s.rolled {
                x["rolled"] = json!(o.as_str());
            }
            c.insert(k.clone(), x);
        }
        rows.push(json!({"id": id, "number": item.number, "name": item.name, "compliance": c}));
    }
    let mut v = json!({"schema": crate::OUTPUT_SCHEMA, "as_of": day.as_str(), "total": total,
                       "count": rows.len(), "counts": counts, "items": rows});
    if ask.expiring {
        v["evidence"] = json!(crate::fault::list(&evidence));
    }
    Ok(v)
}

/// Items whose effective status differs between `a` (from) and `b` (to),
/// per regulation both or either declares: `{item, number, regulation,
/// from, to, through}`, `through` the children whose own status changed
/// too (at most 10). Items only on one side have `null` there. Ordered by
/// regulation, then `to` worst first, then ID.
pub fn diff_of(
    a: &crate::load::Catalogue,
    ra: &crate::rollup::Rollup,
    b: &crate::load::Catalogue,
    rb: &crate::rollup::Rollup,
    only: Option<&str>,
) -> Value {
    use crate::rollup::Child;
    let mut regs: Vec<&String> = ra.regulations.iter().chain(&rb.regulations).collect();
    regs.sort();
    regs.dedup();
    let mut rows: Vec<(String, Option<Status>, Id, Value)> = Vec::new();
    let ids: std::collections::BTreeSet<&Id> = a.items.keys().chain(b.items.keys()).collect();
    for k in regs {
        if only.is_some_and(|o| o != k) {
            continue;
        }
        let (ia, ib) = (ra.index(k), rb.index(k));
        for id in &ids {
            let sa = ia
                .filter(|_| a.items.contains_key(*id))
                .map(|i| ra.standing(id, i).effective);
            let sb = ib
                .filter(|_| b.items.contains_key(*id))
                .map(|i| rb.standing(id, i).effective);
            if sa == sb {
                continue;
            }
            let changed: Vec<crate::rollup::Key> = rb
                .children_of(&(b.manifest.project.clone(), (*id).clone()))
                .map(|kids| {
                    kids.iter()
                        .filter_map(|c| match c {
                            Child::Item(ck) => {
                                let was = ia.and_then(|i| ra.of_key(ck).map(|v| v[i].effective));
                                let now = ib.and_then(|i| rb.of_key(ck).map(|v| v[i].effective));
                                (was != now).then(|| ck.clone())
                            }
                            Child::Unknown(_) => None,
                        })
                        .take(10)
                        .collect()
                })
                .unwrap_or_default();
            let through: Vec<String> = changed.iter().map(|ck| ck.1.to_string()).collect();
            // Each with its number where this catalogue holds it (design
            // 1028, The service: the PR summary names children by number).
            let via: Vec<Value> = changed
                .iter()
                .map(|ck| {
                    let number = (ck.0 == b.manifest.project)
                        .then(|| b.items.get(&ck.1).map(|i| i.number.clone()))
                        .flatten();
                    json!({"item": ck.1, "number": number})
                })
                .collect();
            let number = b
                .items
                .get(*id)
                .or_else(|| a.items.get(*id))
                .map(|i| i.number.clone());
            rows.push((k.clone(), sb, (*id).clone(), json!({
                "item": id, "number": number, "regulation": k,
                "from": sa.map(Status::as_str), "to": sb.map(Status::as_str), "through": through, "via": via,
            })));
        }
    }
    rows.sort_by(|x, y| {
        (&x.0, x.1.unwrap_or(Status::NotApplicable), &x.2).cmp(&(
            &y.0,
            y.1.unwrap_or(Status::NotApplicable),
            &y.2,
        ))
    });
    let changes: Vec<Value> = rows.into_iter().map(|r| r.3).collect();
    json!({"schema": crate::OUTPUT_SCHEMA, "count": changes.len(), "changes": changes})
}

/// `compliance diff`: [`diff_of`] from `from` (`HEAD` by default) to `to`
/// (the working files by default), each side rolled up at its revision.
pub fn diff(
    session: &mut Session,
    from: Option<&str>,
    to: Option<&str>,
    regulation: Option<&str>,
    within: &[String],
) -> Result<Value> {
    let (a, at_a) = crate::bom::at_rev(session, Some(from.unwrap_or("HEAD")), None)?;
    let (b, at_b) = crate::bom::at_rev(session, to, None)?;
    let others = crate::numbers::others(session.root(), &crate::check::elsewhere(within));
    let mut reps = crate::bom::disk(session, within);
    let ra = crate::rollup::of(&crate::rollup::World::load(&a, &others), &mut reps, &at_a);
    let rb = crate::rollup::of(&crate::rollup::World::load(&b, &others), &mut reps, &at_b);
    let mut v = diff_of(&a, &ra, &b, &rb, regulation);
    v["from"] = json!(from.unwrap_or("HEAD"));
    v["to"] = json!(to.unwrap_or("working"));
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use serde_json::json;

    /// A catalogue with `rohs` (required, evidence) and `reach` declared,
    /// and items A-1 and A-2.
    pub(crate) fn declared() -> (tempfile::TempDir, std::path::PathBuf) {
        let (d, root) = catalogue();
        for (k, t) in [("rohs", "EU RoHS"), ("reach", "EU REACH")] {
            ask(
                &root,
                Request::SettingsEdit {
                    change: crate::settings::Change {
                        regulation: Some(k.into()),
                        regulation_title: Some(t.into()),
                        regulation_required: Some(k == "rohs"),
                        ..Default::default()
                    },
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        for n in ["A-1", "A-2"] {
            crate::server::tests::create(&root, n);
        }
        (d, root)
    }

    /// #1322: `compliance show` names the items its paths step through, so
    /// a window can show numbers, not IDs.
    #[test]
    fn show_names_the_items_on_its_paths() {
        let (_d, root) = declared();
        crate::server::tests::create(&root, "A-3");
        for (p, c) in [("A-1", "A-2"), ("A-2", "A-3")] {
            ask(
                &root,
                Request::BomAdd {
                    item: p.into(),
                    fields: crate::bom::LineFields {
                        child: Some(c.into()),
                        quantity: Some("1".into()),
                        ..Default::default()
                    },
                    expected_revision: None,
                },
            )
            .unwrap();
        }
        ask(
            &root,
            Request::ComplianceDeclare {
                items: vec!["A-3".into()],
                regulation: "rohs".into(),
                declaration: Declare {
                    status: "exempt".into(),
                    exemptions: vec!["7(a)".into()],
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let v = ask(
            &root,
            Request::ComplianceShow {
                item: "A-1".into(),
                regulation: Some("rohs".into()),
                rev: None,
                as_of: Some("2026-12-01".into()),
                within: vec![],
            },
        )
        .unwrap();
        let path = v["regulations"][0]["exemptions"][0]["path"].clone();
        assert_eq!(path.as_array().map(Vec::len), Some(2), "{v}");
        let numbers: Vec<&str> = path
            .as_array()
            .unwrap()
            .iter()
            .map(|id| v["numbers"][id.as_str().unwrap()].as_str().unwrap())
            .collect();
        assert_eq!(numbers, ["A-2", "A-3"], "{v}");
    }

    /// A document valid until `until` added, and `rohs` declared
    /// compliant on `item` with it as evidence.
    pub(crate) fn declare_with_cert(root: &std::path::Path, item: &str, until: &str) {
        let file = root.join(format!("cert-{until}.pdf"));
        std::fs::write(&file, format!("%PDF cert {until}")).unwrap();
        let added = ask(
            root,
            Request::DocumentAdd {
                file: Some(file.display().to_string()),
                number: Some(format!("CERT-{until}")),
                next: None,
                fields: crate::documents::New {
                    title: Some("RoHS certificate".into()),
                    doc_type: Some("certificate".into()),
                    valid_until: Some(until.into()),
                    ..Default::default()
                },
                storage: None,
                drive: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let doc = added["document"]["id"].as_str().unwrap().to_owned();
        ask(
            root,
            Request::ComplianceDeclare {
                items: vec![item.into()],
                regulation: "rohs".into(),
                declaration: Declare {
                    status: "compliant".into(),
                    evidence: vec![doc],
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
    }

    #[test]
    fn declarations_are_set_replaced_and_cleared() {
        let (_d, root) = declared();
        let declare = |items: &[&str], decl: Declare, aml: Option<&str>| {
            ask(
                &root,
                Request::ComplianceDeclare {
                    items: items.iter().map(|s| s.to_string()).collect(),
                    regulation: "rohs".into(),
                    declaration: decl,
                    aml: aml.map(str::to_owned),
                    expected_revision: None,
                },
            )
        };
        let v = declare(
            &["A-1", "A-2"],
            Declare {
                status: "exempt".into(),
                exemptions: vec!["7(a)".into()],
                as_of: Some("2026-09-14".into()),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 2);
        assert_eq!(
            v["items"][0]["compliance"]["rohs"]["exemptions"],
            json!(["7(a)"])
        );
        // Replaced whole.
        let v = declare(
            &["A-1"],
            Declare {
                status: "compliant".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap();
        assert_eq!(
            v["items"][0]["compliance"]["rohs"],
            json!({"status": "compliant"})
        );
        // Refused: an unknown regulation, a bad shape.
        let e = ask(
            &root,
            Request::ComplianceDeclare {
                items: vec!["A-1".into()],
                regulation: "prop65".into(),
                declaration: Declare {
                    status: "compliant".into(),
                    ..Default::default()
                },
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::ComplianceRegulationUnknown);
        let e = declare(
            &["A-1"],
            Declare {
                status: "exempt".into(),
                ..Default::default()
            },
            None,
        )
        .unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].clone()),
            (crate::error::Code::InvalidParam, json!("/exemptions"))
        );
        // On an AML entry: it must be one the item has.
        let e = declare(
            &["A-1"],
            Declare {
                status: "compliant".into(),
                ..Default::default()
            },
            Some("Acme:1"),
        )
        .unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidParam);
        // Cleared (undo needs a daemon: tests/cli.rs undoes it there).
        ask(
            &root,
            Request::ComplianceClear {
                items: vec!["A-1".into()],
                regulation: "rohs".into(),
                aml: None,
                expected_revision: None,
            },
        )
        .unwrap();
        let v = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap();
        assert!(v["item"].get("compliance").is_none(), "{v}");
        assert_eq!(v["item"]["format"], json!(null), "shown without its header");
    }

    #[test]
    fn show_without_regulations_answers_none() {
        let (_d, root) = catalogue();
        crate::server::tests::create(&root, "A-1");
        let v = ask(
            &root,
            Request::ComplianceShow {
                item: "A-1".into(),
                regulation: None,
                rev: None,
                as_of: Some("2026-06-15".into()),
                within: vec![],
            },
        )
        .unwrap();
        assert_eq!(v["regulations"], json!([]));
        assert_eq!(
            (v["number"].as_str(), v["as_of"].as_str()),
            (Some("A-1"), Some("2026-06-15"))
        );
        assert_eq!(v["findings"], json!([]));
    }

    #[test]
    fn show_gives_the_paths_behind_a_status() {
        use crate::bom::tests::{id, line};
        use crate::rollup::tests::{item, world_of};
        let mut kit = item("KIT", None);
        kit.bom = vec![line(1, "0000000000002", "1")];
        let mut sub = item("SUB", None);
        sub.bom = vec![line(2, "0000000000003", "1"), line(3, "0000000000004", "1")];
        let (cat, _) = world_of(vec![
            ("0000000000001", kit),
            ("0000000000002", sub),
            ("0000000000003", item("A", Some(Status::Exempt))),
            ("0000000000004", item("B", None)),
        ]);
        let world = crate::rollup::World::alone(&cat);
        let r = crate::rollup::of(
            &world,
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        let v = show_of(
            &world,
            &r,
            &id("0000000000001"),
            None,
            &crate::day::Day::parse("2026-01-01").unwrap(),
        );
        let rohs = &v["regulations"][0];
        assert_eq!(rohs["effective"], "unknown");
        assert_eq!(
            rohs["exemptions"],
            json!([{"exemption": "7(a)", "path": ["0000000000002", "0000000000003"]}])
        );
        assert_eq!(
            rohs["unknown"],
            json!([{"path": ["0000000000002", "0000000000004"], "why": "undeclared"}])
        );
    }

    #[test]
    fn list_filters_by_status_and_counts() {
        let (_d, root) = declared();
        let declare = |n: &str, s: &str| {
            ask(
                &root,
                Request::ComplianceDeclare {
                    items: vec![n.into()],
                    regulation: "rohs".into(),
                    declaration: Declare {
                        status: s.into(),
                        ..Default::default()
                    },
                    aml: None,
                    expected_revision: None,
                },
            )
            .unwrap()
        };
        declare("A-1", "compliant");
        let list = |status: Option<&str>| {
            ask(
                &root,
                Request::ComplianceList {
                    regulation: Some("rohs".into()),
                    status: status.map(Into::into),
                    declared: None,
                    expiring: false,
                    fresh: false,
                    as_of: Some("2026-01-01".into()),
                    limit: None,
                    within: vec![],
                },
            )
            .unwrap()
        };
        let v = list(None);
        assert_eq!(v["counts"]["rohs"], json!({"compliant": 1, "unknown": 1}));
        assert_eq!(v["total"], 2);
        let v = list(Some("unknown"));
        assert_eq!(v["items"][0]["number"], "A-2");
        // Cached per generation: a declaration is seen at once.
        declare("A-2", "not_compliant");
        assert_eq!(list(Some("not_compliant"))["total"], 1);
    }

    /// ryuplm 7.D (review of #1232): a child in another catalogue is in
    /// `via` by its ID, with no number: `diff_of` reads numbers only in
    /// this catalogue.
    #[test]
    fn via_names_another_catalogues_child_without_a_number() {
        use crate::bom::tests::line;
        use crate::rollup::tests::{item, world_of};
        let pid = crate::id::ProjectId::from_bytes([9; 16]);
        let theirs = |s: Status| {
            let dir = tempfile::tempdir().unwrap();
            let (t, _) = world_of(vec![("0000000000007", item("T", Some(s)))]);
            let tp = crate::testing::write_catalogue_with_project(dir.path(), &t, pid.clone());
            (dir, tp)
        };
        let (da, tp) = theirs(Status::Compliant);
        let (db, _) = theirs(Status::NotCompliant);
        let mut kit = item("KIT", None);
        kit.bom = vec![line(1, &format!("{tp}:0000000000007"), "1")];
        let (a, _) = world_of(vec![("0000000000001", kit.clone())]);
        let (b, _) = world_of(vec![("0000000000001", kit)]);
        let at = crate::reps::At::Working;
        let ra = crate::rollup::of(
            &crate::rollup::World::load(&a, &[da.path().to_path_buf()]),
            &mut crate::reps::Fixed::default(),
            &at,
        );
        let rb = crate::rollup::of(
            &crate::rollup::World::load(&b, &[db.path().to_path_buf()]),
            &mut crate::reps::Fixed::default(),
            &at,
        );
        let v = diff_of(&a, &ra, &b, &rb, None);
        assert_eq!(
            v["changes"],
            json!([{"item": "0000000000001", "number": "KIT", "regulation": "rohs",
                    "from": "compliant", "to": "not_compliant", "through": ["0000000000007"],
                    "via": [{"item": "0000000000007", "number": null}]}])
        );
    }

    #[test]
    fn diff_names_status_changes_and_their_children() {
        use crate::bom::tests::{id, line};
        use crate::rollup::tests::{item, world_of};
        let mut kit = item("KIT", None);
        kit.bom = vec![line(1, "0000000000002", "1")];
        let (a, _) = world_of(vec![
            ("0000000000001", kit.clone()),
            ("0000000000002", item("A", Some(Status::Compliant))),
        ]);
        let (b, _) = world_of(vec![
            ("0000000000001", kit),
            ("0000000000002", item("A", Some(Status::NotCompliant))),
        ]);
        let ra = crate::rollup::of(
            &crate::rollup::World::alone(&a),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        let rb = crate::rollup::of(
            &crate::rollup::World::alone(&b),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        let v = diff_of(&a, &ra, &b, &rb, None);
        assert_eq!(
            v["changes"],
            json!([
                {"item": "0000000000001", "number": "KIT", "regulation": "rohs", "from": "compliant", "to": "not_compliant",
                 "through": ["0000000000002"], "via": [{"item": "0000000000002", "number": "A"}]},
                {"item": "0000000000002", "number": "A", "regulation": "rohs", "from": "compliant", "to": "not_compliant",
                 "through": [], "via": []},
            ])
        );
        let _ = id;
    }
}
