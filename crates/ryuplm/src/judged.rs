//! A catalogue's findings kept by pass (#1310): what [`crate::judge::all`]
//! gives, held so that a write of item files judges again only what those
//! items can reach. Each pass is kept whole or by item; [`Judged::faults`]
//! lays them out in `all`'s order, and `all` is that layout of
//! [`Judged::of`], so the two can't differ in order.

use crate::fault::Fault;
use crate::id::Id;
use crate::item::Item;
use crate::judge::{Context, err, warn};
use crate::load::Catalogue;
use crate::source::Source;
use ryupdm::config::Config;
use std::collections::{BTreeMap, BTreeSet};

/// Each item's findings of one pass, in that pass's order; an item with
/// none has no entry.
pub type ByItem = BTreeMap<Id, Vec<Fault>>;

/// A fault's identity: code, item, pointer and path. A write is refused
/// for an error whose identity no error had before.
pub type Key = (String, String, String, String);

pub fn key(f: &Fault) -> Key {
    let d = &f.error.details;
    let s = |k: &str| d[k].as_str().unwrap_or("").to_owned();
    (
        format!("{:?}", f.error.code),
        s("item"),
        s("pointer"),
        s("path"),
    )
}

/// The passes kept by item, in [`Judged::faults`]' order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Pass {
    /// AML, class, declarations, cost, amount.
    Item,
    /// Own BOM lines.
    Lines,
    Properties,
    /// Duplicate numbers and numbers a release holds.
    Duplicates,
    Unschemed,
    /// Foreign legacy labels.
    Foreign,
}

/// The passes kept whole, in [`Judged::faults`]' order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Whole {
    /// Files that don't read.
    Files,
    Links,
    Cycles,
    /// Documents' bytes and the documents items name.
    Documents,
    Ecos,
}

#[derive(Clone, Debug)]
pub struct Judged {
    files: Vec<Fault>,
    /// The settings, or the fault that they don't read.
    config: Result<Config, Fault>,
    imports: Vec<Fault>,
    items: ByItem,
    links: Vec<Fault>,
    lines: ByItem,
    cycles: Vec<Fault>,
    documents: Vec<Fault>,
    ecos: Vec<Fault>,
    properties: ByItem,
    duplicates: ByItem,
    unschemed: ByItem,
    /// Documents' duplicate and unschemed numbers.
    doc_numbers: Vec<Fault>,
    elsewhere: Vec<Fault>,
    eco_unschemed: Vec<Fault>,
    foreign: ByItem,
    /// Each number's items, in ID order.
    numbers: BTreeMap<String, Vec<Id>>,
    /// The item space's numbers a release record holds ([`crate::numbers::held_by`]).
    held: BTreeMap<String, Vec<Id>>,
    /// The items with a release ([`crate::import::history::released`]).
    released: BTreeSet<Id>,
    /// Each own child named by a line, with the items whose lines name it:
    /// whether a child exists is its parents' finding.
    parents: BTreeMap<Id, BTreeSet<Id>>,
    /// How many errors have each identity.
    errors: BTreeMap<Key, u32>,
    /// Errors and warnings naming each item (`details.item`): the item
    /// list's counts.
    counts: BTreeMap<String, (u32, u32)>,
}

/// What writing some item files changes: each pass's new findings for the
/// items it reaches (an empty list for none), and the whole passes judged
/// again. Built by [`Judged::after`], kept by [`Judged::apply`].
#[derive(Debug, Default)]
pub struct Update {
    by_item: BTreeMap<Pass, ByItem>,
    whole: BTreeMap<Whole, Vec<Fault>>,
    numbers: BTreeMap<String, Vec<Id>>,
    /// (child, parent, named now).
    parents: Vec<(Id, Id, bool)>,
}

/// `f` of each item in `ids` that `cat` has, by item, only those with
/// findings.
fn by_item(cat: &Catalogue, f: impl Fn(&Id, &Item) -> Vec<Fault> + Sync) -> ByItem {
    crate::judge::per_item(cat, |id, item| {
        let v = f(id, item);
        if v.is_empty() {
            Vec::new()
        } else {
            vec![(id.clone(), v)]
        }
    })
    .into_iter()
    .collect()
}

