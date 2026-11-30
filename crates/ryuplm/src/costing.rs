//! Costs (design 1028's Cost and Cost in BOMs): `cost set` and `cost
//! clear` here; each line's unit and extended cost, each BOM's exact sum
//! per currency, and rolled sums below (Task 11).

use crate::cost::Cost;
use crate::decimal::Dec;
use crate::error::{Code, Error, Result};
use crate::id::{Id, ProjectId};
use crate::ids::item_path;
use crate::items::current;
use crate::reps::{At, Reps};
use crate::rollup::{Key, World};
use crate::session::Session;
use crate::write::{Writes, commit};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// A cost as `cost set` asks for it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetCost {
    pub amount: String,
    pub currency: Option<String>,
    pub per: Option<String>,
    pub as_of: Option<String>,
    pub source: Option<String>,
}

impl SetCost {
    /// The cost, its faults `invalid_param` at the field's pointer
    /// (`/amount`, `/per`), read by the file's own rules.
    fn cost(&self) -> Result<Cost> {
        let mut v = json!({"amount": self.amount});
        for (k, x) in [
            ("currency", &self.currency),
            ("per", &self.per),
            ("as_of", &self.as_of),
            ("source", &self.source),
        ] {
            if let Some(x) = x {
                v[k] = json!(x);
            }
        }
        Cost::from_json(&v, "").map_err(|e| {
            let at = e.details["pointer"].as_str().unwrap_or("").to_owned();
            Error::new(Code::InvalidParam, e.message).with("pointer", at)
        })
    }
}

/// An item as the cost commands answer: its file's fields and its
/// `unit_cost`.
fn shown(session: &Session, id: &crate::id::Id) -> Value {
    let mut v = crate::items::shown(session, id)["item"].take();
    let cat = session.catalogue();
    if let Some(u) = cat.items[id]
        .cost
        .as_ref()
        .and_then(|c| crate::cost::unit_json(c, cat))
    {
        v["unit_cost"] = u;
    }
    v
}

/// Sets (`Some`) or clears (`None`) each item's cost: one change, every
/// item or none.
fn put(
    session: &mut Session,
    items: &[String],
    cost: Option<Cost>,
    expected: Option<&str>,
    what: &str,
) -> Result<Value> {
    if items.is_empty() {
        return Err(Error::new(Code::Usage, "name at least one item"));
    }
    let mut ids = Vec::new();
    let mut writes = Vec::new();
    for s in items {
        let (id, mut it) = current(session, s, if items.len() == 1 { expected } else { None })?;
        it.cost = cost.clone().map(Box::new);
        writes.push((item_path(&id), Some(crate::items::text_of(&id, &it)?)));
        ids.push(id);
    }
    if items.len() > 1 {
        crate::items::check_expected("the catalogue", &session.revision(), expected)?;
    }
    commit(
        session,
        &format!("{what} {} item(s)", ids.len()),
        Writes(writes),
    )?;
    let shown: Vec<Value> = ids.iter().map(|id| shown(session, id)).collect();
    Ok(json!({"schema": crate::OUTPUT_SCHEMA, "items": shown}))
}

/// `cost.set`: the cost from `ask` on each item, replacing what was
/// recorded. Without a currency of its own or the catalogue's it is
/// refused (`cost_currency_missing`).
pub fn set(
    session: &mut Session,
    items: &[String],
    ask: &SetCost,
    expected: Option<&str>,
) -> Result<Value> {
    let cost = ask.cost()?;
    if cost.currency.is_none() && session.catalogue().manifest.cost.currency.is_none() {
        return Err(Error::new(
            Code::CostCurrencyMissing,
            "ryuplm.json names no currency: give --currency, or `ryuplm settings edit --currency …`",
        )
        .with("pointer", "/cost"));
    }
    put(session, items, Some(cost), expected, "recording a cost on")
}

/// `cost.clear`: each item's cost removed.
pub fn clear(session: &mut Session, items: &[String], expected: Option<&str>) -> Result<Value> {
    put(session, items, None, expected, "clearing the cost of")
}

/// What every cost answer says it is (design 1028): a sum of recorded
/// material costs, not a costing.
pub const BASIS: &str = "recorded material";

