//! The item list a session keeps (design 938): each item's row with its
//! lifecycle state and its own faults counted, and each sort's order,
//! built once per catalogue generation and release-branch refs. A window
//! of `item list` over 100,000 items is then one pass over rows in
//! memory, never a judge of the catalogue per request.

use crate::Plm;
use crate::id::Id;
use crate::session::Session;
use std::collections::BTreeMap;
use std::sync::Arc;

/// One item as the list shows it.
#[derive(Clone, Debug)]
pub struct Row {
    pub id: Id,
    pub number: String,
    pub name: Option<String>,
    pub class: Option<String>,
    /// `each` unless the item says otherwise.
    pub unit: String,
    pub make_buy: Option<String>,
    /// ryupdm's state name: `in_work`, `released`, `modified`,
    /// `obsolete`, `unknown`.
    pub state: String,
    /// The label that state is about.
    pub label: Option<String>,
    /// The catalogue's own files' faults naming this item.
    pub errors: u32,
    pub warnings: u32,
    /// The import mappings its provenance names (`item.source`'s keys).
    pub sources: Vec<String>,
    /// Its effective status under each regulation, in the catalogue's
    /// order (design 1028).
    pub compliance: Vec<crate::compliance::Status>,
    /// The cost as written, when recorded (design 1028).
    pub cost: Option<serde_json::Value>,
    /// Its unit cost: currency, amount ÷ per, and whether that rounded;
    /// `None` without a cost or a currency.
    pub unit_cost: Option<(String, crate::decimal::Dec, bool)>,
    /// What `--text` searches, lower-cased: the number, previous numbers,
    /// name and description, each on its own line.
    pub hay: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sort {
    Id,
    Number,
    Name,
    Class,
    Cost,
    Compliance,
}

impl Sort {
    pub const NAMES: [&'static str; 6] = ["id", "number", "name", "class", "cost", "compliance"];

    pub fn parse(s: &str) -> Option<Sort> {
        Some(match s {
            "id" => Sort::Id,
            "number" => Sort::Number,
            "name" => Sort::Name,
            "class" => Sort::Class,
            "cost" => Sort::Cost,
            "compliance" => Sort::Compliance,
            _ => return None,
        })
    }
}

/// What a listing was built for: the session's generation and the
/// release branch's refs key (empty outside a repository).
pub type Key = (u64, String);

pub struct Listing {
    key: Key,
    /// Counts builds, so a test can tell one listing from the next.
    built: u64,
    rows: Vec<Row>,
    orders: BTreeMap<Sort, Arc<Vec<u32>>>,
    /// Every row's `hay` in row order, each ended by a NUL, and where
    /// each starts: what a text filter scans once (#1178). Built at the
    /// first text filter after the rows last changed.
    text: Option<(String, Vec<u32>)>,
}

/// A text filter's rows: bit `k` of word `k / 64` is row `k`'s.
pub type Matches = Vec<u64>;

/// Whether row `k` is among `m`.
pub fn matched(m: &Matches, k: u32) -> bool {
    m[(k / 64) as usize] >> (k % 64) & 1 == 1
}

impl Listing {
    /// Every item's row, in ID order.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    pub fn built(&self) -> u64 {
        self.built
    }

    /// The rows whose `hay` holds `needle` (already lower-cased): one
    /// scan of every row's text, whatever the sort (#1178).
    pub fn matching(&mut self, needle: &str) -> Matches {
        let n = self.rows.len();
        if needle.is_empty() {
            // Every row holds "": no filter, and no scan matching at
            // every byte (nor at byte 0 of an empty catalogue's text).
            let mut m = vec![u64::MAX; n / 64];
            if !n.is_multiple_of(64) {
                m.push((1u64 << (n % 64)) - 1);
            }
            return m;
        }
        let (buf, starts) = self.text.get_or_insert_with(|| {
            let mut buf = String::with_capacity(self.rows.iter().map(|r| r.hay.len() + 1).sum());
            let mut starts = Vec::with_capacity(self.rows.len());
            for r in &self.rows {
                starts.push(buf.len() as u32);
                buf.push_str(&r.hay);
                buf.push('\0');
            }
            (buf, starts)
        });
        let mut m = vec![0u64; self.rows.len().div_ceil(64)];
        if needle.contains('\0') {
            // A NUL could match across rows: each row on its own.
            for (k, r) in self.rows.iter().enumerate() {
                if r.hay.contains(needle) {
                    m[k / 64] |= 1 << (k % 64);
                }
            }
            return m;
        }
        let mut k = 0usize;
        for (at, _) in buf.match_indices(needle) {
            // The row holding byte `at`: starts only grow, so walk on.
            while k + 1 < starts.len() && starts[k + 1] as usize <= at {
                k += 1;
            }
            m[k / 64] |= 1 << (k % 64);
        }
        m
    }

