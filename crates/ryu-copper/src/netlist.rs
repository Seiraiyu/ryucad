//! The netlist compare: the copper's islands against a netlist's points.
//!
//! Each point is placed (`Copper::place`). A net whose points lie on two
//! islands or more is open; an island holding points of two nets or more
//! is a short, with where it is when the source claims nets (touching
//! items whose claims differ, and plated holes joining such items); an
//! island whose points all carry one net while an item on it claims
//! another is a mismatch: the source's own data contradicts its copper. A
//! point no island holds, or that the bounds can't place, is off copper.
//! Findings are typed; the products give them codes and severities.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;

use rayon::prelude::*;
use ryu_board::geom::Point;

use crate::connect::{Copper, IslandId, IslandView, Node, Placement};
use crate::layout::NetPoint;

/// A net on two islands or more.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Open<K> {
    pub net: String,
    /// Each island with the net's points on it, sorted.
    pub islands: Vec<(IslandId<K>, Vec<K>)>,
}

/// An island holding points of two nets or more.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Short<K> {
    pub island: IslandId<K>,
    /// Each net with its points on the island, sorted.
    pub nets: Vec<(String, Vec<K>)>,
    /// Touching items of the island whose claimed nets differ, the lesser
    /// key first, sorted.
    pub contacts: Vec<(K, K)>,
    /// Plated holes of the island joining items whose claims differ.
    pub holes: Vec<K>,
}

/// A point no island holds, or that the bounds can't place.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct OffCopper<K> {
    pub key: K,
    pub net: String,
    pub at: Point,
    /// Whether the bounds left it open rather than no copper holding it.
    pub uncertain: bool,
}

/// Items claiming a net other than the one their island's points agree on.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Mismatch<K> {
    pub island: IslandId<K>,
    /// The net the island's points carry.
    pub net: String,
    /// Each item with the net it claims, sorted.
    pub items: Vec<(K, String)>,
}

/// What the compare found.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Report<K> {
    /// False when there were no points: nothing is judged.
    pub judged: bool,
    /// By net.
    pub opens: Vec<Open<K>>,
    /// By island.
    pub shorts: Vec<Short<K>>,
    /// By key.
    pub off_copper: Vec<OffCopper<K>>,
    /// By island.
    pub mismatches: Vec<Mismatch<K>>,
}

fn sorted<K: Ord + Clone>(keys: &[K]) -> Vec<K> {
    let mut v = keys.to_vec();
    v.sort();
    v
}

/// Where each point lands, in parallel, in the points' order.
pub fn placements<K: Ord + Hash + Clone + Send + Sync>(
    copper: &Copper<K>,
    points: &[NetPoint<K>],
) -> Vec<Placement<K>> {
    points
        .par_iter()
        .map(|p| copper.place(p.at, p.side))
        .collect()
}

/// Compares the copper with a netlist's points, placed in parallel.
pub fn compare<K: Ord + Hash + Clone + Send + Sync>(
    copper: &Copper<K>,
    points: &[NetPoint<K>],
) -> Report<K> {
    compare_placed(copper, points, &placements(copper, points))
}