/// Why a line has no cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NoCost {
    /// No cost, or one whose currency can't be known.
    Unrecorded,
    /// The line's unit isn't the child's, or its quantity doesn't read.
    Unit,
    /// A representation's child that no item links.
    Unlinked,
    /// A child no catalogue searched holds.
    Unresolved,
    /// A representation whose lines can't be read.
    Unreadable,
    /// Rolled: a child still being walked.
    Cycle,
}

impl NoCost {
    pub fn as_str(self) -> &'static str {
        match self {
            NoCost::Unrecorded => "unrecorded",
            NoCost::Unit => "unit",
            NoCost::Unlinked => "unlinked",
            NoCost::Unresolved => "unresolved",
            NoCost::Unreadable => "unreadable",
            NoCost::Cycle => "cycle",
        }
    }
}

/// Amounts by currency, exact, and whether any was rounded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Money {
    pub by: BTreeMap<String, Dec>,
    pub rounded: bool,
}

impl Money {
    pub fn one(currency: &str, amount: Dec, rounded: bool) -> Money {
        Money {
            by: BTreeMap::from([(currency.to_owned(), amount)]),
            rounded,
        }
    }

    pub fn add(&mut self, o: &Money) {
        for (c, d) in &o.by {
            let e = self.by.entry(c.clone()).or_default();
            *e = e.add(d);
        }
        self.rounded |= o.rounded;
    }

    pub fn times(&self, q: &Dec) -> Money {
        Money {
            by: self.by.iter().map(|(c, d)| (c.clone(), d.mul(q))).collect(),
            rounded: self.rounded,
        }
    }

    /// `{<currency>: "<amount>"}`.
    pub fn to_json(&self) -> Value {
        Value::Object(
            self.by
                .iter()
                .map(|(c, d)| (c.clone(), json!(d.to_string())))
                .collect(),
        )
    }
}

/// A BOM's sum: its lines' extended costs per currency, and the lines
/// with no cost, with each rolled child's own count carried up.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sum {
    pub money: Money,
    pub no_cost: u64,
}

impl Sum {
    /// `{currencies, no_cost, rounded?}`.
    pub fn to_json(&self) -> Value {
        let mut v = json!({"currencies": self.money.to_json(), "no_cost": self.no_cost});
        if self.money.rounded {
            v["rounded"] = json!(true);
        }
        v
    }
}

/// One line's cost.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LineCost {
    Costed {
        /// The child's unit cost: one currency when recorded; its BOM's
        /// sum, in any number, when rolled.
        unit: Money,
        extended: Money,
        rolled: bool,
        /// Rolled: the child's own sum's `no_cost`.
        below: u64,
    },
    None(NoCost),
}

impl LineCost {
    /// The line's cost fields added to `v`, a line as `bom::line_json`
    /// gives it.
    pub fn put(&self, v: &mut Value) {
        match self {
            LineCost::None(w) => v["no_cost"] = json!(w.as_str()),
            LineCost::Costed {
                unit,
                extended,
                rolled,
                below,
            } => {
                if unit.by.len() == 1 {
                    let (cur, u) = unit.by.iter().next().expect("one");
                    v["currency"] = json!(cur);
                    v["unit_cost"] = json!(u.to_string());
                    v["extended"] = json!(extended.by[cur].to_string());
                } else {
                    v["costs"] = unit
                        .by
                        .iter()
                        .map(|(cur, u)| {
                            json!({"currency": cur, "unit_cost": u.to_string(),
                                   "extended": extended.by[cur].to_string()})
                        })
                        .collect();
                }
                if unit.rounded || extended.rounded {
                    v["rounded"] = json!(true);
                }
                if *rolled {
                    v["rolled"] = json!(true);
                    if *below > 0 {
                        v["no_cost_below"] = json!(below);
                    }
                }
            }
        }
    }

    /// The extended cost as `bom diff` compares it: the money, or
    /// `{no_cost}`.
    pub fn extended_json(&self) -> Value {
        match self {
            LineCost::Costed { extended, .. } => extended.to_json(),
            LineCost::None(w) => json!({"no_cost": w.as_str()}),
        }
    }
}

/// One line as the walk reads it.
#[derive(Clone, Debug)]
struct Read {
    child: std::result::Result<Key, NoCost>,
    quantity: Option<Dec>,
    unit: Option<String>,
}

struct Node {
    lines: Vec<Read>,
    costs: Option<(Vec<LineCost>, Sum)>,
    on_stack: bool,
}