    /// How rows `a` and `b` compare in `sort`'s order (by key, then by
    /// ID): what [`Listing::order`] sorts by, for one row at a time.
    fn cmp(&self, sort: Sort, a: u32, b: u32) -> std::cmp::Ordering {
        let (ra, rb) = (&self.rows[a as usize], &self.rows[b as usize]);
        let by = match sort {
            Sort::Id => std::cmp::Ordering::Equal,
            Sort::Cost => match (&ra.unit_cost, &rb.unit_cost) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some((c1, d1, _)), Some((c2, d2, _))) => c1.cmp(c2).then_with(|| d1.cmp(d2)),
            },
            Sort::Compliance => ra.compliance.cmp(&rb.compliance),
            _ => key_of(sort, ra).cmp(&key_of(sort, rb)),
        };
        by.then(a.cmp(&b))
    }

    /// Row indices in `sort`'s order: by its key, then by ID. A key an
    /// item lacks sorts after every key. Text compares without case, then
    /// as written, so the order is total and the same everywhere.
    pub fn order(&mut self, sort: Sort) -> Arc<Vec<u32>> {
        if let Some(o) = self.orders.get(&sort) {
            return Arc::clone(o);
        }
        let mut ix: Vec<u32> = (0..self.rows.len() as u32).collect();
        if sort == Sort::Cost {
            // By currency, then unit cost; items without one last; ties
            // in ID order (the sort is stable over rows in ID order).
            ix.sort_by(|a, b| {
                match (
                    &self.rows[*a as usize].unit_cost,
                    &self.rows[*b as usize].unit_cost,
                ) {
                    (None, None) => std::cmp::Ordering::Equal,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (Some((c1, d1, _)), Some((c2, d2, _))) => c1.cmp(c2).then_with(|| d1.cmp(d2)),
                }
            });
            let o = Arc::new(ix);
            self.orders.insert(sort, Arc::clone(&o));
            return o;
        }
        if sort == Sort::Compliance {
            // Worst first under the first regulation, then the next
            // (`Status` is declared worst first); ties in ID order.
            ix.sort_by(|a, b| {
                self.rows[*a as usize]
                    .compliance
                    .cmp(&self.rows[*b as usize].compliance)
            });
            let o = Arc::new(ix);
            self.orders.insert(sort, Arc::clone(&o));
            return o;
        }
        if sort != Sort::Id {
            let keys: Vec<(bool, String, String)> =
                self.rows.iter().map(|r| key_of(sort, r)).collect();
            // Stable: rows are in ID order, so equal keys stay in ID order.
            ix.sort_by(|a, b| keys[*a as usize].cmp(&keys[*b as usize]));
        }
        let o = Arc::new(ix);
        self.orders.insert(sort, Arc::clone(&o));
        o
    }
}

/// A row's key under a sort by text: whether it lacks one (last), the
/// key lower-cased, then as written.
fn key_of(sort: Sort, r: &Row) -> (bool, String, String) {
    let k: Option<&str> = match sort {
        Sort::Id => Some(""),
        Sort::Number => Some(&r.number),
        Sort::Name => r.name.as_deref(),
        Sort::Class => r.class.as_deref(),
        Sort::Cost | Sort::Compliance => unreachable!("not sorted by text"),
    };
    match k {
        Some(s) => (false, s.to_lowercase(), s.to_owned()),
        None => (true, String::new(), String::new()),
    }
}