/// Each own child of `item`'s lines, as written (whether or not the
/// catalogue has it).
fn children<'a>(cat: &'a Catalogue, item: &'a Item) -> impl Iterator<Item = &'a Id> {
    item.bom
        .iter()
        .filter_map(|l| crate::bom::local(&cat.manifest.project, &l.item))
}

/// The duplicates pass for every item in `groups`' numbers: each group's
/// members all given, so their findings are the catalogue's.
fn duplicates_of(
    cat: &Catalogue,
    held: &BTreeMap<String, Vec<Id>>,
    members: &BTreeSet<Id>,
) -> ByItem {
    let items = members
        .iter()
        .filter_map(|id| cat.items.get_key_value(id).map(|(i, x)| (i, &**x)));
    duplicates_in(held, items)
}

/// The duplicates pass over `items`, by item.
fn duplicates_in<'a>(
    held: &BTreeMap<String, Vec<Id>>,
    items: impl Iterator<Item = (&'a Id, &'a Item)> + Clone,
) -> ByItem {
    let mut out = ByItem::new();
    for e in crate::numbers::duplicates_among(held, items) {
        let id = Id::parse(e.details["item"].as_str().unwrap_or(""), "item")
            .expect("a duplicate names its item");
        out.entry(id).or_default().push(err(e));
    }
    out
}

impl Judged {
    /// Every finding of `cat`'s own files, by pass, with the indexes and
    /// tallies [`Judged::after`] and [`Judged::counts`] read.
    pub fn of(src: &dyn Source, cat: &Catalogue, cx: &Context) -> Judged {
        let mut j = Judged::passes(src, cat, cx);
        for (id, item) in &cat.items {
            j.numbers
                .entry(item.number.clone())
                .or_default()
                .push(id.clone());
            for c in children(cat, item) {
                j.parents.entry(c.clone()).or_default().insert(id.clone());
            }
        }
        let mut errors = BTreeMap::new();
        let mut counts = BTreeMap::new();
        j.each(|f| tally(&mut errors, &mut counts, f, true));
        j.errors = errors;
        j.counts = counts;
        j
    }

    /// Every finding, in [`crate::judge::all`]'s order, with no index or
    /// tally built: what a check reads once (ryuplm 10.D's check bar).
    pub fn all(src: &dyn Source, cat: &Catalogue, cx: &Context) -> Vec<Fault> {
        Judged::passes(src, cat, cx).into_faults()
    }

