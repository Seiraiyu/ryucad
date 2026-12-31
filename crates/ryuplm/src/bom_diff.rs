//! The BOM diff (design 734): what changed in items' BOMs between two
//! revisions of the catalogue, line by line: own lines keyed by line ID,
//! representation lines by product, representation and key. ECOs (stage
//! 4) cover this diff.

use crate::bom::{Joined, SCHEMA, line_json, of};
use crate::error::Result;
use crate::id::Id;
use crate::load::Catalogue;
#[cfg(test)]
use crate::reps::Fixed;
use crate::reps::{At, Reps};
use crate::session::Session;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

/// The fields a changed line reports, `{from, to}` each.
fn fields(cat: &Catalogue, j: &Joined) -> BTreeMap<&'static str, Option<String>> {
    let _ = cat;
    BTreeMap::from([
        ("item", j.item.as_ref().map(|r| r.text())),
        ("quantity", Some(j.quantity.clone())),
        ("unit", j.unit.clone()),
        ("find", j.find.clone()),
        ("refdes", j.refdes.clone()),
        ("notes", j.notes.clone()),
    ])
}

/// What changed from line `x` to line `y` of one key, `None` if nothing.
fn change(a: &Catalogue, x: &Joined, b: &Catalogue, y: &Joined) -> Option<Value> {
    let (fx, fy) = (fields(a, x), fields(b, y));
    let mut v = Map::new();
    for (k, old) in &fx {
        let new = &fy[k];
        if old != new {
            v.insert((*k).to_owned(), json!({"from": old, "to": new}));
        }
    }
    if v.is_empty() {
        return None;
    }
    let mut row = line_json(b, y);
    for (k, c) in v {
        row[k] = c;
    }
    Some(row)
}

/// A row and its line's key.
type Keyed = (String, Value);

/// Lines `x` (of `a`) against `y` (of `b`), each list in key order:
/// `(added, removed, changed)`, each row with its line's key.
fn lines_diff(
    a: &Catalogue,
    x: &[Joined],
    b: &Catalogue,
    y: &[Joined],
) -> (Vec<Keyed>, Vec<Keyed>, Vec<Keyed>) {
    let xs: BTreeMap<String, &Joined> = x.iter().map(|j| (j.key(), j)).collect();
    let ys: BTreeMap<String, &Joined> = y.iter().map(|j| (j.key(), j)).collect();
    let keys: BTreeSet<&String> = xs.keys().chain(ys.keys()).collect();
    let (mut added, mut removed, mut changed) = (Vec::new(), Vec::new(), Vec::new());
    for k in keys {
        match (xs.get(k), ys.get(k)) {
            (Some(p), Some(q)) => changed.extend(change(a, p, b, q).map(|v| (k.clone(), v))),
            (Some(p), None) => removed.push((k.clone(), line_json(a, p))),
            (None, Some(q)) => added.push((k.clone(), line_json(b, q))),
            (None, None) => {}
        }
    }
    (added, removed, changed)
}

/// What changed in BOMs from catalogue `a` (its representations read at
/// `at_a`) to `b` (at `at_b`), for item `only` or every item either holds:
/// `{schema, summary: {added, removed, changed}, items: [{item, number,
/// added, removed, changed}]}`, items with no change left out. A line's
/// own text (an own line) or count (a representation's) is compared as
/// written; keys never move, so a reordered list is no change. A side
/// whose BOMs couldn't be read whole says so in `findings`, only then
/// there: each finding [`crate::bom::incomplete`] names, with its `side`
/// (`from`, `to`) (#2550). A line of a representation read short on the
/// side the line is missing from, or counted fewer times on, isn't said
/// added, removed or changed, since nobody knows: the item has it under
/// `unread` and the summary counts it there, both only then there.
pub fn between(
    a: &Catalogue,
    at_a: &At,
    b: &Catalogue,
    at_b: &At,
    only: Option<&Id>,
    reps: &mut dyn Reps,
) -> Value {
    between_with(a, at_a, b, at_b, only, reps, None)
}

