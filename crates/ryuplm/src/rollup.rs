//! Rollups (design 1028): every item's effective status under each
//! regulation its catalogue declares, from its own declaration, its AML's
//! and its BOM's, through own lines and representations' lines, across
//! the catalogues a check searches. Worked out, never stored.

use crate::compliance::Status;
use crate::fault::{Fault, Severity};
use crate::id::{Id, ProjectId};
use crate::load::Catalogue;
use crate::reps::{At, Reps};
use std::collections::{BTreeMap, HashMap};

/// The causes kept per node and regulation.
pub const CAUSES: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Why {
    /// No declaration, own or supplied, and no lines: or an AML entry
    /// that declares nothing.
    Undeclared,
    /// A representation's child no item links.
    Unlinked,
    /// A child no catalogue searched holds.
    Unresolved,
    /// A representation that couldn't be read, or a file of one.
    Unreadable,
    /// A child on a loop.
    Cycle,
}

impl Why {
    pub fn as_str(self) -> &'static str {
        match self {
            Why::Undeclared => "undeclared",
            Why::Unlinked => "unlinked",
            Why::Unresolved => "unresolved",
            Why::Unreadable => "unreadable",
            Why::Cycle => "cycle",
        }
    }
}

/// Why something is unknown: the child (`<project>:<id>` for another
/// catalogue's, the item ID for this one's, `aml:<maker>/<mpn>` for an
/// entry, `<product>:<project>:<part>` for a representation's child), or
/// `None` for the item itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cause {
    pub child: Option<String>,
    pub why: Why,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Standing {
    pub in_scope: bool,
    pub own: Option<Status>,
    pub supplied: Option<Status>,
    pub rolled: Option<Status>,
    pub effective: Status,
    /// When effective is unknown: its immediate causes, at most [`CAUSES`].
    pub causes: Vec<Cause>,
    /// Causes beyond those listed.
    pub more: usize,
}

/// A node: an item of some catalogue of the world.
pub type Key = (ProjectId, Id);

/// One of a node's children.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Child {
    Item(Key),
    Unknown(Cause),
}

/// This catalogue and the others a check searches, by project ID.
pub struct World<'a> {
    pub own: &'a Catalogue,
    pub others: BTreeMap<ProjectId, Catalogue>,
}