/// [`compare`], the points already placed (`placed[i]` is `points[i]`'s).
/// Built whole: [`Compare`] is held equal to it.
pub fn compare_placed<K: Ord + Hash + Clone + Send + Sync>(
    copper: &Copper<K>,
    points: &[NetPoint<K>],
    placed: &[Placement<K>],
) -> Report<K> {
    let (mut r, nets, islands) = group(points, placed);
    // Islands joined inside parts (points sharing a `joined` key and a
    // net, ryueda 22.C): one for opens, the least island standing for them.
    let mut parent: BTreeMap<IslandId<K>, IslandId<K>> = BTreeMap::new();
    let mut first_of: BTreeMap<&str, (IslandId<K>, &str)> = BTreeMap::new();
    let mut group_nets: BTreeMap<&str, BTreeMap<&str, Vec<K>>> = BTreeMap::new();
    for (p, at) in points.iter().zip(placed.iter()) {
        let (Some(j), Placement::On(id)) = (p.joined.as_deref(), at) else {
            continue;
        };
        group_nets
            .entry(j)
            .or_default()
            .entry(p.net.as_str())
            .or_default()
            .push(p.key.clone());
        match first_of.get(j) {
            None => {
                first_of.insert(j, (id.clone(), p.net.as_str()));
            }
            Some((other, net)) if *net == p.net.as_str() => {
                let (a, b) = (root(&mut parent, other), root(&mut parent, id));
                if a != b {
                    let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                    parent.insert(hi, lo);
                }
            }
            Some(_) => {}
        }
    }
    for (net, on) in &nets {
        let mut sets: BTreeMap<IslandId<K>, Vec<K>> = BTreeMap::new();
        for (id, keys) in on {
            sets.entry(root(&mut parent, id))
                .or_default()
                .extend(keys.iter().cloned());
        }
        if sets.len() >= 2 {
            r.opens.push(Open {
                net: net.to_string(),
                islands: sets.into_iter().map(|(id, k)| (id, sorted(&k))).collect(),
            });
        }
    }
    for (id, by) in &islands {
        let by: BTreeMap<String, Vec<K>> =
            by.iter().map(|(n, k)| (n.to_string(), sorted(k))).collect();
        let Some(island) = copper.island(&Node::Piece(id.0.clone(), id.1)) else {
            continue;
        };
        let k = judge(copper, id, &by, &island);
        r.shorts.extend(k.short);
        r.mismatches.extend(k.mismatch);
    }
    // Two nets on one jumper group: a short inside the part.
    for (j, by) in &group_nets {
        if by.len() >= 2 {
            r.shorts.push(Short {
                island: first_of[j].0.clone(),
                nets: by.iter().map(|(n, k)| (n.to_string(), sorted(k))).collect(),
                contacts: Vec::new(),
                holes: Vec::new(),
            });
        }
    }
    r
}

/// The island standing for `x`'s joined set, the path to it shortened.
fn root<K: Ord + Clone>(
    parent: &mut BTreeMap<IslandId<K>, IslandId<K>>,
    x: &IslandId<K>,
) -> IslandId<K> {
    let mut r = x.clone();
    while let Some(n) = parent.get(&r).filter(|n| **n != r).cloned() {
        r = n;
    }
    if r != *x {
        parent.insert(x.clone(), r.clone());
    }
    r
}

/// What the compare found of one island holding points (ryueda 21.C).
#[derive(Clone, Debug)]
struct Kept<K> {
    short: Option<Short<K>>,
    mismatch: Option<Mismatch<K>>,
}

/// A point as the compare last saw it.
#[derive(Clone, Debug)]
struct Seen<K> {
    net: String,
    at: Point,
    placed: Placement<K>,
    /// The apply that last saw it.
    round: u64,
}

/// The netlist compare kept between edits (ryueda 21.C, #1129): the
/// points grouped by island and by net, each island's findings and each
/// net's open. An apply regroups only the points whose net, place or
/// landing changed, and judges again only the islands those touch and
/// those the edit redid ([`IslandView::apply`]'s). [`Compare::apply`]
/// equals [`compare_placed`] of the same copper and points
/// (`tests/connect_props.rs`).
#[derive(Clone, Debug)]
pub struct Compare<K: Ord> {
    points: HashMap<K, Seen<K>>,
    round: u64,
    by_island: BTreeMap<IslandId<K>, BTreeMap<String, Vec<K>>>,
    by_net: BTreeMap<String, BTreeMap<IslandId<K>, Vec<K>>>,
    off: BTreeMap<K, OffCopper<K>>,
    kept: BTreeMap<IslandId<K>, Kept<K>>,
    opens: BTreeMap<String, Open<K>>,
}

impl<K: Ord> Default for Compare<K> {
    fn default() -> Compare<K> {
        Compare {
            points: HashMap::new(),
            round: 0,
            by_island: BTreeMap::new(),
            by_net: BTreeMap::new(),
            off: BTreeMap::new(),
            kept: BTreeMap::new(),
            opens: BTreeMap::new(),
        }
    }
}