/// [`between`], and with `costs` (a walk over each side's world) each
/// line's extended cost: a line whose extended cost changed is changed,
/// added and removed lines carry `extended`, every item listed carries
/// `sum: {from, to}`, and an item whose sum alone changed is listed with
/// no lines.
#[allow(clippy::too_many_arguments)]
pub fn between_with(
    a: &Catalogue,
    at_a: &At,
    b: &Catalogue,
    at_b: &At,
    only: Option<&Id>,
    reps: &mut dyn Reps,
    mut costs: Option<(&mut crate::costing::Walk, &mut crate::costing::Walk)>,
) -> Value {
    use crate::costing::{LineCost, Sum, Walk};
    let (la, lb) = (crate::links::linked(a), crate::links::linked(b));
    let ids: BTreeSet<&Id> = a
        .items
        .keys()
        .chain(b.items.keys())
        .filter(|i| only.is_none_or(|o| *i == o))
        .collect();
    // One side's line costs by line key, and its sum.
    fn side(
        w: &mut Walk,
        cat: &Catalogue,
        id: &Id,
        lines: &[Joined],
        at: &At,
        reps: &mut dyn Reps,
    ) -> (BTreeMap<String, LineCost>, Sum) {
        if !cat.items.contains_key(id) {
            return (BTreeMap::new(), Sum::default());
        }
        let (lc, s) = w.bom(&(cat.manifest.project.clone(), id.clone()), reps, at);
        (lines.iter().map(Joined::key).zip(lc).collect(), s)
    }
    let mut items = Vec::new();
    let mut short: Vec<Value> = Vec::new();
    // The findings that make a side short, and the starts of the keys
    // (`Joined::key`) of the lines they are about.
    let mut note = |side: &str, faults: Vec<crate::fault::Fault>| -> BTreeSet<String> {
        let mut of = BTreeSet::new();
        for f in faults.into_iter().filter(crate::bom::incomplete) {
            let d = |k: &str| f.error.details[k].as_str().unwrap_or("");
            of.insert(format!("{}:{}:{}:", d("product"), d("project"), d("part")));
            let mut v = f.into_json();
            v["side"] = json!(side);
            short.push(v);
        }
        of
    };
    let (mut na, mut nr, mut nc, mut nu) = (0, 0, 0, 0);
    for id in ids {
        let (mut short_a, mut short_b) = (BTreeSet::new(), BTreeSet::new());
        let x = match a.items.contains_key(id) {
            true => {
                let (l, f) = of(a, &la, id, reps, at_a);
                short_a = note("from", f);
                l
            }
            false => Vec::new(),
        };
        let y = match b.items.contains_key(id) {
            true => {
                let (l, f) = of(b, &lb, id, reps, at_b);
                short_b = note("to", f);
                l
            }
            false => Vec::new(),
        };
        let (mut added, mut removed, changed) = lines_diff(a, &x, b, &y);
        let mut changed: BTreeMap<String, Value> = changed.into_iter().collect();
        let mut sums = None;
        if let Some((wa, wb)) = costs.as_mut() {
            let (ca, sa) = side(wa, a, id, &x, at_a, reps);
            let (cb, sb) = side(wb, b, id, &y, at_b, reps);
            for (k, v) in added.iter_mut() {
                if let Some(c) = cb.get(k) {
                    v["extended"] = c.extended_json();
                }
            }
            for (k, v) in removed.iter_mut() {
                if let Some(c) = ca.get(k) {
                    v["extended"] = c.extended_json();
                }
            }
            // Lines on both sides: changed fields, a changed extended
            // cost, or both.
            let ys: BTreeMap<String, &Joined> = y.iter().map(|j| (j.key(), j)).collect();
            for (k, cx) in &ca {
                let Some(cy) = cb.get(k) else { continue };
                let (ex, ey) = (cx.extended_json(), cy.extended_json());
                if ex != ey {
                    changed
                        .entry(k.clone())
                        .or_insert_with(|| line_json(b, ys[k]))["extended"] =
                        json!({"from": ex, "to": ey});
                }
            }
            sums = Some((sa, sb));
        }
        let quiet = added.is_empty() && removed.is_empty() && changed.is_empty();
        if quiet && sums.as_ref().is_none_or(|(sa, sb)| sa == sb) {
            continue;
        }
        let about = |s: &BTreeSet<String>, k: &str| s.iter().any(|p| k.starts_with(p));
        let mut unread: Vec<Keyed> = Vec::new();
        if !short_a.is_empty() || !short_b.is_empty() {
            unread.extend(added.extract_if(.., |(k, _)| about(&short_a, k)));
            unread.extend(removed.extract_if(.., |(k, _)| about(&short_b, k)));
            // A short side counts too few, never too many: only a count
            // lower on one may be no change.
            let fewer = |v: &Value, side: &str, than: &str| {
                let n = |k: &str| {
                    v["quantity"][k]
                        .as_str()
                        .and_then(|q| q.parse::<u64>().ok())
                };
                n(side) < n(than)
            };
            let counts: Vec<String> = changed
                .iter()
                .filter(|(k, v)| {
                    v["quantity"].is_object()
                        && (about(&short_a, k) && fewer(v, "from", "to")
                            || about(&short_b, k) && fewer(v, "to", "from"))
                })
                .map(|(k, _)| k.clone())
                .collect();
            unread.extend(counts.into_iter().filter_map(|k| changed.remove_entry(&k)));
            unread.sort_by(|x, y| x.0.cmp(&y.0));
        }
        nu += unread.len();
        na += added.len();
        nr += removed.len();
        nc += changed.len();
        let number = b
            .items
            .get(id)
            .or_else(|| a.items.get(id))
            .map(|i| i.number.clone());
        let rows = |v: Vec<Keyed>| v.into_iter().map(|(_, r)| r).collect::<Vec<_>>();
        let mut item = json!({
            "item": id, "number": number,
            "added": rows(added), "removed": rows(removed),
            "changed": changed.into_values().collect::<Vec<_>>(),
        });
        if !unread.is_empty() {
            item["unread"] = json!(rows(unread));
        }
        if let Some((sa, sb)) = &sums {
            item["sum"] = json!({"from": sa.to_json(), "to": sb.to_json()});
        }
        items.push(item);
    }
    let mut v = json!({
        "schema": SCHEMA,
        "summary": {"added": na, "removed": nr, "changed": nc},
        "items": items,
    });
    if !short.is_empty() {
        v["findings"] = json!(short);
    }
    if nu > 0 {
        v["summary"]["unread"] = json!(nu);
    }
    v
}