fn build(session: &mut Session, key: Key, built: u64) -> Listing {
    let releases = crate::release::releases_or_none(session);
    let files = session.files();
    let states = ryupdm::state::derive_all_for::<Plm>(&*files, &releases);
    let counts = session.judged().counts().clone();
    // No regulation, no rollup: the walk reads every item and its
    // representations, which a catalogue without compliance never needs.
    let rolled = (!session
        .catalogue()
        .manifest
        .compliance
        .regulations
        .is_empty())
    .then(|| session.rollup(&[]));
    let rows = session
        .catalogue()
        .items
        .iter()
        .map(|(id, i)| {
            row(
                session.catalogue(),
                id,
                i,
                states.get(id).map(|s| s.to_json()),
                counts.get(id.as_str()).copied().unwrap_or((0, 0)),
                rolled.as_deref(),
            )
        })
        .collect();
    Listing {
        key,
        built,
        rows,
        orders: BTreeMap::new(),
        text: None,
    }
}

/// Item `id`'s row: its lifecycle state as ryupdm gives it, its own
/// faults counted, and its standing under each regulation from `rolled`.
fn row(
    cat: &crate::load::Catalogue,
    id: &Id,
    i: &crate::item::Item,
    state: Option<serde_json::Value>,
    (errors, warnings): (u32, u32),
    rolled: Option<&crate::rollup::Rollup>,
) -> Row {
    let mut hay = i.number.to_lowercase();
    for s in i
        .previous_numbers
        .iter()
        .chain(i.name.iter())
        .chain(i.description.iter())
    {
        hay.push('\n');
        hay.push_str(&s.to_lowercase());
    }
    Row {
        id: id.clone(),
        number: i.number.clone(),
        name: i.name.clone(),
        class: i.class.clone(),
        unit: i.unit().to_owned(),
        make_buy: i.make_buy.clone(),
        state: state
            .as_ref()
            .and_then(|s| s["state"].as_str())
            .unwrap_or("in_work")
            .to_owned(),
        label: state
            .as_ref()
            .and_then(|s| s["label"].as_str())
            .map(str::to_owned),
        errors,
        warnings,
        sources: i.source.keys().cloned().collect(),
        compliance: rolled
            .as_ref()
            .map(|r| {
                (0..r.regulations.len())
                    .map(|k| r.standing(id, k).effective)
                    .collect()
            })
            .unwrap_or_default(),
        cost: i.cost.as_deref().map(crate::cost::Cost::to_json),
        unit_cost: i.cost.as_ref().and_then(|c| {
            let cur = c.currency_in(cat)?.to_owned();
            let (u, r) = c.unit();
            Some((cur, u, r))
        }),
        hay,
    }
}