fn insert_sorted<K: Ord + Clone>(v: &mut Vec<K>, k: &K) {
    let i = v.partition_point(|x| x < k);
    v.insert(i, k.clone());
}

fn remove_one<K: Ord>(v: &mut Vec<K>, k: &K) {
    if let Ok(i) = v.binary_search(k) {
        v.remove(i);
    }
}

impl<K: Ord + Hash + Clone + Send + Sync> Compare<K> {
    /// The compare of the copper `view` shows and `points` (`placed[i]`
    /// is `points[i]`'s), `redone` holding every island the edit since
    /// the last apply changed (a fresh `Compare` judges every island).
    pub fn apply(
        &mut self,
        view: &IslandView<K>,
        copper: &Copper<K>,
        points: &[NetPoint<K>],
        placed: &[Placement<K>],
        redone: &BTreeSet<IslandId<K>>,
    ) -> Report<K> {
        self.round += 1;
        let round = self.round;
        let mut islands: BTreeSet<IslandId<K>> = redone.clone();
        let mut nets: BTreeSet<String> = BTreeSet::new();
        // Points joined inside a part (ryueda 22.C) join islands across
        // the board for opens: such a board is compared whole.
        if points.iter().any(|p| p.joined.is_some()) {
            *self = Compare::default();
            return compare_placed(copper, points, placed);
        }
        for (p, at) in points.iter().zip(placed) {
            match self.points.get_mut(&p.key) {
                // A key twice: what is kept by key can't hold it.
                Some(e) if e.round == round => {
                    *self = Compare::default();
                    return compare_placed(copper, points, placed);
                }
                Some(e) if e.net == p.net && e.at == p.at && e.placed == *at => {
                    e.round = round;
                }
                _ => {
                    if let Some(old) = self.points.remove(&p.key) {
                        self.unplace(&p.key, &old, &mut islands, &mut nets);
                    }
                    let e = Seen {
                        net: p.net.clone(),
                        at: p.at,
                        placed: at.clone(),
                        round,
                    };
                    self.place(&p.key, &e, &mut islands, &mut nets);
                    self.points.insert(p.key.clone(), e);
                }
            }
        }
        let gone: Vec<K> = self
            .points
            .iter()
            .filter(|(_, e)| e.round != round)
            .map(|(k, _)| k.clone())
            .collect();
        for k in gone {
            if let Some(old) = self.points.remove(&k) {
                self.unplace(&k, &old, &mut islands, &mut nets);
            }
        }
        for id in islands {
            let judged = self.by_island.get(&id).and_then(|by| {
                let island = view.get(&id)?;
                Some(judge(copper, &id, by, island))
            });
            match judged {
                Some(k) => self.kept.insert(id, k),
                None => self.kept.remove(&id),
            };
        }
        for net in nets {
            match self.by_net.get(&net) {
                Some(on) if on.len() >= 2 => {
                    let o = Open {
                        net: net.clone(),
                        islands: on.iter().map(|(id, k)| (id.clone(), k.clone())).collect(),
                    };
                    self.opens.insert(net, o);
                }
                _ => {
                    self.opens.remove(&net);
                }
            }
        }
        Report {
            judged: !points.is_empty(),
            opens: self.opens.values().cloned().collect(),
            shorts: self.kept.values().filter_map(|k| k.short.clone()).collect(),
            off_copper: self.off.values().cloned().collect(),
            mismatches: self
                .kept
                .values()
                .filter_map(|k| k.mismatch.clone())
                .collect(),
        }
    }

    fn place(
        &mut self,
        key: &K,
        e: &Seen<K>,
        islands: &mut BTreeSet<IslandId<K>>,
        nets: &mut BTreeSet<String>,
    ) {
        let uncertain = match &e.placed {
            Placement::On(id) => {
                insert_sorted(
                    self.by_island
                        .entry(id.clone())
                        .or_default()
                        .entry(e.net.clone())
                        .or_default(),
                    key,
                );
                insert_sorted(
                    self.by_net
                        .entry(e.net.clone())
                        .or_default()
                        .entry(id.clone())
                        .or_default(),
                    key,
                );
                islands.insert(id.clone());
                nets.insert(e.net.clone());
                return;
            }
            Placement::Off => false,
            Placement::Uncertain => true,
        };
        self.off.insert(
            key.clone(),
            OffCopper {
                key: key.clone(),
                net: e.net.clone(),
                at: e.at,
                uncertain,
            },
        );
    }