    /// Each pass's findings, the indexes and tallies empty.
    fn passes(src: &dyn Source, cat: &Catalogue, cx: &Context) -> Judged {
        let config = crate::judge::config(src);
        let c = config.as_ref().ok();
        let files = cat.faults.iter().cloned().map(err).collect();
        let imports = crate::import::judge(src, cat, c)
            .into_iter()
            .map(err)
            .collect();
        let items = by_item(cat, |id, item| crate::judge::item_faults(cat, c, id, item));
        let links = crate::links::judge(cat).into_iter().map(err).collect();
        let lines = by_item(cat, |id, item| {
            crate::bom::line_faults(cat, id, item)
                .into_iter()
                .map(err)
                .collect()
        });
        let cycles = crate::bom::cycle_faults(cat).into_iter().map(err).collect();
        let documents = crate::documents::judge(src, cat);
        let ecos = crate::ecos::judge(src, cat);
        let held = crate::numbers::held_by(src, cat).0;
        let released = crate::import::history::released(src).unwrap_or_default();
        let (properties, duplicates, unschemed, doc_numbers, elsewhere, eco_unschemed, foreign) =
            match c {
                Some(c) => {
                    let properties = by_item(cat, |id, item| {
                        crate::judge::item_properties(cat, c, id, item)
                            .into_iter()
                            .map(err)
                            .collect()
                    });
                    let duplicates = duplicates_in(&held, cat.items.iter().map(|(i, x)| (i, &**x)));
                    let unschemed = by_item(cat, |id, item| {
                        crate::numbers::unschemed_item(c, id, item)
                            .into_iter()
                            .map(warn)
                            .collect()
                    });
                    let mut doc_numbers: Vec<Fault> = crate::numbers::document_duplicates(src, cat)
                        .into_iter()
                        .map(err)
                        .collect();
                    doc_numbers.extend(
                        crate::numbers::document_unschemed(cat, c)
                            .into_iter()
                            .map(warn),
                    );
                    let elsewhere = crate::judge::elsewhere(cat, cx);
                    let eco_unschemed = crate::numbers::eco_unschemed(cat, c)
                        .into_iter()
                        .map(warn)
                        .collect();
                    let foreign = by_item(cat, |id, item| {
                        crate::import::history::foreign_item(&released, c, id, item)
                            .into_iter()
                            .map(warn)
                            .collect()
                    });
                    (
                        properties,
                        duplicates,
                        unschemed,
                        doc_numbers,
                        elsewhere,
                        eco_unschemed,
                        foreign,
                    )
                }
                None => Default::default(),
            };
        Judged {
            files,
            config,
            imports,
            items,
            links,
            lines,
            cycles,
            documents,
            ecos,
            properties,
            duplicates,
            unschemed,
            doc_numbers,
            elsewhere,
            eco_unschemed,
            foreign,
            numbers: BTreeMap::new(),
            held,
            released,
            parents: BTreeMap::new(),
            errors: BTreeMap::new(),
            counts: BTreeMap::new(),
        }
    }

    /// Every finding, moved out in [`crate::judge::all`]'s order.
    fn into_faults(self) -> Vec<Fault> {
        let mut out = self.files;
        out.extend(self.config.err());
        out.extend(self.imports);
        out.extend(self.items.into_values().flatten());
        out.extend(self.links);
        out.extend(self.lines.into_values().flatten());
        out.extend(self.cycles);
        out.extend(self.documents);
        out.extend(self.ecos);
        out.extend(self.properties.into_values().flatten());
        out.extend(self.duplicates.into_values().flatten());
        out.extend(self.unschemed.into_values().flatten());
        out.extend(self.doc_numbers);
        out.extend(self.elsewhere);
        out.extend(self.eco_unschemed);
        out.extend(self.foreign.into_values().flatten());
        out
    }