/// Costs BOMs over a [`World`]: each node read once and costed once, so
/// one walk serves a whole tree, a diff or an index. Rolled, a child with
/// lines and no recorded cost is costed by its own BOM's sum.
pub struct Walk<'w, 'a> {
    world: &'w World<'a>,
    rolled: bool,
    linked: HashMap<ProjectId, BTreeMap<crate::links::Key, Id>>,
    nodes: HashMap<Key, Node>,
}

impl<'w, 'a> Walk<'w, 'a> {
    pub fn new(world: &'w World<'a>, rolled: bool) -> Walk<'w, 'a> {
        Walk {
            world,
            rolled,
            linked: HashMap::new(),
            nodes: HashMap::new(),
        }
    }

    /// `key`'s lines with their children resolved in the world: its own
    /// lines alone when it links nothing, else `bom::of`'s joined lines,
    /// then one `unreadable` per representation that can't be read.
    fn read(&mut self, key: &Key, reps: &mut dyn Reps, at: &At) -> Vec<Read> {
        let world = self.world;
        let (p, id) = key;
        let cat = world
            .catalogue(p)
            .expect("a node's catalogue is in the world");
        let item = &cat.items[id];
        let resolve = |r: &crate::item::ItemRef| -> std::result::Result<Key, NoCost> {
            let cp = r.catalogue.clone().unwrap_or_else(|| p.clone());
            if world
                .catalogue(&cp)
                .is_some_and(|c| c.items.contains_key(&r.item))
            {
                Ok((cp, r.item.clone()))
            } else {
                Err(NoCost::Unresolved)
            }
        };
        if item.links.is_empty() {
            return item
                .bom
                .iter()
                .map(|l| Read {
                    child: resolve(&l.item),
                    quantity: Dec::parse(&l.quantity),
                    unit: l.unit.clone(),
                })
                .collect();
        }
        let linked = self
            .linked
            .entry(p.clone())
            .or_insert_with(|| crate::links::linked(cat));
        // Representations of other catalogues' items are read at their
        // working files, as the rollup reads them.
        let here = if *p == world.own.manifest.project {
            at.clone()
        } else {
            At::Working
        };
        let (lines, faults) = crate::bom::of(cat, linked, id, reps, &here);
        let mut out: Vec<Read> = lines
            .iter()
            .map(|j| Read {
                child: match &j.item {
                    Some(r) => resolve(r),
                    None => Err(NoCost::Unlinked),
                },
                quantity: Dec::parse(&j.quantity),
                unit: j.unit.clone(),
            })
            .collect();
        for f in faults {
            if f.error.code == Code::ItemLinkUnresolved {
                out.push(Read {
                    child: Err(NoCost::Unreadable),
                    quantity: None,
                    unit: None,
                });
            }
        }
        out
    }

    /// A child's recorded cost and its currency, when both are known.
    fn recorded(&self, k: &Key) -> Option<(String, Cost)> {
        let cat = self.world.catalogue(&k.0)?;
        let c = cat.items.get(&k.1)?.cost.as_ref()?;
        Some((c.currency_in(cat)?.to_owned(), (**c).clone()))
    }

    fn line_cost(&self, r: &Read) -> LineCost {
        let k = match &r.child {
            Ok(k) => k,
            Err(w) => return LineCost::None(*w),
        };
        let child = &self
            .world
            .catalogue(&k.0)
            .expect("resolved in the world")
            .items[&k.1];
        if r.unit.as_deref().is_some_and(|u| u != child.unit()) {
            return LineCost::None(NoCost::Unit);
        }
        let Some(q) = &r.quantity else {
            return LineCost::None(NoCost::Unit);
        };
        if let Some((cur, c)) = self.recorded(k) {
            let (u, ur) = c.unit();
            let (e, er) = c.extended(q);
            return LineCost::Costed {
                unit: Money::one(&cur, u, ur),
                extended: Money::one(&cur, e, er),
                rolled: false,
                below: 0,
            };
        }
        if self.rolled
            && let Some(n) = self.nodes.get(k)
        {
            if n.on_stack {
                return LineCost::None(NoCost::Cycle);
            }
            if let Some((_, s)) = &n.costs
                && !n.lines.is_empty()
            {
                return LineCost::Costed {
                    unit: s.money.clone(),
                    extended: s.money.times(q),
                    rolled: true,
                    below: s.no_cost,
                };
            }
        }
        LineCost::None(NoCost::Unrecorded)
    }