/// The listing of `key`'s generation from `l`, one generation behind:
/// the rows of the items the session's last write wrote or whose
/// findings it moved built again, the rest kept, each sort kept with
/// those rows placed again (#1310). The same listing [`build`] gives.
fn update(l: &mut Listing, session: &mut Session, key: Key, w: &crate::session::Written) {
    let mut ids: std::collections::BTreeSet<Id> = w.items.clone();
    ids.extend(w.judged.iter().filter_map(|i| Id::parse(i, "item").ok()));
    let releases = crate::release::releases_or_none(session);
    let files = session.files();
    let config = ryupdm::config::Config::read_in(&*files, crate::catalogue::NAME);
    let records = ryupdm::record::Records::read_in(&*files, crate::catalogue::NAME);
    session.judged();
    let counts = session.judged_now().expect("judged just now").counts();
    let cat = session.catalogue();
    let fresh: Vec<Row> = ids
        .iter()
        .filter_map(|id| {
            let i = cat.items.get(id)?;
            let state = match (&config, &records) {
                (Ok(c), Ok(r)) => ryupdm::state::of_for::<Plm>(&*files, c, r, id, &releases),
                (Err(e), _) | (_, Err(e)) => ryupdm::state::unknown(e.clone()),
            };
            Some(row(
                cat,
                id,
                i,
                Some(state.to_json()),
                counts.get(id.as_str()).copied().unwrap_or((0, 0)),
                None,
            ))
        })
        .collect();
    // Nothing came or went: the rows built again take their places, and
    // each order drops and places them again.
    let at: Option<Vec<u32>> = (fresh.len() == ids.len())
        .then(|| {
            fresh
                .iter()
                .map(|f| {
                    l.rows
                        .binary_search_by(|r| r.id.cmp(&f.id))
                        .ok()
                        .map(|k| k as u32)
                })
                .collect()
        })
        .flatten();
    if let Some(at) = at {
        for (f, &k) in fresh.into_iter().zip(&at) {
            l.rows[k as usize] = f;
        }
        let mut gone = at.clone();
        gone.sort_unstable();
        let sorts: Vec<Sort> = l.orders.keys().copied().collect();
        for sort in sorts {
            let was = l.orders.remove(&sort).expect("listed");
            let mut o: Vec<u32> = was
                .iter()
                .copied()
                .filter(|k| gone.binary_search(k).is_err())
                .collect();
            for &k in &at {
                let p = o.partition_point(|&x| l.cmp(sort, x, k) == std::cmp::Ordering::Less);
                o.insert(p, k);
            }
            l.orders.insert(sort, Arc::new(o));
        }
        l.text = None;
        l.key = key;
        return;
    }
    // The rows merged in ID order; `moved[k]` is old row k's new index,
    // or `None` for a row built again or gone.
    let old = std::mem::take(&mut l.rows);
    let mut moved: Vec<Option<u32>> = Vec::with_capacity(old.len());
    let mut placed: Vec<u32> = Vec::with_capacity(fresh.len());
    let mut fresh = fresh.into_iter().peekable();
    for r in old {
        while fresh.peek().is_some_and(|f| f.id < r.id) {
            placed.push(l.rows.len() as u32);
            l.rows.push(fresh.next().expect("peeked"));
        }
        if ids.contains(&r.id) {
            moved.push(None);
            if fresh.peek().is_some_and(|f| f.id == r.id) {
                placed.push(l.rows.len() as u32);
                l.rows.push(fresh.next().expect("peeked"));
            }
        } else {
            moved.push(Some(l.rows.len() as u32));
            l.rows.push(r);
        }
    }
    for f in fresh {
        placed.push(l.rows.len() as u32);
        l.rows.push(f);
    }
    let sorts: Vec<Sort> = l.orders.keys().copied().collect();
    for sort in sorts {
        let was = l.orders.remove(&sort).expect("listed");
        let mut o: Vec<u32> = was.iter().filter_map(|&k| moved[k as usize]).collect();
        for &k in &placed {
            let at = o.partition_point(|&x| l.cmp(sort, x, k) == std::cmp::Ordering::Less);
            o.insert(at, k);
        }
        l.orders.insert(sort, Arc::new(o));
    }
    l.text = None;
    l.key = key;
}

/// The session's listing, taken out of it: the one it holds when the
/// catalogue's generation and the release refs haven't moved, else built
/// now. Give it back with [`put`] so the next request finds it.
pub fn of(session: &mut Session) -> Listing {
    // Reading the release branch fills `session.pdm` with its refs key.
    let _ = crate::release::releases_or_none(session);
    let refs = session
        .pdm
        .as_ref()
        .map(|(k, _)| k.clone())
        .unwrap_or_default();
    let key = (session.generation(), refs);
    let (held, builds) = session.take_listing();
    // One write on, and nothing a rollup reads: the rows it moved again.
    let regulated = !session
        .catalogue()
        .manifest
        .compliance
        .regulations
        .is_empty();
    match held {
        Some(l) if l.key == key => l,
        Some(mut l)
            if !regulated
                && l.key.1 == key.1
                && session
                    .last_write()
                    .is_some_and(|w| w.from == l.key.0 && w.from + 1 == key.0) =>
        {
            let w = session.last_write().expect("checked").clone();
            update(&mut l, session, key, &w);
            l
        }
        _ => build(session, key, builds + 1),
    }
}