impl<'a> World<'a> {
    pub fn alone(own: &'a Catalogue) -> World<'a> {
        World {
            own,
            others: BTreeMap::new(),
        }
    }

    /// `own` and every catalogue under `folders` (as
    /// `bom::foreign_children` reads them): the first holding a project ID
    /// wins; `own`'s project is never replaced.
    pub fn load(own: &'a Catalogue, folders: &[std::path::PathBuf]) -> World<'a> {
        let mut others = BTreeMap::new();
        for p in folders {
            if let Ok(c) = Catalogue::load(&crate::source::Folder(p))
                && c.manifest.project != own.manifest.project
            {
                others.entry(c.manifest.project.clone()).or_insert(c);
            }
        }
        World { own, others }
    }

    pub fn catalogue(&self, p: &ProjectId) -> Option<&Catalogue> {
        if *p == self.own.manifest.project {
            Some(self.own)
        } else {
            self.others.get(p)
        }
    }
}

pub struct Rollup {
    /// The own catalogue's regulations, in key order: a standing's index.
    pub regulations: Vec<String>,
    pub own: ProjectId,
    /// Every node walked, by key, and the own catalogue's by item ID: an
    /// index into `standings` and `children`.
    index: HashMap<Key, u32>,
    own_index: HashMap<Id, u32>,
    standings: Vec<Vec<Standing>>,
    children: Vec<Vec<Child>>,
}

impl Rollup {
    /// Item `id` of the own catalogue under regulation index `r`.
    pub fn standing(&self, id: &Id, r: usize) -> &Standing {
        &self.standings[self.own_index[id] as usize][r]
    }

    pub fn of_key(&self, k: &Key) -> Option<&Vec<Standing>> {
        self.index.get(k).map(|n| &self.standings[*n as usize])
    }

    /// A node's children, as the walk read them.
    pub fn children_of(&self, k: &Key) -> Option<&Vec<Child>> {
        self.index.get(k).map(|n| &self.children[*n as usize])
    }

    pub fn index(&self, regulation: &str) -> Option<usize> {
        self.regulations.iter().position(|r| r == regulation)
    }
}

/// The children of `key` and the causes its representations give, read
/// through `bom::of` (its own lines, then its links' lines).
fn children_of(
    world: &World,
    linked: &mut HashMap<ProjectId, BTreeMap<crate::links::Key, Id>>,
    key: &Key,
    reps: &mut dyn Reps,
    at: &At,
) -> Vec<Child> {
    let (p, id) = key;
    let cat = world
        .catalogue(p)
        .expect("a node's catalogue is in the world");
    let item = &cat.items[id];
    // No links: the own lines alone, without building joined lines
    // (100,000 items, plan 7.A's bar).
    if item.links.is_empty() {
        return item
            .bom
            .iter()
            .map(|l| {
                let cp = l.item.catalogue.clone().unwrap_or_else(|| p.clone());
                let held = world
                    .catalogue(&cp)
                    .is_some_and(|c| c.items.contains_key(&l.item.item));
                if held {
                    Child::Item((cp, l.item.item.clone()))
                } else {
                    Child::Unknown(Cause {
                        child: Some(l.item.text()),
                        why: Why::Unresolved,
                    })
                }
            })
            .collect();
    }
    let l = linked
        .entry(p.clone())
        .or_insert_with(|| crate::links::linked(cat));
    // Representations of other catalogues' items are read at their
    // working files.
    let here = if *p == world.own.manifest.project {
        at.clone()
    } else {
        At::Working
    };
    let (lines, faults) = crate::bom::of(cat, l, id, reps, &here);
    let mut out = Vec::new();
    for j in &lines {
        match &j.item {
            Some(r) => {
                let cp = r.catalogue.clone().unwrap_or_else(|| p.clone());
                let held = world
                    .catalogue(&cp)
                    .is_some_and(|c| c.items.contains_key(&r.item));
                out.push(if held {
                    Child::Item((cp, r.item.clone()))
                } else {
                    Child::Unknown(Cause {
                        child: Some(r.text()),
                        why: Why::Unresolved,
                    })
                });
            }
            None => {
                let what = j.child.as_ref().map(|(product, project, part)| {
                    format!(
                        "{product}:{}:{part}",
                        project.as_ref().map(|p| p.to_string()).unwrap_or_default()
                    )
                });
                out.push(Child::Unknown(Cause {
                    child: what,
                    why: Why::Unlinked,
                }));
            }
        }
    }
    for f in faults {
        if crate::bom::incomplete(&f) {
            let d = |k: &str| f.error.details[k].as_str().unwrap_or("");
            // The representation it is of, when only a file of it is unread.
            let child = match f.error.code {
                crate::error::Code::BomUnread | crate::error::Code::BomUncounted => {
                    format!("{}:{}:{}", d("product"), d("project"), d("part"))
                }
                _ => d("product").to_owned(),
            };
            out.push(Child::Unknown(Cause {
                child: Some(child),
                why: Why::Unreadable,
            }));
        }
    }
    out
}

/// A node's standings once its children's are known.
fn finish(
    world: &World,
    regs: &[String],
    key: &Key,
    kids: &[Child],
    kix: &[Option<u32>],
    child: &impl Fn(u32, usize) -> Option<Status>,
) -> Vec<Standing> {
    let cat = world.catalogue(&key.0).expect("in the world");
    let item = &cat.items[&key.1];
    let entries: Vec<crate::aml::Entry> = item
        .aml
        .iter()
        .enumerate()
        .filter_map(|(i, v)| crate::aml::Entry::from_json(v, &format!("/aml/{i}")).ok())
        .filter(|e| e.status != crate::aml::Status::Obsolete)
        .collect();
    regs.iter()
        .enumerate()
        .map(|(r, k)| {
            let Some(reg) = cat.manifest.compliance.regulations.get(k) else {
                return unknown(
                    vec![Cause {
                        child: None,
                        why: Why::Undeclared,
                    }],
                    None,
                    None,
                    None,
                );
            };
            if !reg.applies(item) {
                return Standing {
                    in_scope: false,
                    own: None,
                    supplied: None,
                    rolled: None,
                    effective: Status::NotApplicable,
                    causes: vec![],
                    more: 0,
                };
            }
            let own = item.compliance.get(k).map(|d| d.status);
            let mut causes = Vec::new();
            let supplied = (!entries.is_empty()).then(|| {
                Status::worst(entries.iter().map(|e| match e.compliance.get(k) {
                    Some(d) => d.status,
                    None => {
                        causes.push(Cause {
                            child: Some(format!("aml:{}/{}", e.manufacturer, e.mpn)),
                            why: Why::Undeclared,
                        });
                        Status::Unknown
                    }
                }))
            });
            let rolled = (!kids.is_empty()).then(|| {
                Status::worst(kids.iter().zip(kix).map(|(c, n)| match (c, n) {
                    (Child::Item(ck), Some(n)) => match child(*n, r) {
                        // Still on the walk's stack: a loop.
                        None => {
                            causes.push(Cause {
                                child: Some(child_text(world, ck)),
                                why: Why::Cycle,
                            });
                            Status::Unknown
                        }
                        Some(s) => {
                            if s == Status::Unknown {
                                causes.push(Cause {
                                    child: Some(child_text(world, ck)),
                                    why: Why::Undeclared,
                                });
                            }
                            s
                        }
                    },
                    (Child::Unknown(cause), _) => {
                        causes.push(cause.clone());
                        Status::Unknown
                    }
                    (Child::Item(_), None) => Status::Unknown,
                }))
            });
            let effective = match own {
                Some(o) => o,
                None if rolled.is_some() || supplied.is_some() => {
                    Status::worst(rolled.into_iter().chain(supplied))
                }
                None => {
                    causes.push(Cause {
                        child: None,
                        why: Why::Undeclared,
                    });
                    Status::Unknown
                }
            };
            if effective == Status::Unknown {
                unknown(causes, own, supplied, rolled)
            } else {
                Standing {
                    in_scope: true,
                    own,
                    supplied,
                    rolled,
                    effective,
                    causes: vec![],
                    more: 0,
                }
            }
        })
        .collect()
}

fn unknown(
    mut causes: Vec<Cause>,
    own: Option<Status>,
    supplied: Option<Status>,
    rolled: Option<Status>,
) -> Standing {
    let more = causes.len().saturating_sub(CAUSES);
    causes.truncate(CAUSES);
    Standing {
        in_scope: true,
        own,
        supplied,
        rolled,
        effective: Status::Unknown,
        causes,
        more,
    }
}

/// A child as causes name it: its ID in the own catalogue, else
/// `<project>:<id>`.
pub fn child_text(world: &World, k: &Key) -> String {
    if k.0 == world.own.manifest.project {
        k.1.to_string()
    } else {
        format!("{}:{}", k.0, k.1)
    }
}

/// Every own item's standings (design 1028's Rollups): a post-order walk
/// with an explicit stack, each node once, its children read through
/// [`crate::bom::of`] and kept.
pub fn of(world: &World, reps: &mut dyn Reps, at: &At) -> Rollup {
    let regs: Vec<String> = world
        .own
        .manifest
        .compliance
        .regulations
        .keys()
        .cloned()
        .collect();
    let own = world.own.manifest.project.clone();
    // Nodes by index: each key cloned once, when first met.
    let mut index: HashMap<Key, u32> = HashMap::new();
    let mut keys: Vec<Key> = Vec::new();
    // 0 not yet visited, 1 on the walk's stack, 2 done.
    let mut state: Vec<u8> = Vec::new();
    let mut standings: Vec<Option<Vec<Standing>>> = Vec::new();
    let mut children: Vec<Option<Vec<Child>>> = Vec::new();
    let mut kids_ix: Vec<Vec<Option<u32>>> = Vec::new();
    let mut linked = HashMap::new();
    let node = |k: Key,
                index: &mut HashMap<Key, u32>,
                keys: &mut Vec<Key>,
                state: &mut Vec<u8>,
                standings: &mut Vec<Option<Vec<Standing>>>,
                children: &mut Vec<Option<Vec<Child>>>,
                kids_ix: &mut Vec<Vec<Option<u32>>>|
     -> u32 {
        if let Some(n) = index.get(&k) {
            return *n;
        }
        let n = keys.len() as u32;
        index.insert(k.clone(), n);
        keys.push(k);
        state.push(0);
        standings.push(None);
        children.push(None);
        kids_ix.push(Vec::new());
        n
    };
    let mut own_index: HashMap<Id, u32> = HashMap::with_capacity(world.own.items.len());
    for id in world.own.items.keys() {
        let root = node(
            (own.clone(), id.clone()),
            &mut index,
            &mut keys,
            &mut state,
            &mut standings,
            &mut children,
            &mut kids_ix,
        );
        own_index.insert(id.clone(), root);
        if state[root as usize] == 2 {
            continue;
        }
        // (node, index of the next child to visit)
        let mut stack: Vec<(u32, usize)> = vec![(root, 0)];
        state[root as usize] = 1;
        while let Some(&(n, next)) = stack.last() {
            let nu = n as usize;
            if children[nu].is_none() {
                let kids = children_of(world, &mut linked, &keys[nu], reps, at);
                let ix: Vec<Option<u32>> = kids
                    .iter()
                    .map(|c| match c {
                        Child::Item(k) => Some(node(
                            k.clone(),
                            &mut index,
                            &mut keys,
                            &mut state,
                            &mut standings,
                            &mut children,
                            &mut kids_ix,
                        )),
                        Child::Unknown(_) => None,
                    })
                    .collect();
                children[nu] = Some(kids);
                kids_ix[nu] = ix;
            }
            let step = kids_ix[nu][next..]
                .iter()
                .position(|c| c.is_some_and(|c| state[c as usize] == 0));
            match step {
                Some(s) => {
                    let c = kids_ix[nu][next + s].expect("an item");
                    stack.last_mut().expect("non-empty").1 = next + s + 1;
                    state[c as usize] = 1;
                    stack.push((c, 0));
                }
                None => {
                    let kids = children[nu].as_deref().unwrap_or(&[]);
                    let got = |c: u32, r: usize| -> Option<Status> {
                        match state[c as usize] {
                            1 => None,
                            _ => Some(
                                standings[c as usize]
                                    .as_ref()
                                    .map_or(Status::Unknown, |v| v[r].effective),
                            ),
                        }
                    };
                    let s = finish(world, &regs, &keys[nu], kids, &kids_ix[nu], &got);
                    standings[nu] = Some(s);
                    state[nu] = 2;
                    stack.pop();
                }
            }
        }
    }
    Rollup {
        regulations: regs,
        own,
        index,
        own_index,
        standings: standings
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect(),
        children: children
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect(),
    }
}

/// `check`'s compliance block: own items by effective status, per
/// regulation.
pub fn counts(cat: &Catalogue, r: &Rollup) -> serde_json::Value {
    let mut out = serde_json::Map::new();
    for (i, k) in r.regulations.iter().enumerate() {
        let mut c: BTreeMap<&str, u64> = BTreeMap::new();
        for id in cat.items.keys() {
            *c.entry(r.standing(id, i).effective.as_str()).or_default() += 1;
        }
        out.insert(k.clone(), serde_json::json!(c));
    }
    serde_json::Value::Object(out)
}

/// `check`'s rollup findings, source `compliance`, warnings, per own item
/// in ID order, by regulation: `compliance_conflict` (an own claim of
/// compliant or exempt that its BOM or AML is known to refute) and, under
/// a required regulation, `compliance_undeclared`.
pub fn findings(cat: &Catalogue, r: &Rollup) -> Vec<Fault> {
    crate::judge::per_item(cat, |id, _| item_findings(cat, r, id))
}

/// Item `id`'s [`findings`], by regulation.
fn item_findings(cat: &Catalogue, r: &Rollup, id: &Id) -> Vec<Fault> {
    use crate::error::{Code, Error};
    let mut out = Vec::new();
    for (i, k) in r.regulations.iter().enumerate() {
        let s = r.standing(id, i);
        let reg = &cat.manifest.compliance.regulations[k];
        if let Some(o) = s.own
            && matches!(o, Status::Compliant | Status::Exempt)
            && (s.rolled.is_some_and(Status::refutes_claim)
                || s.supplied.is_some_and(Status::refutes_claim))
        {
            let mut e = Error::new(
                Code::ComplianceConflict,
                format!(
                    "item {id}: declares {k} {}, but its parts are known to be worse",
                    o.as_str()
                ),
            )
            .with("item", id)
            .with("regulation", k)
            .with("own", o.as_str())
            .with("pointer", format!("/compliance/{k}"))
            .with("source", "compliance");
            if let Some(x) = s.rolled {
                e = e.with("rolled", x.as_str());
            }
            if let Some(x) = s.supplied {
                e = e.with("supplied", x.as_str());
            }
            out.push(Fault::of(Severity::Warning, e));
        }
        if reg.required && s.effective == Status::Unknown {
            out.push(Fault::of(Severity::Warning, undeclared(id, k, s)));
        }
    }
    out
}

/// `compliance_undeclared` for `id` under `k`: in findings and in release
/// readiness.
pub fn undeclared(id: &Id, k: &str, s: &Standing) -> crate::error::Error {
    use crate::error::{Code, Error};
    let causes: Vec<serde_json::Value> = s
        .causes
        .iter()
        .map(|c| serde_json::json!({"child": c.child, "why": c.why.as_str()}))
        .collect();
    Error::new(
        Code::ComplianceUndeclared,
        format!("item {id}: no known {k} status; declare it, or its parts'"),
    )
    .with("item", id)
    .with("regulation", k)
    .with("pointer", format!("/compliance/{k}"))
    .with("causes", causes)
    .with("more", s.more)
    .with("source", "compliance")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::bom::tests::{id, line};
    use crate::compliance::{Declaration, Status::*};
    use crate::item::Item;

    /// A manifest declaring `rohs` (classes: none, all items) over `items`.
    pub(crate) fn world_of(
        items: Vec<(&str, Item)>,
    ) -> (crate::load::Catalogue, BTreeMap<String, Vec<u8>>) {
        let mut f = crate::judge::tests::files(&[], None, &items);
        let mut m = crate::catalogue::Manifest::read(&f[crate::catalogue::MANIFEST]).unwrap();
        m.compliance.regulations.insert(
            "rohs".into(),
            crate::regulation::Regulation {
                title: "RoHS".into(),
                ..Default::default()
            },
        );
        f.insert(crate::catalogue::MANIFEST.into(), m.to_text().into_bytes());
        (crate::load::Catalogue::load(&f).unwrap(), f)
    }

    pub(crate) fn item(n: &str, status: Option<crate::compliance::Status>) -> Item {
        let mut i = Item::new(n);
        if let Some(s) = status {
            let mut d = Declaration::new(s);
            if s == Exempt {
                d.exemptions = vec!["7(a)".into()];
            }
            if s == Contains {
                d.substances = vec![crate::compliance::Substance {
                    name: "Lead".into(),
                    cas: None,
                    fraction: None,
                }];
            }
            i.compliance.insert("rohs".into(), d);
        }
        i
    }

    /// #1898: findings written on threads are the ones a plain loop gives,
    /// in its order. Judged a hundred items at a time, a catalogue is
    /// judged by the loop.
    #[test]
    fn findings_on_threads_are_the_loops_in_id_order() {
        let (f, mut reps) = crate::testing::compliance_edited("threads", 1000);
        let cat = crate::load::Catalogue::load(&f).unwrap();
        let r = of(&World::alone(&cat), &mut reps, &At::Working);
        let day = crate::day::Day::parse("2026-06-15").unwrap();
        let items: Vec<_> = cat.items.iter().collect();
        let few: Vec<crate::load::Catalogue> = items
            .chunks(100)
            .map(|c| {
                let mut few = cat.clone();
                few.items = c
                    .iter()
                    .map(|(i, x)| ((*i).clone(), (*x).clone()))
                    .collect();
                few
            })
            .collect();
        let rolled: Vec<Fault> = few.iter().flat_map(|c| findings(c, &r)).collect();
        assert!(rolled.len() > 100, "{}", rolled.len());
        assert_eq!(findings(&cat, &r), rolled);
        let evidence = |c| crate::compliance::evidence(c, &day);
        let proofs: Vec<Fault> = few.iter().flat_map(evidence).collect();
        assert!(proofs.len() > 100, "{}", proofs.len());
        assert_eq!(evidence(&cat), proofs);
    }

    fn effective(r: &Rollup, s: &str) -> Status {
        r.standing(&id(s), 0).effective
    }

    #[test]
    fn a_parent_takes_the_worst_of_its_children() {
        let mut kit = item("KIT", None);
        kit.bom = vec![line(1, "0000000000002", "1"), line(2, "0000000000003", "4")];
        let (cat, _) = world_of(vec![
            ("0000000000001", kit),
            ("0000000000002", item("A", Some(Compliant))),
            ("0000000000003", item("B", Some(Exempt))),
            ("0000000000004", item("C", None)),
        ]);
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        assert_eq!(effective(&r, "0000000000001"), Exempt);
        assert_eq!(r.standing(&id("0000000000001"), 0).rolled, Some(Exempt));
        assert_eq!(effective(&r, "0000000000004"), Unknown);
        assert_eq!(
            r.standing(&id("0000000000004"), 0).causes[0].why,
            Why::Undeclared
        );
    }

    #[test]
    fn unknown_is_never_compliant_and_the_claim_stands() {
        let mut kit = item("KIT", None);
        kit.bom = vec![line(1, "0000000000002", "1"), line(2, "0000000000003", "1")];
        let mut claimed = kit.clone();
        claimed.number = "KIT2".into();
        claimed
            .compliance
            .insert("rohs".into(), Declaration::new(Compliant));
        let (cat, _) = world_of(vec![
            ("0000000000001", kit),
            ("0000000000002", item("A", Some(Compliant))),
            ("0000000000003", item("B", None)),
            ("0000000000005", claimed),
        ]);
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        assert_eq!(effective(&r, "0000000000001"), Unknown);
        assert_eq!(
            r.standing(&id("0000000000001"), 0).causes[0]
                .child
                .as_deref(),
            Some("0000000000003")
        );
        assert_eq!(effective(&r, "0000000000005"), Compliant);
        assert_eq!(r.standing(&id("0000000000005"), 0).rolled, Some(Unknown));
    }

    #[test]
    fn the_aml_supplies_without_an_own_claim() {
        let mut a = item("A", None);
        a.aml = vec![
            serde_json::json!({"manufacturer": "M1", "mpn": "1", "status": "active", "compliance": {"rohs": {"status": "compliant"}}}),
            serde_json::json!({"manufacturer": "M2", "mpn": "2", "status": "nrnd", "compliance": {"rohs": {"status": "not_compliant"}}}),
            serde_json::json!({"manufacturer": "M3", "mpn": "3", "status": "obsolete"}),
        ];
        let (cat, _) = world_of(vec![("0000000000001", a)]);
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        let s = r.standing(&id("0000000000001"), 0);
        assert_eq!(
            (s.supplied, s.effective),
            (Some(NotCompliant), NotCompliant),
            "obsolete entries don't count"
        );
    }

    #[test]
    fn scope_and_loops() {
        let mut a = item("A", None);
        a.bom = vec![line(1, "0000000000002", "1")];
        let mut b = item("B", None);
        b.bom = vec![line(2, "0000000000001", "1")];
        let mut out = item("OUT", None);
        out.class = Some("label".into());
        let (mut cat, _) = world_of(vec![
            ("0000000000001", a),
            ("0000000000002", b),
            ("0000000000003", out),
        ]);
        cat.manifest
            .compliance
            .regulations
            .get_mut("rohs")
            .unwrap()
            .make_buy = Some("buy".into());
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        // Nothing is "buy": all out of scope.
        assert_eq!(effective(&r, "0000000000003"), NotApplicable);
        cat.manifest
            .compliance
            .regulations
            .get_mut("rohs")
            .unwrap()
            .make_buy = None;
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        assert_eq!(effective(&r, "0000000000001"), Unknown);
        assert!(
            r.standing(&id("0000000000002"), 0)
                .causes
                .iter()
                .any(|c| c.why == Why::Cycle)
                || r.standing(&id("0000000000001"), 0)
                    .causes
                    .iter()
                    .any(|c| c.why == Why::Cycle)
        );
    }

    #[test]
    fn a_chain_of_a_hundred_thousand_doesnt_overflow() {
        let n = 100_000;
        let mut items = Vec::new();
        let ids: Vec<String> = (0..n).map(|k| crate::ids::text(k as u64 + 1)).collect();
        for k in 0..n {
            let mut i = item(&format!("N-{k}"), (k == n - 1).then_some(Compliant));
            if k + 1 < n {
                i.bom = vec![crate::item::Line {
                    line: crate::id::Id::parse(&crate::ids::text(k as u64 + 1), "line").unwrap(),
                    item: crate::item::ItemRef::parse(&ids[k + 1]).unwrap(),
                    quantity: "1".into(),
                    unit: None,
                    find: None,
                    refdes: None,
                    notes: None,
                }];
            }
            items.push((ids[k].as_str(), i));
        }
        let (cat, _) = world_of(items);
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        assert_eq!(effective(&r, &ids[0]), Compliant);
    }

    #[test]
    fn representation_lines_roll_up_and_unlinked_ones_are_unknown() {
        // testing::structure's item 0 links ryucad a0, whose lines place
        // screw0 (no item links it) and a10 (item 10's).
        let (mut f, mut reps) = crate::testing::structure("rollup", 40);
        let mut m = crate::catalogue::Manifest::read(&f[crate::catalogue::MANIFEST]).unwrap();
        m.compliance.regulations.insert(
            "rohs".into(),
            crate::regulation::Regulation {
                title: "RoHS".into(),
                ..Default::default()
            },
        );
        f.insert(crate::catalogue::MANIFEST.into(), m.to_text().into_bytes());
        let cat = crate::load::Catalogue::load(&f).unwrap();
        let r = of(&World::alone(&cat), &mut reps, &crate::reps::At::Working);
        let first = cat.items.keys().next().unwrap();
        let s = r.standing(first, 0);
        assert_eq!(s.effective, Status::Unknown);
        assert!(
            s.causes.iter().any(|c| c.why == Why::Unlinked
                && c.child.as_deref().is_some_and(|x| x.ends_with(":screw0"))),
            "{s:?}"
        );
    }

    #[test]
    fn another_catalogues_child_is_judged_there_or_unresolved() {
        let dir = tempfile::tempdir().unwrap();
        let (theirs, _) = world_of(vec![("0000000000007", item("T", Some(Status::Exempt)))]);
        // theirs written to disk under another project ID.
        let tp = crate::testing::write_catalogue_with_project(
            dir.path(),
            &theirs,
            crate::id::ProjectId::from_bytes([9; 16]),
        );
        let mut kit = item("KIT", None);
        kit.bom = vec![
            line(1, &format!("{tp}:0000000000007"), "1"),
            line(2, &format!("{tp}:0000000000008"), "1"),
        ];
        let (cat, _) = world_of(vec![("0000000000001", kit)]);
        let w = World::load(&cat, &[dir.path().to_path_buf()]);
        let r = of(
            &w,
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        let s = r.standing(&id("0000000000001"), 0);
        assert_eq!(s.effective, Status::Unknown);
        assert_eq!(
            s.causes.iter().map(|c| c.why).collect::<Vec<_>>(),
            [Why::Unresolved]
        );
        assert_eq!(
            r.of_key(&(
                crate::id::ProjectId::from_bytes([9; 16]),
                id("0000000000007")
            ))
            .unwrap()[0]
                .effective,
            Status::Exempt
        );
    }

    #[test]
    fn claims_worse_than_their_parts_conflict_and_required_unknowns_are_reported() {
        let mut kit = item("KIT", Some(Status::Compliant));
        kit.bom = vec![line(1, "0000000000002", "1")];
        let mut bare = item("BARE", None);
        bare.bom = vec![line(2, "0000000000003", "1")];
        let (mut cat, _) = world_of(vec![
            ("0000000000001", kit),
            ("0000000000002", item("A", Some(Status::NotCompliant))),
            ("0000000000003", item("B", None)),
            ("0000000000004", bare),
        ]);
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        let codes = |cat: &crate::load::Catalogue, r: &Rollup| -> Vec<(String, String)> {
            findings(cat, r)
                .iter()
                .map(|f| {
                    (
                        serde_json::json!(f.error.code).as_str().unwrap().to_owned(),
                        f.error.details["item"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        assert_eq!(
            codes(&cat, &r),
            [("compliance_conflict".into(), "0000000000001".into())]
        );
        cat.manifest
            .compliance
            .regulations
            .get_mut("rohs")
            .unwrap()
            .required = true;
        let r = of(
            &World::alone(&cat),
            &mut crate::reps::Fixed::default(),
            &crate::reps::At::Working,
        );
        assert_eq!(
            codes(&cat, &r),
            [
                ("compliance_conflict".into(), "0000000000001".into()),
                ("compliance_undeclared".into(), "0000000000003".into()),
                ("compliance_undeclared".into(), "0000000000004".into()),
            ]
        );
    }
}