    fn unplace(
        &mut self,
        key: &K,
        e: &Seen<K>,
        islands: &mut BTreeSet<IslandId<K>>,
        nets: &mut BTreeSet<String>,
    ) {
        let Placement::On(id) = &e.placed else {
            self.off.remove(key);
            return;
        };
        if let Some(by) = self.by_island.get_mut(id) {
            if let Some(v) = by.get_mut(&e.net) {
                remove_one(v, key);
                if v.is_empty() {
                    by.remove(&e.net);
                }
            }
            if by.is_empty() {
                self.by_island.remove(id);
            }
        }
        if let Some(on) = self.by_net.get_mut(&e.net) {
            if let Some(v) = on.get_mut(id) {
                remove_one(v, key);
                if v.is_empty() {
                    on.remove(id);
                }
            }
            if on.is_empty() {
                self.by_net.remove(&e.net);
            }
        }
        islands.insert(id.clone());
        nets.insert(e.net.clone());
    }

    /// The nets of the points on an island, as the last apply grouped
    /// them; `None` for an island no point landed on.
    pub fn nets(&self, id: &IslandId<K>) -> Option<impl Iterator<Item = &String>> {
        self.by_island.get(id).map(|by| by.keys())
    }
}

/// The points grouped: the report with its off-copper points, each net's
/// islands with its points, and each island's nets with theirs.
#[allow(clippy::type_complexity)]
fn group<'a, K: Ord + Hash + Clone + Send + Sync>(
    points: &'a [NetPoint<K>],
    placed: &[Placement<K>],
) -> (
    Report<K>,
    BTreeMap<&'a str, BTreeMap<IslandId<K>, Vec<K>>>,
    BTreeMap<IslandId<K>, BTreeMap<&'a str, Vec<K>>>,
) {
    let mut r = Report {
        judged: !points.is_empty(),
        opens: Vec::new(),
        shorts: Vec::new(),
        off_copper: Vec::new(),
        mismatches: Vec::new(),
    };
    let mut nets: BTreeMap<&str, BTreeMap<IslandId<K>, Vec<K>>> = BTreeMap::new();
    let mut islands: BTreeMap<IslandId<K>, BTreeMap<&str, Vec<K>>> = BTreeMap::new();
    for (p, at) in points.iter().zip(placed.iter().cloned()) {
        let uncertain = match at {
            Placement::On(id) => {
                nets.entry(p.net.as_str())
                    .or_default()
                    .entry(id.clone())
                    .or_default()
                    .push(p.key.clone());
                islands
                    .entry(id)
                    .or_default()
                    .entry(p.net.as_str())
                    .or_default()
                    .push(p.key.clone());
                continue;
            }
            Placement::Off => false,
            Placement::Uncertain => true,
        };
        r.off_copper.push(OffCopper {
            key: p.key.clone(),
            net: p.net.clone(),
            at: p.at,
            uncertain,
        });
    }
    r.off_copper.sort_by(|a, b| a.key.cmp(&b.key));
    (r, nets, islands)
}

/// One island with points judged: a short with two nets or more, else a
/// mismatch where its items claim another net than its points carry.
fn judge<K: Ord + Hash + Clone + Send + Sync>(
    copper: &Copper<K>,
    id: &IslandId<K>,
    by: &BTreeMap<String, Vec<K>>,
    island: &crate::connect::Island<K>,
) -> Kept<K> {
    let mut short = None;
    let mut mismatch = None;
    if by.len() >= 2 {
        let (contacts, holes) = conflicts(copper, &island.pieces, &island.holes);
        short = Some(Short {
            island: id.clone(),
            nets: by.iter().map(|(n, k)| (n.clone(), k.clone())).collect(),
            contacts,
            holes,
        });
    } else if let Some((net, _)) = by.iter().next() {
        let items: Vec<(K, String)> = island
            .items
            .iter()
            .filter_map(|k| {
                let claim = copper.item(k)?.net.as_ref()?;
                (claim != net).then(|| (k.clone(), claim.clone()))
            })
            .collect();
        if !items.is_empty() {
            mismatch = Some(Mismatch {
                island: id.clone(),
                net: net.clone(),
                items,
            });
        }
    }
    Kept { short, mismatch }
}