    fn finish(&self, k: &Key) -> (Vec<LineCost>, Sum) {
        let mut sum = Sum::default();
        let costs: Vec<LineCost> = self.nodes[k]
            .lines
            .iter()
            .map(|r| self.line_cost(r))
            .collect();
        for c in &costs {
            match c {
                LineCost::Costed {
                    extended, below, ..
                } => {
                    sum.money.add(extended);
                    sum.no_cost += below;
                }
                LineCost::None(_) => sum.no_cost += 1,
            }
        }
        (costs, sum)
    }

    fn enter(&mut self, k: &Key, reps: &mut dyn Reps, at: &At) {
        let lines = self.read(k, reps, at);
        self.nodes.insert(
            k.clone(),
            Node {
                lines,
                costs: None,
                on_stack: true,
            },
        );
    }

    /// `root`'s lines' costs and its BOM's sum. Rolled, every child with
    /// no recorded cost is walked first, post-order with an explicit
    /// stack (a deep chain never overflows); a child met while still on
    /// the stack is a `cycle`.
    pub fn bom(&mut self, root: &Key, reps: &mut dyn Reps, at: &At) -> (Vec<LineCost>, Sum) {
        if let Some(Node { costs: Some(c), .. }) = self.nodes.get(root) {
            return c.clone();
        }
        self.enter(root, reps, at);
        let mut stack: Vec<(Key, usize)> = vec![(root.clone(), 0)];
        while let Some((k, next)) = stack.last().cloned() {
            let mut step = None;
            if self.rolled {
                let lines = &self.nodes[&k].lines;
                for (i, r) in lines.iter().enumerate().skip(next) {
                    if let Ok(c) = &r.child
                        && !self.nodes.contains_key(c)
                        && self.recorded(c).is_none()
                    {
                        step = Some((i, c.clone()));
                        break;
                    }
                }
            }
            match step {
                Some((i, c)) => {
                    stack.last_mut().expect("non-empty").1 = i + 1;
                    self.enter(&c, reps, at);
                    stack.push((c, 0));
                }
                None => {
                    let done = self.finish(&k);
                    let n = self.nodes.get_mut(&k).expect("entered");
                    n.costs = Some(done);
                    n.on_stack = false;
                    stack.pop();
                }
            }
        }
        self.nodes[root].costs.clone().expect("walked")
    }

    /// Whether `key` has lines as the walk read them (after [`Walk::bom`]).
    pub fn has_lines(&self, key: &Key) -> bool {
        self.nodes.get(key).is_some_and(|n| !n.lines.is_empty())
    }
}

