//! What a query selects (ryueda 19.C, #1584): on a sheet, a block's
//! items by reference path (`refs.rs`' forms); boards are
//! [`crate::board::select`]. The answer of `query` and the references
//! `selection.set {query}` sets.

use crate::conn::Node;
use crate::error::{Code, Error, Result};
use crate::project::{Project, SELF};
use crate::query::{Kind, Query, Subject};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The most references `query` lists; the rest are counted.
pub const QUERY_MAX: usize = 10_000;

/// Block `block`'s items `q` matches, by reference path, sorted.
pub fn sheet(p: &Project, block: &str, q: &Query) -> Result<Vec<(String, Kind)>> {
    q.check()?;
    if q.has_within() {
        return Err(Error::new(
            Code::QueryInvalid,
            "within measures copper: ask it of a board",
        )
        .with("term", "within"));
    }
    let b = crate::write::block(p, block)?;
    let bid = b.id.clone();
    let path = |rest: &str| format!("{bid}/{rest}");
    let name_of = |n: &Node| -> Option<String> {
        match n {
            Node::Net(id) => b
                .nets
                .get(id)
                .and_then(|x| x.item.as_ref().ok())
                .map(|x| x.name.clone()),
            Node::Rail(id) => p
                .conn
                .rails
                .get(id)
                .and_then(|r| r.item.as_ref().ok())
                .map(|r| r.name.clone()),
            Node::Port(id) => Some(id.to_string()),
            Node::Nc | Node::Bus(_) | Node::Harness(_) => None,
        }
    };
    let found = sheet_findings(p, &bid);
    let empty = BTreeSet::new();
    let mut out: Vec<(String, Kind)> = Vec::new();
    let mut offer = |r: String, s: Subject| {
        if q.matches(&s) {
            out.push((r, s.kind.expect("every sheet subject has a kind")));
        }
    };
    let mut rails: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (cid, c) in &b.components {
        let Ok(c) = c.item.as_ref() else { continue };
        let lc = p.libcomp(SELF, &c.of).ok();
        let mut params: BTreeMap<String, String> =
            lc.map(|l| l.parameters.clone()).unwrap_or_default();
        params.extend(c.parameters.clone());
        let value = c
            .value
            .clone()
            .or_else(|| lc.map(|l| l.value.clone()).filter(|v| !v.is_empty()));
        let category = lc.map(|l| l.category().0.as_str().to_owned());
        let footprint = c
            .footprint
            .as_ref()
            .or_else(|| lc.and_then(|l| l.footprints.first()).map(|u| &u.footprint))
            .map(|f| f.id.to_string());
        let designator = c.refdes.clone().unwrap_or_else(|| cid.to_string());
        let r = path(cid.as_str());
        offer(
            r.clone(),
            Subject {
                reference: Some(&r),
                kind: Some(Kind::Part),
                part: Some(&designator),
                value: value.as_deref(),
                footprint: footprint.as_deref(),
                tags: Some(&c.tags),
                params: Some(&params),
                category: category.as_deref(),
                findings: Some(found.get(&r).unwrap_or(&empty)),
                ..Subject::default()
            },
        );
        // Its pins: the symbol's, each with what it connects to.
        let numbers: BTreeSet<String> = match crate::partcmd::placed(p, &c.of) {
            Ok((_, s)) => s.pins.keys().cloned().collect(),
            Err(_) => c.pins.keys().cloned().collect(),
        };
        for n in numbers {
            let node = c.pins.get(&n);
            if let Some(Node::Rail(id)) = node {
                rails.insert(
                    id.to_string(),
                    p.conn
                        .rails
                        .get(id)
                        .and_then(|x| x.item.as_ref().ok())
                        .and_then(|x| x.class.as_ref())
                        .map(|x| x.to_string()),
                );
            }
            let net = node.and_then(name_of);
            let pr = path(&format!("{cid}/{n}"));
            offer(
                pr.clone(),
                Subject {
                    reference: Some(&pr),
                    kind: Some(Kind::Pin),
                    part: Some(&designator),
                    net: net.as_deref(),
                    findings: Some(found.get(&pr).unwrap_or(&empty)),
                    ..Subject::default()
                },
            );
        }
    }
    for (nid, n) in &b.nets {
        let Ok(n) = n.item.as_ref() else { continue };
        let partner = n
            .pair
            .as_ref()
            .and_then(|x| b.nets.get(&x.with))
            .and_then(|x| x.item.as_ref().ok())
            .map(|x| x.name.clone());
        let r = path(nid.as_str());
        offer(
            r.clone(),
            Subject {
                reference: Some(&r),
                kind: Some(Kind::Net),
                net: Some(&n.name),
                class: n.class.as_ref().map(|x| x.as_str()),
                diff_pair: partner.as_deref(),
                tags: Some(&n.tags),
                ..Subject::default()
            },
        );
    }
    for (id, class) in &rails {
        let name = p
            .conn
            .rails
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .and_then(|(_, r)| r.item.as_ref().ok())
            .map(|r| r.name.clone());
        let r = path(&format!("rail:{id}"));
        offer(
            r.clone(),
            Subject {
                reference: Some(&r),
                kind: Some(Kind::Rail),
                net: name.as_deref(),
                class: class.as_deref(),
                ..Subject::default()
            },
        );
    }
    if let Ok(block) = b.block.item.as_ref() {
        for id in block.ports.keys() {
            let r = path(&format!("port:{id}"));
            offer(
                r.clone(),
                Subject {
                    reference: Some(&r),
                    kind: Some(Kind::Port),
                    net: Some(id.as_str()),
                    ..Subject::default()
                },
            );
        }
        for id in block.buses.keys() {
            let r = path(&format!("bus:{id}"));
            offer(
                r.clone(),
                Subject {
                    reference: Some(&r),
                    kind: Some(Kind::Bus),
                    ..Subject::default()
                },
            );
        }
    }
    for id in b.instances.keys() {
        let r = path(&format!("instance:{id}"));
        offer(
            r.clone(),
            Subject {
                reference: Some(&r),
                kind: Some(Kind::Sheet),
                ..Subject::default()
            },
        );
    }
    if let Some(Ok(l)) = b.layout.as_ref() {
        for k in l.regions.keys() {
            let r = path(&format!("region:{k}"));
            offer(
                r.clone(),
                Subject {
                    reference: Some(&r),
                    kind: Some(Kind::Region),
                    ..Subject::default()
                },
            );
        }
        for k in l.notes.keys() {
            let r = path(&format!("note:{k}"));
            offer(
                r.clone(),
                Subject {
                    reference: Some(&r),
                    kind: Some(Kind::Note),
                    ..Subject::default()
                },
            );
        }
        for (net_key, labels) in &l.labels {
            let name = b
                .net(net_key)
                .ok()
                .flatten()
                .and_then(|id| b.nets[id].item.as_ref().ok())
                .map(|n| n.name.clone());
            for lab in labels {
                let r = crate::schem::ref_path(&bid, &format!("label:{net_key}@{}", lab.on));
                offer(
                    r.clone(),
                    Subject {
                        reference: Some(&r),
                        kind: Some(Kind::Label),
                        net: name.as_deref().or(Some(lab.text.as_str())),
                        ..Subject::default()
                    },
                );
            }
        }
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// The block's references open ERC findings name, with their codes:
/// each design placing the block, its findings mapped by
/// [`occurrence_findings`].
fn sheet_findings(p: &Project, block: &crate::id::Id) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for d in p.conn.designs.keys() {
        let Ok(n) = crate::netlist::flatten(p, d) else {
            continue;
        };
        let mine: Vec<(String, String)> = n
            .occurrences
            .iter()
            .filter(|o| &o.block == block)
            .map(|o| (o.reference.clone(), o.component.to_string()))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let Ok(found) = crate::erc::check_design(p, d) else {
            continue;
        };
        let found = found.into_iter().filter(|f| f.waived.is_none()).map(|f| {
            let code = serde_json::to_value(f.code)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            (code, f.refs)
        });
        for (r, codes) in occurrence_findings(block.as_str(), &mine, found) {
            out.entry(r).or_default().extend(codes);
        }
    }
    out
}

/// Findings' references (`<design>:<occurrence>`, and a pin's under it)
/// as block `block`'s reference paths, given the block's occurrences
/// (reference, component); a pin's finding names its component too.
fn occurrence_findings(
    block: &str,
    occs: &[(String, String)],
    found: impl IntoIterator<Item = (String, Vec<String>)>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut out: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (code, refs) in found {
        for r in &refs {
            for (occ, component) in occs {
                let part = format!("{block}/{component}");
                if r == occ {
                    out.entry(part).or_default().insert(code.clone());
                } else if let Some(pin) = r.strip_prefix(&format!("{occ}/")) {
                    out.entry(format!("{part}/{pin}"))
                        .or_default()
                        .insert(code.clone());
                    out.entry(part).or_default().insert(code.clone());
                }
            }
        }
    }
    out
}

/// A query as asked: the text form, or the JSON form checked.
pub fn read(v: &Value) -> Result<Query> {
    match v {
        Value::String(t) => crate::querytext::parse(t),
        other => {
            let q: Query = serde_json::from_value(other.clone()).map_err(|e| {
                Error::new(Code::QueryInvalid, format!("the query doesn't read: {e}"))
                    .with("term", other.to_string())
                    .with("keys", crate::querytext::KEYS)
            })?;
            q.check()?;
            Ok(q)
        }
    }
}

/// A board's kept check and scene owners, as `query` matches them.
pub type Held = (
    std::sync::Arc<crate::board::drc::BoardCheck>,
    std::sync::Arc<Vec<crate::board::scene::Owner>>,
);

/// The scope a query runs over: exactly one of a board and a block.
pub enum Scope<'a> {
    Board(&'a str),
    Block(&'a str),
}

pub fn scope<'a>(board: Option<&'a str>, block: Option<&'a str>) -> Result<Scope<'a>> {
    match (board, block) {
        (Some(b), None) => Ok(Scope::Board(b)),
        (None, Some(k)) => Ok(Scope::Block(k)),
        _ => Err(Error::new(
            Code::Usage,
            "name what to query: --board B or --block K, one of them",
        )),
    }
}

/// `query` over `p` (the working files' or a revision's): a board's
/// check and owners come from `board` — the session's kept ones for the
/// working files, built for a revision.
pub fn run(
    p: &Project,
    v: &Value,
    scope: Scope,
    board: &mut dyn FnMut(&crate::id::Id) -> Result<Held>,
    limit: usize,
) -> Result<Value> {
    let q = read(v)?;
    match scope {
        Scope::Board(name) => {
            let b = crate::board::cmd::find(p, name)?;
            let (c, owners) = board(&b.id)?;
            let stage = crate::profile::stage("query.facts");
            let f = crate::board::select::facts(p, b, &c, &q);
            drop(stage);
            let stage = crate::profile::stage("query.select");
            let hits = crate::board::select::select(&f, &owners, &q)?;
            drop(stage);
            let _stage = crate::profile::stage("query.answer");
            let mut v = answer(&q, json!({"board": b.id}), &hits, limit);
            let named = rails_by_name(p, &q);
            if !named.is_empty() {
                v["warnings"] = json!(named);
            }
            Ok(v)
        }
        Scope::Block(k) => {
            let hits = sheet(p, k, &q)?;
            Ok(answer(&q, json!({"block": k}), &hits, limit))
        }
    }
}

/// A line for each `net=` that is a rail's name: a rail's net goes by its
/// ID on a board (`rail:gnd`), so `net=GND` finds none of its copper, and
/// a bare 0 would read as there being none (#2204).
fn rails_by_name(p: &Project, q: &Query) -> Vec<String> {
    let mut out = Vec::new();
    q.walk("", &mut |_, t| {
        let Query::Net(n) = t else { return };
        for (id, r) in &p.conn.rails {
            if r.item
                .as_ref()
                .is_ok_and(|r| r.name.eq_ignore_ascii_case(n))
            {
                let line =
                    format!("{n} is a rail, and a rail's net goes by its ID: write net=rail:{id}");
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    });
    out
}

/// `query`'s answer: the parsed query in both forms, the scope, the
/// count of each kind and the references, at most `limit` (`query`
/// lists [`QUERY_MAX`]).
pub fn answer(q: &Query, scope: Value, hits: &[(String, Kind)], limit: usize) -> Value {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (_, k) in hits {
        *kinds.entry(k.as_str()).or_default() += 1;
    }
    let mut v = json!({
        "query": q,
        "text": crate::querytext::to_text(q),
        "scope": scope,
        "count": hits.len(),
        "kinds": kinds,
        "refs": hits.iter().take(limit).map(|(r, _)| r).collect::<Vec<_>>(),
    });
    if hits.len() > limit {
        v["truncated"] = json!(hits.len() - limit);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erc_findings_map_to_the_block_s_components_and_pins() {
        let occs = [
            ("d:s1/u1".to_owned(), "u1".to_owned()),
            ("d:s2/u1".to_owned(), "u1".to_owned()),
        ];
        let found = [
            ("pin_unconnected".to_owned(), vec!["d:s1/u1/7".to_owned()]),
            (
                "part_unidentified".to_owned(),
                vec!["d:s2/u1".to_owned(), "d:r9".to_owned()],
            ),
        ];
        let m = occurrence_findings("sensor", &occs, found);
        assert!(m["sensor/u1/7"].contains("pin_unconnected"));
        assert!(
            m["sensor/u1"].contains("pin_unconnected"),
            "a pin's finding names its part"
        );
        assert!(m["sensor/u1"].contains("part_unidentified"));
        assert_eq!(m.len(), 2, "{m:?}");
    }
}