/// The keys (`Joined::key`) of the rows that differ, per item of `ids`,
/// from `a` (at `at_a`) to `b` (at `at_b`): added, removed or changed, as
/// [`between`] compares them. Items with none are left out. What ECO
/// coverage keys rows by; [`between`]'s answer is unchanged.
pub fn changed_keys(
    a: &Catalogue,
    at_a: &At,
    b: &Catalogue,
    at_b: &At,
    ids: &BTreeSet<Id>,
    reps: &mut dyn Reps,
) -> BTreeMap<Id, BTreeSet<String>> {
    let (la, lb) = (crate::links::linked(a), crate::links::linked(b));
    let mut out = BTreeMap::new();
    for id in ids {
        let x = if a.items.contains_key(id) {
            of(a, &la, id, reps, at_a).0
        } else {
            Vec::new()
        };
        let y = if b.items.contains_key(id) {
            of(b, &lb, id, reps, at_b).0
        } else {
            Vec::new()
        };
        let xs: BTreeMap<String, &Joined> = x.iter().map(|j| (j.key(), j)).collect();
        let ys: BTreeMap<String, &Joined> = y.iter().map(|j| (j.key(), j)).collect();
        let mut keys = BTreeSet::new();
        for k in xs.keys().chain(ys.keys()) {
            let differs = match (xs.get(k), ys.get(k)) {
                (Some(p), Some(q)) => change(a, p, b, q).is_some(),
                _ => true,
            };
            if differs {
                keys.insert(k.clone());
            }
        }
        if !keys.is_empty() {
            out.insert(id.clone(), keys);
        }
    }
    out
}