pub fn put(session: &mut Session, listing: Listing) {
    session.keep_listing(listing);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::Request;
    use crate::server::tests::{ask, catalogue};
    use crate::session::Session;
    use serde_json::json;

    #[test]
    fn a_catalogue_with_no_regulations_never_rolls_up() {
        let (_d, root) = crate::server::tests::catalogue();
        crate::server::tests::create(&root, "A-1");
        let mut s = crate::session::Session::open(&root).unwrap();
        let rows = super::of(&mut s);
        assert!(rows.rows()[0].compliance.is_empty());
        assert_eq!(s.rollups_built(), 0, "no regulation, no walk");
        // With one, the listing's build walks once.
        let (_d2, root2) = crate::complying::tests::declared();
        let mut s2 = crate::session::Session::open(&root2).unwrap();
        let rows = super::of(&mut s2);
        assert_eq!(rows.rows()[0].compliance.len(), 2);
        assert_eq!(s2.rollups_built(), 1);
    }

    fn make(root: &std::path::Path, number: &str, fields: serde_json::Value) -> String {
        ask(
            root,
            Request::ItemCreate {
                fields: serde_json::from_value(fields).unwrap(),
                number: Some(number.into()),
                next: None,
                expected_revision: None,
            },
        )
        .unwrap()["item"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn rows_are_built_once_per_generation() {
        let (_d, root) = catalogue();
        make(&root, "B-2", json!({"name": "Washer", "make_buy": "buy"}));
        make(&root, "A-1", json!({"name": "Bracket", "unit": "kg"}));
        let mut s = Session::open(&root).unwrap();
        let g = s.generation();
        let l = of(&mut s);
        assert_eq!(l.rows().len(), 2);
        // Rows are in ID order, whatever the numbers.
        let ids: Vec<&str> = l.rows().iter().map(|r| r.id.as_str()).collect();
        let mut sorted = ids.clone();
        sorted.sort();
        assert_eq!(ids, sorted);
        let a = l.rows().iter().find(|r| r.number == "A-1").unwrap();
        assert_eq!((a.unit.as_str(), a.state.as_str()), ("kg", "in_work"));
        // kg with no amount: bom_amount_missing (#1166).
        assert_eq!((a.errors, a.warnings), (0, 1));
        let built = l.built();
        put(&mut s, l);
        // Asked again with nothing changed: the same listing.
        let again = of(&mut s);
        assert_eq!(again.built(), built);
        put(&mut s, again);
        // A file moves: the generation moves and the rows are built again.
        make(&root, "C-3", json!({}));
        s.reload().unwrap();
        assert!(s.generation() > g);
        let l = of(&mut s);
        assert_eq!(l.rows().len(), 3);
        assert_ne!(l.built(), built);
    }

    #[test]
    fn each_order_is_by_its_key_then_by_id() {
        let (_d, root) = catalogue();
        make(&root, "B-2", json!({"name": "alpha", "class": null}));
        make(&root, "A-1", json!({}));
        make(&root, "C-3", json!({"name": "Alpha"}));
        let mut s = Session::open(&root).unwrap();
        let mut l = of(&mut s);
        let numbers = |l: &mut Listing, sort| -> Vec<String> {
            let order = l.order(sort);
            order
                .iter()
                .map(|&k| l.rows()[k as usize].number.clone())
                .collect()
        };
        assert_eq!(numbers(&mut l, Sort::Number), ["A-1", "B-2", "C-3"]);
        // Names compare without case; an item with no name comes last.
        let by_name = numbers(&mut l, Sort::Name);
        assert_eq!(by_name[2], "A-1");
        assert_eq!(Sort::parse("number"), Some(Sort::Number));
        assert_eq!(Sort::parse("nope"), None);
    }

    /// #1178: one scan of the listing's text finds the rows a search of
    /// each row's own text finds, a needle with a NUL in it too.
    #[test]
    fn the_text_scan_finds_each_rows_own_matches() {
        let (_d, root) = catalogue();
        let (files, _) = crate::testing::structure("scan", 150);
        for (p, b) in files {
            if p == crate::catalogue::MANIFEST {
                continue;
            }
            let at = root.join(&p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b).unwrap();
        }
        let mut s = Session::open(&root).unwrap();
        let mut l = of(&mut s);
        assert!(l.rows().len() > 100, "{} rows", l.rows().len());
        for t in [
            "item",
            "item 1",
            "mech",
            "\n",
            "0\n",
            "1\0item",
            "",
            "nothing like it",
        ] {
            let m = l.matching(t);
            let own: Vec<bool> = l.rows().iter().map(|r| r.hay.contains(t)).collect();
            let scanned: Vec<bool> = (0..l.rows().len() as u32).map(|k| matched(&m, k)).collect();
            assert_eq!(scanned, own, "{t:?}");
        }
        assert!(
            l.matching("item").iter().any(|w| *w != 0),
            "something matches"
        );
    }

    /// PR #1964's review: an empty text filter is no filter. On a
    /// catalogue with no items it once indexed an empty bitmap (`""`
    /// matches at byte 0 of an empty text) and panicked; on one with
    /// items it lists every item, as main did.
    #[test]
    fn an_empty_text_filter_lists_everything() {
        let list = |root: &std::path::Path| {
            ask(
                root,
                Request::ItemList {
                    number: None,
                    class: None,
                    text: Some(String::new()),
                    state: None,
                    make_buy: None,
                    faults: None,
                    source: None,
                    compliance: None,
                    counts: false,
                    sort: None,
                    offset: None,
                    limit: None,
                },
            )
            .unwrap()
        };
        let (_d, root) = catalogue();
        let v = list(&root);
        assert_eq!(v["total"], 0);
        assert_eq!(v["items"], json!([]));
        let mut s = Session::open(&root).unwrap();
        assert!(of(&mut s).matching("").is_empty());
        make(&root, "A-1", json!({"name": "Bracket"}));
        make(&root, "B-2", json!({}));
        let v = list(&root);
        assert_eq!(v["total"], 2);
        let numbers: Vec<&str> = v["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["number"].as_str().unwrap())
            .collect();
        assert_eq!(numbers.len(), 2);
        assert!(numbers.contains(&"A-1") && numbers.contains(&"B-2"));
    }

    /// #1310: a listing kept through 60 seeded writes, each write's rows
    /// built again and placed again in every sort, is the listing built
    /// whole: its rows, each sort's order, and what a text filter finds.
    #[test]
    fn a_listing_kept_through_writes_is_the_one_built() {
        let (_d, root) = catalogue();
        let (files, _) = crate::testing::structure("listing", 120);
        for (p, b) in files {
            if p == crate::catalogue::MANIFEST {
                continue;
            }
            let at = root.join(&p);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b).unwrap();
        }
        let mut s = Session::open(&root).unwrap();
        let sorts = Sort::NAMES.map(|n| Sort::parse(n).unwrap());
        let mut l = of(&mut s);
        for sort in sorts {
            l.order(sort);
        }
        put(&mut s, l);
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut kept_through = 0;
        for step in 0..60 {
            let cat = s.catalogue().clone();
            let writes = crate::judged::tests::write(&mut seed, &cat);
            let generation = s.generation();
            let _ = crate::write::commit(&mut s, "testing", crate::write::Writes(writes));
            let (held, built) = s.take_listing();
            put(&mut s, held.expect("put back after each step"));
            let mut kept = of(&mut s);
            // A write the session took in keeps the listing; a refusal
            // moves nothing, so it says nothing.
            if s.last_write().is_some_and(|w| w.from == generation) {
                assert!(kept.built() <= built, "step {step}: built again");
                kept_through += 1;
            }
            let mut whole = build(&mut s, kept.key.clone(), 0);
            assert_eq!(
                format!("{:?}", kept.rows()),
                format!("{:?}", whole.rows()),
                "step {step}: the rows"
            );
            for sort in sorts {
                assert_eq!(kept.order(sort), whole.order(sort), "step {step}: {sort:?}");
            }
            for t in ["item 1", "mech", "\n", "f0", "nothing like it"] {
                assert_eq!(kept.matching(t), whole.matching(t), "step {step}: {t:?}");
            }
            put(&mut s, kept);
        }
        assert!(
            kept_through > 10,
            "kept through {kept_through} of 60 writes"
        );
    }

    #[test]
    fn rows_sort_by_compliance_worst_first() {
        use crate::compliance::Status;
        let row = |id: &str, c: Vec<Status>| Row {
            id: crate::id::Id::parse(id, "item").unwrap(),
            number: id.into(),
            name: None,
            class: None,
            unit: "each".into(),
            make_buy: None,
            state: "in_work".into(),
            label: None,
            errors: 0,
            warnings: 0,
            sources: vec![],
            compliance: c,
            cost: None,
            unit_cost: None,
            hay: String::new(),
        };
        let mut l = Listing {
            key: (0, String::new()),
            built: 0,
            rows: vec![
                row("0000000000001", vec![Status::Compliant, Status::Unknown]),
                row(
                    "0000000000002",
                    vec![Status::NotCompliant, Status::Compliant],
                ),
                row(
                    "0000000000003",
                    vec![Status::Compliant, Status::NotCompliant],
                ),
                row("0000000000004", vec![Status::Unknown, Status::Compliant]),
            ],
            orders: BTreeMap::new(),
            text: None,
        };
        let order: Vec<u32> = l.order(Sort::Compliance).to_vec();
        assert_eq!(order, [1, 3, 2, 0]);
        assert_eq!(Sort::parse("compliance"), Some(Sort::Compliance));
    }
}