    /// Each finding in [`crate::judge::all`]'s order.
    fn each<'a>(&'a self, mut f: impl FnMut(&'a Fault)) {
        let flat = |v: &'a ByItem, f: &mut dyn FnMut(&'a Fault)| {
            for x in v.values().flatten() {
                f(x);
            }
        };
        self.files.iter().for_each(&mut f);
        if let Err(c) = &self.config {
            f(c);
        }
        self.imports.iter().for_each(&mut f);
        flat(&self.items, &mut f);
        self.links.iter().for_each(&mut f);
        flat(&self.lines, &mut f);
        self.cycles.iter().for_each(&mut f);
        self.documents.iter().for_each(&mut f);
        self.ecos.iter().for_each(&mut f);
        flat(&self.properties, &mut f);
        flat(&self.duplicates, &mut f);
        flat(&self.unschemed, &mut f);
        self.doc_numbers.iter().for_each(&mut f);
        self.elsewhere.iter().for_each(&mut f);
        self.eco_unschemed.iter().for_each(&mut f);
        flat(&self.foreign, &mut f);
    }

    /// Every finding, in [`crate::judge::all`]'s order.
    pub fn faults(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        self.each(|f| out.push(f.clone()));
        out
    }

    /// Errors and warnings naming each item.
    pub fn counts(&self) -> &BTreeMap<String, (u32, u32)> {
        &self.counts
    }

    fn pass(&self, p: Pass) -> &ByItem {
        match p {
            Pass::Item => &self.items,
            Pass::Lines => &self.lines,
            Pass::Properties => &self.properties,
            Pass::Duplicates => &self.duplicates,
            Pass::Unschemed => &self.unschemed,
            Pass::Foreign => &self.foreign,
        }
    }

    fn pass_mut(&mut self, p: Pass) -> &mut ByItem {
        match p {
            Pass::Item => &mut self.items,
            Pass::Lines => &mut self.lines,
            Pass::Properties => &mut self.properties,
            Pass::Duplicates => &mut self.duplicates,
            Pass::Unschemed => &mut self.unschemed,
            Pass::Foreign => &mut self.foreign,
        }
    }

    fn whole(&self, w: Whole) -> &Vec<Fault> {
        match w {
            Whole::Files => &self.files,
            Whole::Links => &self.links,
            Whole::Cycles => &self.cycles,
            Whole::Documents => &self.documents,
            Whole::Ecos => &self.ecos,
        }
    }

    fn whole_mut(&mut self, w: Whole) -> &mut Vec<Fault> {
        match w {
            Whole::Files => &mut self.files,
            Whole::Links => &mut self.links,
            Whole::Cycles => &mut self.cycles,
            Whole::Documents => &mut self.documents,
            Whole::Ecos => &mut self.ecos,
        }
    }

    /// What writing some item files changes: `after` the catalogue with
    /// them written ([`Catalogue::apply_writes`]) and `before` each written
    /// item as it was (`None`, none). Every other file is as it was, so the
    /// passes that read none of these items keep their findings; `src`,
    /// the files as they were, is read only for what those writes can't
    /// change (release records).
    pub fn after(
        &self,
        src: &dyn Source,
        before: &BTreeMap<Id, Option<std::sync::Arc<Item>>>,
        after: &Catalogue,
    ) -> Update {
        let ids: BTreeSet<Id> = before.keys().cloned().collect();
        let ids = &ids;
        let mut u = Update::default();
        u.whole.insert(
            Whole::Files,
            after.faults.iter().cloned().map(err).collect(),
        );
        let now = |id: &Id| after.items.get(id).map(|x| &**x);
        let was = |id: &Id| before.get(id).and_then(|x| x.as_deref());
        let config = self.config.as_ref().ok();
        // The passes that read an item and nothing else that changed.
        let mut item = ByItem::new();
        let mut properties = ByItem::new();
        let mut unschemed = ByItem::new();
        let mut foreign = ByItem::new();
        for id in ids {
            let Some(i) = now(id) else {
                for m in [&mut item, &mut properties, &mut unschemed, &mut foreign] {
                    m.insert(id.clone(), Vec::new());
                }
                continue;
            };
            item.insert(id.clone(), crate::judge::item_faults(after, config, id, i));
            if let Some(c) = config {
                properties.insert(
                    id.clone(),
                    crate::judge::item_properties(after, c, id, i)
                        .into_iter()
                        .map(err)
                        .collect(),
                );
                unschemed.insert(
                    id.clone(),
                    crate::numbers::unschemed_item(c, id, i)
                        .into_iter()
                        .map(warn)
                        .collect(),
                );
                foreign.insert(
                    id.clone(),
                    crate::import::history::foreign_item(&self.released, c, id, i)
                        .into_iter()
                        .map(warn)
                        .collect(),
                );
            }
        }
        // Lines: the written items', and their parents' where an item came
        // or went (a child the catalogue has or hasn't).
        let came_or_went: BTreeSet<&Id> = ids
            .iter()
            .filter(|id| was(id).is_some() != now(id).is_some())
            .collect();
        let mut lines_of: BTreeSet<Id> = ids.clone();
        for id in &came_or_went {
            if let Some(p) = self.parents.get(*id) {
                lines_of.extend(p.iter().cloned());
            }
        }
        let mut lines = ByItem::new();
        for id in &lines_of {
            let v = match now(id) {
                Some(i) => crate::bom::line_faults(after, id, i)
                    .into_iter()
                    .map(err)
                    .collect(),
                None => Vec::new(),
            };
            lines.insert(id.clone(), v);
        }
        // Each written item's own children before and after.
        let mut edges_moved = false;
        for id in ids {
            let old: Vec<&Id> = was(id)
                .map(|i| children(after, i).collect())
                .unwrap_or_default();
            let new: Vec<&Id> = now(id)
                .map(|i| children(after, i).collect())
                .unwrap_or_default();
            if old != new {
                edges_moved = true;
                for c in &old {
                    if !new.contains(c) {
                        u.parents.push(((*c).clone(), id.clone(), false));
                    }
                }
                for c in &new {
                    if !old.contains(c) {
                        u.parents.push(((*c).clone(), id.clone(), true));
                    }
                }
            }
        }
        let came_or_went_named = came_or_went
            .iter()
            .any(|id| self.parents.get(*id).is_some_and(|p| !p.is_empty()));
        if edges_moved || came_or_went_named {
            u.whole.insert(
                Whole::Cycles,
                crate::bom::cycle_faults(after)
                    .into_iter()
                    .map(err)
                    .collect(),
            );
        }
        // Links compare items' links with each other: judged again when a
        // written item links anything, before or after.
        if ids.iter().any(|id| {
            was(id).is_some_and(|i| !i.links.is_empty())
                || now(id).is_some_and(|i| !i.links.is_empty())
        }) {
            u.whole.insert(
                Whole::Links,
                crate::links::judge(after).into_iter().map(err).collect(),
            );
        }
        // Items name documents: judged again when a written item names
        // any, before or after.
        if ids.iter().any(|id| {
            was(id).is_some_and(|i| !i.documents.is_empty())
                || now(id).is_some_and(|i| !i.documents.is_empty())
        }) {
            u.whole
                .insert(Whole::Documents, crate::documents::judge(src, after));
        }
        // ECOs name items: judged again when one came or went.
        if !came_or_went.is_empty() && !after.ecos.is_empty() {
            u.whole.insert(Whole::Ecos, crate::ecos::judge(src, after));
        }
        // Duplicates: every member of a number an item left or took.
        if config.is_some() {
            let mut touched: BTreeSet<String> = BTreeSet::new();
            for id in ids {
                let (o, n) = (was(id).map(|i| &i.number), now(id).map(|i| &i.number));
                if o != n {
                    touched.extend(o.cloned());
                    touched.extend(n.cloned());
                }
            }
            // Each number's written items, built once (#2070: scanning the
            // write once per touched number was quadratic in a first import).
            let mut written_as: BTreeMap<&String, Vec<&Id>> = BTreeMap::new();
            for id in ids {
                if let Some(i) = now(id) {
                    written_as.entry(&i.number).or_default().push(id);
                }
            }
            let mut members: BTreeSet<Id> = BTreeSet::new();
            for n in &touched {
                let mut v: Vec<Id> = self
                    .numbers
                    .get(n)
                    .map(|v| v.iter().filter(|id| !ids.contains(*id)).cloned().collect())
                    .unwrap_or_default();
                members.extend(self.numbers.get(n).into_iter().flatten().cloned());
                v.extend(
                    written_as
                        .get(n)
                        .into_iter()
                        .flatten()
                        .map(|id| (*id).clone()),
                );
                v.sort();
                members.extend(v.iter().cloned());
                u.numbers.insert(n.clone(), v);
            }
            // An item whose number stayed keeps its findings: they read
            // its group and the held numbers, neither of which moved.
            let mut d = duplicates_of(after, &self.held, &members);
            for id in &members {
                d.entry(id.clone()).or_default();
            }
            u.by_item.insert(Pass::Duplicates, d);
            u.by_item.insert(Pass::Properties, properties);
            u.by_item.insert(Pass::Unschemed, unschemed);
            u.by_item.insert(Pass::Foreign, foreign);
        }
        u.by_item.insert(Pass::Item, item);
        u.by_item.insert(Pass::Lines, lines);
        u
    }

    /// The errors `u` would add, in [`crate::judge::all`]'s order: those
    /// whose identity no error has now.
    pub fn added_errors(&self, u: &Update) -> Vec<Fault> {
        let mut out = Vec::new();
        let mut take = |f: &Fault| {
            if f.is_error() && !self.errors.contains_key(&key(f)) {
                out.push(f.clone());
            }
        };
        // In `each`'s order: files, items, links, lines, cycles,
        // documents, ECOs, properties, duplicates, unschemed, foreign.
        let order: [Result<Pass, Whole>; 11] = [
            Err(Whole::Files),
            Ok(Pass::Item),
            Err(Whole::Links),
            Ok(Pass::Lines),
            Err(Whole::Cycles),
            Err(Whole::Documents),
            Err(Whole::Ecos),
            Ok(Pass::Properties),
            Ok(Pass::Duplicates),
            Ok(Pass::Unschemed),
            Ok(Pass::Foreign),
        ];
        for o in order {
            match o {
                Ok(p) => {
                    if let Some(m) = u.by_item.get(&p) {
                        m.values().flatten().for_each(&mut take);
                    }
                }
                Err(w) => {
                    if let Some(v) = u.whole.get(&w) {
                        v.iter().for_each(&mut take);
                    }
                }
            }
        }
        out
    }

    /// The errors in `after` (a whole judge's findings) whose identity no
    /// error has now: [`crate::write::added_errors`] with this as before.
    pub fn added_errors_of(&self, after: &[Fault]) -> Vec<Fault> {
        after
            .iter()
            .filter(|f| f.is_error() && !self.errors.contains_key(&key(f)))
            .cloned()
            .collect()
    }

    /// Keeps `u`: the findings this judges become the written catalogue's.
    /// Returns the items whose findings moved (`details.item`), whose
    /// counts the item list shows.
    pub fn apply(&mut self, u: Update) -> BTreeSet<String> {
        let mut errors = std::mem::take(&mut self.errors);
        let mut counts = std::mem::take(&mut self.counts);
        let mut moved: BTreeSet<String> = BTreeSet::new();
        let mut tally = |errors: &mut BTreeMap<Key, u32>,
                         counts: &mut BTreeMap<String, (u32, u32)>,
                         f: &Fault,
                         add: bool| {
            if let Some(i) = f.error.details["item"].as_str() {
                moved.insert(i.to_owned());
            }
            tally(errors, counts, f, add);
        };
        for (w, v) in u.whole {
            for f in self.whole(w) {
                tally(&mut errors, &mut counts, f, false);
            }
            for f in &v {
                tally(&mut errors, &mut counts, f, true);
            }
            *self.whole_mut(w) = v;
        }
        for (p, m) in u.by_item {
            for (id, v) in m {
                if let Some(old) = self.pass(p).get(&id) {
                    for f in old {
                        tally(&mut errors, &mut counts, f, false);
                    }
                }
                for f in &v {
                    tally(&mut errors, &mut counts, f, true);
                }
                if v.is_empty() {
                    self.pass_mut(p).remove(&id);
                } else {
                    self.pass_mut(p).insert(id, v);
                }
            }
        }
        for (n, v) in u.numbers {
            if v.is_empty() {
                self.numbers.remove(&n);
            } else {
                self.numbers.insert(n, v);
            }
        }
        for (c, p, named) in u.parents {
            if named {
                self.parents.entry(c).or_default().insert(p);
            } else if let Some(s) = self.parents.get_mut(&c) {
                s.remove(&p);
                if s.is_empty() {
                    self.parents.remove(&c);
                }
            }
        }
        self.errors = errors;
        self.counts = counts;
        moved
    }
}