/// Where a short is: touching items whose claimed nets differ, and plated
/// holes joining items whose claims differ.
fn conflicts<K: Ord + Hash + Clone + Send + Sync>(
    copper: &Copper<K>,
    pieces: &[(K, u32)],
    holes: &[K],
) -> (Vec<(K, K)>, Vec<K>) {
    let claim = |k: &K| copper.item(k).and_then(|it| it.net.clone());
    let mut pairs = BTreeSet::new();
    for (k, i) in pieces {
        let Some(a) = claim(k) else {
            continue;
        };
        for n in copper.contacts(&Node::Piece(k.clone(), *i)) {
            if let Node::Piece(j, _) = n
                && j > *k
                && let Some(b) = claim(&j)
                && a != b
            {
                pairs.insert((k.clone(), j));
            }
        }
    }
    let holes = holes
        .iter()
        .filter(|h| {
            let claims: BTreeSet<String> = copper
                .contacts(&Node::Hole((*h).clone()))
                .iter()
                .filter_map(|n| match n {
                    Node::Piece(k, _) => claim(k),
                    Node::Hole(_) => None,
                })
                .collect();
            claims.len() >= 2
        })
        .cloned()
        .collect();
    (pairs.into_iter().collect(), holes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::connect::fixtures::*;
    use crate::layout::{Layout, PointSide};
    use crate::measure::BodyOptions;

    fn point(key: &'static str, net: &str, at: Point) -> NetPoint<&'static str> {
        NetPoint {
            net: net.into(),
            at,
            side: Some(PointSide::Top),
            key,
            joined: None,
        }
    }

    /// Two traces 5 mm apart, one point on each, of nets `a` and `b`.
    fn two_apart(a: &str, b: &str) -> (Layout<&'static str>, Copper<&'static str>) {
        let mut l = board(1);
        l.items
            .insert("x", trace(0, p(0, 0), p(1_000_000, 0), 100_000, None));
        l.items.insert(
            "y",
            trace(0, p(0, 5_000_000), p(1_000_000, 5_000_000), 100_000, None),
        );
        l.points = vec![point("px", a, p(0, 0)), point("py", b, p(0, 5_000_000))];
        let c = Copper::new(&l, BodyOptions::default());
        (l, c)
    }

    #[test]
    fn points_joined_inside_a_part_are_one_island_for_opens() {
        let (mut l, c) = two_apart("A", "A");
        assert_eq!(compare(&c, &l.points).opens.len(), 1);
        for pt in &mut l.points {
            pt.joined = Some("U1#0".into());
        }
        let r = compare(&c, &l.points);
        assert!(r.opens.is_empty(), "{:?}", r.opens);
        assert!(r.shorts.is_empty(), "{:?}", r.shorts);
        // Another part's group doesn't join them.
        l.points[1].joined = Some("U2#0".into());
        assert_eq!(compare(&c, &l.points).opens.len(), 1);
        // Two nets on one jumper group: a short inside the part.
        let (mut l, c) = two_apart("A", "B");
        for pt in &mut l.points {
            pt.joined = Some("U1#0".into());
        }
        let r = compare(&c, &l.points);
        assert_eq!(r.shorts.len(), 1, "{:?}", r.shorts);
        let nets: Vec<&str> = r.shorts[0].nets.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nets, ["A", "B"]);
        assert!(r.shorts[0].contacts.is_empty());
    }

    /// The carried compare (ryueda 21.C) of points joined inside a part is
    /// the whole one, and so is the next apply after they part.
    #[test]
    fn the_carried_compare_of_joined_points_is_the_whole_one() {
        let (mut l, c) = two_apart("A", "A");
        let view = IslandView::new(&c);
        let mut carried = Compare::default();
        let placed = placements(&c, &l.points);
        let all: BTreeSet<IslandId<&str>> = view.iter().map(|i| i.id.clone()).collect();
        assert_eq!(
            carried.apply(&view, &c, &l.points, &placed, &all),
            compare_placed(&c, &l.points, &placed)
        );
        for pt in &mut l.points {
            pt.joined = Some("U1#0".into());
        }
        let none = BTreeSet::new();
        let r = carried.apply(&view, &c, &l.points, &placed, &none);
        assert_eq!(r, compare_placed(&c, &l.points, &placed));
        assert!(r.opens.is_empty(), "{:?}", r.opens);
        for pt in &mut l.points {
            pt.joined = None;
        }
        let r = carried.apply(&view, &c, &l.points, &placed, &none);
        assert_eq!(r, compare_placed(&c, &l.points, &placed));
        assert_eq!(r.opens.len(), 1, "{:?}", r.opens);
    }

    /// a and b touch end to end, claiming different nets; c and d too,
    /// apart from them; the points open GND, short it with SIG, and leave
    /// one off copper.
    fn shorted_and_open() -> (Layout<&'static str>, Copper<&'static str>) {
        let mut l = board(1);
        // a and b touch end to end, claiming different nets; c and d too,
        // apart from them.
        let at = |x: i64, y: i64| p(x, y);
        l.items.insert(
            "a",
            trace(0, at(0, 0), at(1_000_000, 0), 100_000, Some("GND")),
        );
        l.items.insert(
            "b",
            trace(0, at(1_000_000, 0), at(2_000_000, 0), 100_000, Some("SIG")),
        );
        let y = 5_000_000;
        l.items.insert(
            "c",
            trace(0, at(0, y), at(1_000_000, y), 100_000, Some("GND")),
        );
        l.items.insert(
            "d",
            trace(0, at(1_000_000, y), at(2_000_000, y), 100_000, Some("VCC")),
        );
        l.points = vec![
            point("p1", "GND", at(0, 0)),
            point("p2", "SIG", at(2_000_000, 0)),
            point("p3", "GND", at(0, y)),
            point("p4", "SIG", at(9_000_000, 9_000_000)),
        ];
        let c = Copper::new(&l, BodyOptions::default());
        (l, c)
    }

    #[test]
    fn opens_shorts_strays_and_claims() {
        let (l, c) = shorted_and_open();
        let at = |x: i64, y: i64| p(x, y);
        let r = compare(&c, &l.points);
        assert!(r.judged);
        assert_eq!(
            r.opens,
            vec![Open {
                net: "GND".into(),
                islands: vec![(("a", 0), vec!["p1"]), (("c", 0), vec!["p3"])],
            }]
        );
        assert_eq!(
            r.shorts,
            vec![Short {
                island: ("a", 0),
                nets: vec![("GND".into(), vec!["p1"]), ("SIG".into(), vec!["p2"])],
                contacts: vec![("a", "b")],
                holes: vec![],
            }]
        );
        assert_eq!(
            r.off_copper,
            vec![OffCopper {
                key: "p4",
                net: "SIG".into(),
                at: at(9_000_000, 9_000_000),
                uncertain: false,
            }]
        );
        assert_eq!(
            r.mismatches,
            vec![Mismatch {
                island: ("c", 0),
                net: "GND".into(),
                items: vec![("d", "VCC".into())],
            }]
        );
        // No netlist: nothing judged.
        let none = compare(&c, &[]);
        assert!(!none.judged);
        assert!(none.opens.is_empty() && none.shorts.is_empty() && none.mismatches.is_empty());
    }

    #[test]
    fn placed_apart_the_compare_is_the_same() {
        let (l, c) = shorted_and_open();
        let placed = placements(&c, &l.points);
        assert_eq!(placed.len(), l.points.len());
        assert_eq!(
            compare_placed(&c, &l.points, &placed),
            compare(&c, &l.points)
        );
    }
}