/// Whether costs are in use: the catalogue names a currency or an item
/// records a cost. Answers that gain cost fields only for such catalogues
/// leave every other catalogue's answers byte for byte as they were.
pub fn in_use(cat: &crate::load::Catalogue) -> bool {
    cat.manifest.cost.currency.is_some() || cat.items.values().any(|i| i.cost.is_some())
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::error::Code;
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue, create};
    use serde_json::json;

    pub(crate) fn set(
        items: &[&str],
        amount: &str,
        currency: Option<&str>,
        per: Option<&str>,
    ) -> Request {
        Request::CostSet {
            items: items.iter().map(|s| (*s).to_owned()).collect(),
            amount: amount.into(),
            currency: currency.map(str::to_owned),
            per: per.map(str::to_owned),
            as_of: None,
            source: None,
            expected_revision: None,
        }
    }

    #[test]
    fn costs_are_set_on_several_items_and_cleared() {
        let (_d, root) = catalogue();
        create(&root, "A-1");
        create(&root, "A-2");
        let e = ask(&root, set(&["A-1"], "1", None, None)).unwrap_err();
        assert_eq!(e.code, Code::CostCurrencyMissing, "no currency anywhere");
        let e = ask(&root, set(&["A-1"], "1.2.3", Some("USD"), None)).unwrap_err();
        assert_eq!(
            (e.code, e.details["pointer"].clone()),
            (Code::InvalidParam, json!("/amount"))
        );
        let v = ask(
            &root,
            Request::CostSet {
                items: vec!["A-1".into(), "A-2".into()],
                amount: "12.50".into(),
                currency: Some("USD".into()),
                per: Some("100".into()),
                as_of: Some("2026-11-01".into()),
                source: Some("Quote Q-2291".into()),
                expected_revision: None,
            },
        )
        .unwrap();
        assert_eq!(v["items"].as_array().unwrap().len(), 2);
        assert_eq!(v["items"][0]["cost"], crate::cost::tests::quoted());
        assert_eq!(
            v["items"][0]["unit_cost"],
            json!({"amount": "0.125", "currency": "USD"})
        );
        let shown = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap();
        assert_eq!(shown["item"]["cost"]["amount"], "12.50");
        ask(
            &root,
            Request::CostClear {
                items: vec!["A-1".into()],
                expected_revision: None,
            },
        )
        .unwrap();
        let shown = ask(&root, Request::ItemShow { item: "A-1".into() }).unwrap();
        assert_eq!(shown["item"].get("cost"), None);
        let file = std::fs::read_to_string(root.join(crate::ids::item_path(
            &crate::id::Id::parse(shown["item"]["id"].as_str().unwrap(), "item").unwrap(),
        )))
        .unwrap();
        assert!(
            file.contains("\"format\": 1") || file.contains("\"format\":1"),
            "back to format 1: {file}"
        );
    }

    use super::{LineCost, NoCost, Walk};
    use crate::bom::tests::{id, line};
    use crate::catalogue::{MANIFEST, Manifest};
    use crate::cost::Cost;
    use crate::decimal::Dec;
    use crate::item::Item;
    use crate::load::Catalogue;
    use crate::reps::{At, Fixed};
    use crate::rollup::World;
    use std::collections::BTreeMap;

    fn cost(amount: &str, currency: Option<&str>, per: Option<&str>) -> Option<Box<Cost>> {
        let mut c = Cost::new(amount);
        c.currency = currency.map(str::to_owned);
        c.per = per.map(str::to_owned);
        Some(Box::new(c))
    }

    /// KIT (1) has 4 × SCREW (2, 12.50 USD per 100), 2 × SUB (3, no cost),
    /// 1 × NUT (4, no cost) and 0.5 m of WIRE (5, 2 EUR per m, line unit
    /// kg: a mismatch). SUB has 3 × SCREW and 1 × LID (6, 1 EUR per 3).
    pub(crate) fn kit() -> Catalogue {
        let mut f = BTreeMap::new();
        let mut m = Manifest::new(crate::catalogue::tests::pid(1), crate::units::Unit::Mm);
        m.cost.currency = Some("USD".into());
        f.insert(MANIFEST.to_owned(), m.to_text().into_bytes());
        let mut items: Vec<(u8, Item)> = Vec::new();
        let mut kit = Item::new("KIT");
        kit.bom = vec![
            line(1, "0000000000002", "4"),
            line(2, "0000000000003", "2"),
            line(3, "0000000000004", "1"),
            {
                let mut l = line(4, "0000000000005", "0.5");
                l.unit = Some("kg".into());
                l
            },
        ];
        items.push((1, kit));
        let mut screw = Item::new("SCREW");
        screw.cost = cost("12.50", None, Some("100"));
        items.push((2, screw));
        let mut sub = Item::new("SUB");
        sub.bom = vec![line(5, "0000000000002", "3"), line(6, "0000000000006", "1")];
        items.push((3, sub));
        items.push((4, Item::new("NUT")));
        let mut wire = Item::new("WIRE");
        wire.unit = Some("m".into());
        wire.cost = cost("2", Some("EUR"), None);
        items.push((5, wire));
        let mut lid = Item::new("LID");
        lid.cost = cost("1", Some("EUR"), Some("3"));
        items.push((6, lid));
        for (n, it) in items {
            f.insert(
                crate::ids::item_path(&id(&format!("000000000000{n}"))),
                it.to_text().into_bytes(),
            );
        }
        Catalogue::load(&f).unwrap()
    }

    fn key(cat: &Catalogue, n: u8) -> crate::rollup::Key {
        (
            cat.manifest.project.clone(),
            id(&format!("000000000000{n}")),
        )
    }

    #[test]
    fn one_level_costs_recorded_children_only() {
        let cat = kit();
        let world = World::alone(&cat);
        let mut w = Walk::new(&world, false);
        let (lines, sum) = w.bom(&key(&cat, 1), &mut Fixed::default(), &At::Working);
        assert_eq!(lines.len(), 4);
        let LineCost::Costed {
            unit,
            extended,
            rolled,
            ..
        } = &lines[0]
        else {
            panic!("{:?}", lines[0])
        };
        assert_eq!(unit.by["USD"], Dec::parse("0.125").unwrap());
        assert_eq!(extended.by["USD"], Dec::parse("0.5").unwrap());
        assert!(!rolled);
        assert_eq!(
            lines[1],
            LineCost::None(NoCost::Unrecorded),
            "SUB has lines but isn't rolled"
        );
        assert_eq!(lines[2], LineCost::None(NoCost::Unrecorded));
        assert_eq!(lines[3], LineCost::None(NoCost::Unit));
        assert_eq!(sum.money.by.len(), 1);
        assert_eq!(sum.money.by["USD"].to_string(), "0.5");
        assert_eq!(sum.no_cost, 3);
    }

    #[test]
    fn rolled_costs_take_a_childs_bom_without_counting_twice() {
        let cat = kit();
        let world = World::alone(&cat);
        let mut w = Walk::new(&world, true);
        let (lines, sum) = w.bom(&key(&cat, 1), &mut Fixed::default(), &At::Working);
        // SUB: 3 × 0.125 USD + 1 × (1 ÷ 3) EUR, the third rounded.
        let LineCost::Costed {
            unit,
            extended,
            rolled,
            below,
        } = &lines[1]
        else {
            panic!("{:?}", lines[1])
        };
        assert!(*rolled);
        assert_eq!(*below, 0);
        assert_eq!(unit.by["USD"].to_string(), "0.375");
        assert_eq!(unit.by["EUR"].to_string(), "0.333333333333");
        assert!(unit.rounded);
        assert_eq!(extended.by["USD"].to_string(), "0.75");
        assert_eq!(extended.by["EUR"].to_string(), "0.666666666666");
        // KIT: 0.5 + 0.75 USD, 0.666666666666 EUR; NUT and WIRE no cost.
        assert_eq!(sum.money.by["USD"].to_string(), "1.25");
        assert_eq!(sum.money.by["EUR"].to_string(), "0.666666666666");
        assert!(sum.money.rounded);
        assert_eq!(sum.no_cost, 2);
        // SUB was walked once; asking for it again reads the memo.
        let (_, sub) = w.bom(&key(&cat, 3), &mut Fixed::default(), &At::Working);
        assert_eq!(sub.money.by["USD"].to_string(), "0.375");
    }

    #[test]
    fn a_recorded_cost_stops_the_roll_and_a_loop_is_a_cycle() {
        let mut cat = kit();
        // SUB records its own cost: it isn't looked into.
        cat.items.get_mut(&id("0000000000003")).unwrap().cost = cost("7", None, None);
        let world = World::alone(&cat);
        let (lines, _) =
            Walk::new(&world, true).bom(&key(&cat, 1), &mut Fixed::default(), &At::Working);
        let LineCost::Costed { unit, rolled, .. } = &lines[1] else {
            panic!()
        };
        assert_eq!((unit.by["USD"].to_string(), *rolled), ("7".into(), false));
        // SUB names KIT: KIT → SUB → KIT.
        let mut looped = kit();
        looped
            .items
            .get_mut(&id("0000000000003"))
            .unwrap()
            .bom
            .push(line(7, "0000000000001", "1"));
        let world = World::alone(&looped);
        let (lines, sum) =
            Walk::new(&world, true).bom(&key(&looped, 1), &mut Fixed::default(), &At::Working);
        let LineCost::Costed { below, .. } = &lines[1] else {
            panic!("{:?}", lines[1])
        };
        assert_eq!(*below, 1, "SUB's line back to KIT is a cycle, carried up");
        assert_eq!(sum.no_cost, 3);
    }

    #[test]
    fn an_unknown_currency_is_unrecorded_and_another_catalogues_child_unresolved() {
        let mut cat = kit();
        cat.manifest.cost.currency = None;
        cat.items
            .get_mut(&id("0000000000001"))
            .unwrap()
            .bom
            .push(line(
                8,
                "0123456789abcdef0123456789abcdef:k3v9q2m8x4c1p",
                "1",
            ));
        let world = World::alone(&cat);
        let (lines, _) =
            Walk::new(&world, false).bom(&key(&cat, 1), &mut Fixed::default(), &At::Working);
        assert_eq!(
            lines[0],
            LineCost::None(NoCost::Unrecorded),
            "SCREW's cost has no currency now"
        );
        assert_eq!(lines[4], LineCost::None(NoCost::Unresolved));
    }
}