/// Counts `f` in (`add`) or out of the identities and the item counts.
fn tally(
    errors: &mut BTreeMap<Key, u32>,
    counts: &mut BTreeMap<String, (u32, u32)>,
    f: &Fault,
    add: bool,
) {
    if f.is_error() {
        let k = key(f);
        if add {
            *errors.entry(k).or_default() += 1;
        } else if let Some(n) = errors.get_mut(&k) {
            *n -= 1;
            if *n == 0 {
                errors.remove(&k);
            }
        }
    }
    if let Some(i) = f.error.details["item"].as_str() {
        let c = counts.entry(i.to_owned()).or_default();
        let n = if f.is_error() { &mut c.0 } else { &mut c.1 };
        if add {
            *n += 1;
        } else {
            *n -= 1;
        }
        if *c == (0, 0) {
            counts.remove(i);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::item::{ItemRef, Line, Link};
    use serde_json::Value;

    /// xorshift64: the same writes on every platform.
    fn next(s: &mut u64) -> u64 {
        *s ^= *s << 13;
        *s ^= *s >> 7;
        *s ^= *s << 17;
        *s
    }

    fn pick<'a, T>(s: &mut u64, v: &'a [T]) -> &'a T {
        &v[(next(s) % v.len() as u64) as usize]
    }

    /// A seeded write of one to three item files over `cat`: a name, a
    /// number (another item's, a scheme's, a fresh one), a class, a BOM
    /// line added (to an item, to an ID no item has) or the lines dropped,
    /// a link (one another item has too) or the links dropped, a document
    /// no catalogue has named or the documents dropped, the item deleted,
    /// a new item, or a file that doesn't read.
    pub(crate) fn write(s: &mut u64, cat: &Catalogue) -> Vec<(String, Option<String>)> {
        let ids: Vec<&Id> = cat.items.keys().collect();
        let mut out = Vec::new();
        for _ in 0..1 + next(s) % 3 {
            let id = (*pick(s, &ids)).clone();
            let other = (*pick(s, &ids)).clone();
            let mut item = Item::clone(&cat.items[&id]);
            let path = crate::ids::item_path(&id);
            match next(s) % 14 {
                0 => item.name = Some(format!("Renamed {}", next(s) % 1000)),
                1 => item.number = cat.items[&other].number.clone(),
                2 => item.number = format!("MECH-{:05}", next(s) % 100_000),
                3 => item.number = format!("Fresh {}", next(s)),
                4 => item.class = Some(pick(s, &["fastener", "machined", "gizmo"]).to_string()),
                5 | 6 => {
                    let child = if next(s).is_multiple_of(4) {
                        Id::parse(&crate::ids::text(next(s) << 8), "item").unwrap()
                    } else {
                        other.clone()
                    };
                    item.bom.push(Line {
                        line: Id::parse(&crate::ids::text(next(s) << 8), "line").unwrap(),
                        item: ItemRef {
                            catalogue: None,
                            item: child,
                        },
                        quantity: pick(s, &["1", "2", "0", "x"]).to_string(),
                        unit: None,
                        find: None,
                        refdes: None,
                        notes: None,
                    });
                }
                7 => item.bom.clear(),
                8 => match cat.items[&other].links.first() {
                    Some(l) => item.links = vec![l.clone()],
                    None => item.links.push(Link {
                        product: "ryucad".into(),
                        project: crate::id::ProjectId::from_bytes([3; 16]),
                        part: Id::parse(&crate::ids::text((next(s) % 50) << 8), "part").unwrap(),
                    }),
                },
                9 => {
                    out.push((path, None));
                    continue;
                }
                10 => {
                    let new = Id::parse(&crate::ids::text(next(s) << 8), "item").unwrap();
                    let mut n = Item::new(&cat.items[&other].number);
                    n.class = Some("label".into());
                    out.push((crate::ids::item_path(&new), Some(n.to_text())));
                    continue;
                }
                11 => item.documents.push(crate::document::DocRef {
                    catalogue: None,
                    document: Id::parse(&crate::ids::text(next(s) << 8), "document").unwrap(),
                }),
                12 => item.documents.clear(),
                _ => {
                    out.push((path, Some("{\"format\": 1".into())));
                    continue;
                }
            }
            out.push((path, Some(item.to_text())));
        }
        out
    }

    fn json(v: &[Fault]) -> Vec<Value> {
        v.iter().map(Fault::to_json).collect()
    }

    /// #1310: each of 300 seeded writes judged by what it reaches gives
    /// the findings, the refusals and the item counts a whole judge gives,
    /// and the written catalogue is the one read whole.
    #[test]
    fn writes_judged_by_what_they_reach_are_judged_as_a_whole() {
        let (mut files, _) = crate::testing::structure("judged", 240);
        let mut cat = Catalogue::load(&files).unwrap();
        let cx = Context::default();
        let mut j = Judged::of(&files, &cat, &cx);
        assert_eq!(
            json(&j.faults()),
            json(&crate::judge::all(&files, &cat, &cx))
        );
        let mut s = 0x9e37_79b9_7f4a_7c15u64;
        let mut refused = 0;
        for step in 0..300 {
            let writes = write(&mut s, &cat);
            let before = format!("{cat:?}");
            let undo = cat.apply_writes(&writes).expect("item files only");
            if step % 5 == 4 {
                cat.undo(undo);
                assert_eq!(format!("{cat:?}"), before, "step {step}: undone");
                continue;
            }
            let mut after_files = files.clone();
            for (p, t) in &writes {
                match t {
                    Some(t) => {
                        after_files.insert(p.clone(), t.clone().into_bytes());
                    }
                    None => {
                        after_files.remove(p);
                    }
                }
            }
            let read = Catalogue::load(&after_files).unwrap();
            assert_eq!(
                format!("{cat:?}"),
                format!("{read:?}"),
                "step {step}: the catalogue"
            );
            let u = j.after(&after_files, &undo.items, &cat);
            let whole = crate::judge::all(&after_files, &cat, &cx);
            let added = j.added_errors(&u);
            assert_eq!(
                json(&added),
                json(&crate::write::added_errors(&j.faults(), &whole)),
                "step {step}: what is refused"
            );
            if !added.is_empty() {
                refused += 1;
            }
            j.apply(u);
            assert_eq!(json(&j.faults()), json(&whole), "step {step}: the findings");
            let mut counts: BTreeMap<String, (u32, u32)> = BTreeMap::new();
            for f in &whole {
                if let Some(i) = f.error.details["item"].as_str() {
                    let c = counts.entry(i.to_owned()).or_default();
                    if f.is_error() {
                        c.0 += 1;
                    } else {
                        c.1 += 1;
                    }
                }
            }
            assert_eq!(j.counts(), &counts, "step {step}: the counts");
            files = after_files;
        }
        assert!(
            refused > 25 && refused < 220,
            "both kinds of write: {refused} refused"
        );
    }

    /// #2070: one write of 40 new items, in groups sharing new numbers and
    /// some taking numbers the catalogue already has, is judged as a whole
    /// judge judges it (the duplicates pass reads each number's written
    /// items from one map, not by scanning the write per number).
    #[test]
    fn a_write_of_many_items_sharing_numbers_is_judged_as_a_whole() {
        let (files, _) = crate::testing::structure("many", 60);
        let mut cat = Catalogue::load(&files).unwrap();
        let cx = Context::default();
        let mut j = Judged::of(&files, &cat, &cx);
        let taken: Vec<String> = cat
            .items
            .values()
            .take(5)
            .map(|i| i.number.clone())
            .collect();
        let mut writes = Vec::new();
        for k in 0..40u64 {
            let id = Id::parse(&crate::ids::text((0xabc0_0000 + k) << 8), "item").unwrap();
            let number = if k % 8 == 0 {
                taken[(k / 8) as usize % taken.len()].clone()
            } else {
                format!("NEW-{}", k / 3)
            };
            writes.push((
                crate::ids::item_path(&id),
                Some(Item::new(&number).to_text()),
            ));
        }
        let mut after_files = files.clone();
        for (p, t) in &writes {
            after_files.insert(p.clone(), t.clone().unwrap().into_bytes());
        }
        let undo = cat.apply_writes(&writes).expect("item files only");
        assert_eq!(undo.items.len(), 40, "every item new");
        let u = j.after(&after_files, &undo.items, &cat);
        let whole = crate::judge::all(&after_files, &cat, &cx);
        assert_eq!(
            json(&j.added_errors(&u)),
            json(&crate::write::added_errors(&j.faults(), &whole)),
            "what is refused"
        );
        assert!(
            whole
                .iter()
                .any(|f| f.error.code == crate::error::Code::PartNumberDuplicate),
            "the write makes duplicates"
        );
        j.apply(u);
        assert_eq!(json(&j.faults()), json(&whole), "the findings");
    }
}