/// `bom.diff`: [`between`] the catalogue at `from` (`HEAD` by default)
/// and at `to` (the working files by default), for `item` or every item.
pub fn diff(
    session: &mut Session,
    item: Option<&str>,
    from: Option<&str>,
    to: Option<&str>,
    within: &[String],
    cost: bool,
) -> Result<Value> {
    let from = from.unwrap_or("HEAD");
    let (a, at_a) = crate::bom::at_rev(session, Some(from), item)?;
    let (b, at_b) = crate::bom::at_rev(session, to, item)?;
    let only = item
        .map(|i| crate::load::or_missing(b.find(i), |_| a.find(i)))
        .transpose()?;
    let mut reps = crate::bom::disk(session, within);
    let others = if cost {
        crate::numbers::others(session.root(), &crate::check::elsewhere(within))
    } else {
        Vec::new()
    };
    let (wa, wb) = (
        crate::rollup::World::load(&a, &others),
        crate::rollup::World::load(&b, &others),
    );
    let (mut ka, mut kb) = (
        crate::costing::Walk::new(&wa, false),
        crate::costing::Walk::new(&wb, false),
    );
    let mut v = between_with(
        &a,
        &at_a,
        &b,
        &at_b,
        only.as_ref(),
        &mut reps,
        cost.then_some((&mut ka, &mut kb)),
    );
    if cost {
        v["basis"] = json!(crate::costing::BASIS);
    }

    v["from"] = json!(from);
    v["to"] = json!(to.unwrap_or("working"));
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bom::tests::{id, line, pcba, rep};
    use crate::catalogue::tests::pid;

    #[test]
    fn a_cost_diff_shows_extended_costs_and_sums_even_for_a_price_change() {
        let a = crate::costing::tests::kit();
        let mut b = a.clone();
        // SCREW re-priced, no line changed.
        b.item_mut(&id("0000000000002"))
            .unwrap()
            .cost
            .as_mut()
            .unwrap()
            .amount = "25".into();
        let (wa, wb) = (
            crate::rollup::World::alone(&a),
            crate::rollup::World::alone(&b),
        );
        let mut reps = Fixed::default();
        let d = between_with(
            &a,
            &At::Working,
            &b,
            &At::Working,
            None,
            &mut reps,
            Some((
                &mut crate::costing::Walk::new(&wa, false),
                &mut crate::costing::Walk::new(&wb, false),
            )),
        );
        assert_eq!(
            d["summary"],
            serde_json::json!({"added": 0, "removed": 0, "changed": 2})
        );
        let kit = d["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["number"] == "KIT")
            .unwrap();
        assert_eq!(
            kit["changed"][0]["extended"],
            serde_json::json!({"from": {"USD": "0.5"}, "to": {"USD": "1"}})
        );
        assert_eq!(
            kit["sum"]["from"]["currencies"],
            serde_json::json!({"USD": "0.5"})
        );
        assert_eq!(
            kit["sum"]["to"]["currencies"],
            serde_json::json!({"USD": "1"})
        );
        let sub = d["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["number"] == "SUB")
            .unwrap();
        assert_eq!(
            sub["changed"][0]["extended"]["to"],
            serde_json::json!({"USD": "0.75"})
        );
        // Without cost, the same two catalogues differ in nothing.
        assert_eq!(
            between(&a, &At::Working, &b, &At::Working, None, &mut reps)["items"],
            serde_json::json!([])
        );
    }

    #[test]
    fn a_diff_keys_own_lines_by_id_and_read_lines_by_key() {
        let (f, mut reps) = pcba();
        let a = Catalogue::load(&f).unwrap();
        let mut b = a.clone();
        {
            let pcba = b.item_mut(&id("0000000000001")).unwrap();
            pcba.bom[0].quantity = "0.75".into(); // changed
            pcba.bom.remove(1); // removed
            pcba.bom.push(line(3, "0000000000003", "2")); // added
        }
        let mut after = reps.clone();
        after.0.insert(
            (
                "ryucad".into(),
                pid(3),
                crate::id::Id::parse("box", "part").unwrap(),
            ),
            vec![rep(Some(3), "screw", 6), rep(Some(3), "lid", 1)],
        );
        // One reader serving both sides: the "to" side's lines differ.
        struct Two(Fixed, Fixed);
        impl Reps for Two {
            fn lines(
                &mut self,
                l: &crate::item::Link,
                at: &At,
            ) -> crate::error::Result<crate::reps::Read> {
                match at {
                    At::Working => self.1.lines(l, at),
                    At::Commit(_) => self.0.lines(l, at),
                }
            }
        }
        let mut two = Two(reps.clone(), after);
        let d = between(
            &a,
            &At::Commit("c0".into()),
            &b,
            &At::Working,
            None,
            &mut two,
        );
        assert_eq!(
            d["summary"],
            serde_json::json!({"added": 1, "removed": 1, "changed": 2})
        );
        let it = &d["items"][0];
        assert_eq!(it["item"], "0000000000001");
        assert_eq!(it["number"], "PCBA-1");
        assert_eq!(
            it["changed"][0]["quantity"],
            serde_json::json!({"from": "0.5", "to": "0.75"})
        );
        assert_eq!(it["changed"][1]["from"], "ryucad");
        assert_eq!(
            it["changed"][1]["quantity"],
            serde_json::json!({"from": "4", "to": "6"})
        );
        assert_eq!(it["removed"][0]["number"], "SCREW-1");
        assert_eq!(it["added"][0]["number"], "MCU-1");
        // Asked about one item, only it; an unchanged catalogue, nothing.
        let one = between(
            &a,
            &At::Working,
            &a,
            &At::Working,
            Some(&id("0000000000002")),
            &mut reps,
        );
        assert_eq!(one["items"], serde_json::json!([]));
    }
}
