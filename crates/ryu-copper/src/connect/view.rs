//! Every island of a copper, kept between edits (ryueda 21.C, #1127 and
//! #1129): built once, then after each edit only the islands holding a
//! key the edit changed ([`Copper::take_changed`]), before or after, are
//! built again. An island holding none of them has the very nodes, items,
//! holes and claims it had: nodes and edges leave the graph only with a
//! changed key's, and join it only through one. `tests/connect_props.rs`
//! holds the view equal to [`Copper::islands`] after seeded edits.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::Hash;
use std::sync::Arc;

use super::{Copper, Island, IslandId, Node};

#[derive(Clone, Debug)]
pub struct IslandView<K: Ord + Hash> {
    by: BTreeMap<IslandId<K>, Arc<Island<K>>>,
    /// Each island's items and holes, to its ID (an item cut in pieces
    /// may lie on several).
    member: HashMap<K, BTreeSet<IslandId<K>>>,
}

/// What [`IslandView::apply`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moves<K: Ord> {
    /// Every island gone or built again.
    pub redone: BTreeSet<IslandId<K>>,
    /// Every item and hole with a piece that is on an island of another ID
    /// or other claims than before, or that came or went (#2930): an item
    /// cut in pieces is here whichever of them moved.
    pub moved: BTreeSet<K>,
}

/// What of two sorted lists is in one of them only.
fn apart<'a, T: Ord>(a: &'a [T], b: &'a [T], mut f: impl FnMut(&'a T)) {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        match a[i].cmp(&b[j]) {
            Equal => (i, j) = (i + 1, j + 1),
            Less => {
                f(&a[i]);
                i += 1;
            }
            Greater => {
                f(&b[j]);
                j += 1;
            }
        }
    }
    a[i..].iter().chain(&b[j..]).for_each(f);
}

impl<K: Ord + Hash + Clone + Send + Sync> IslandView<K> {
    /// Every island of `copper`.
    pub fn new(copper: &Copper<K>) -> IslandView<K> {
        let mut v = IslandView {
            by: BTreeMap::new(),
            member: HashMap::new(),
        };
        for i in copper.islands() {
            v.put(i);
        }
        v
    }

    fn put(&mut self, i: Island<K>) {
        for m in i.items.iter().chain(&i.holes) {
            self.member
                .entry(m.clone())
                .or_default()
                .insert(i.id.clone());
        }
        self.by.insert(i.id.clone(), Arc::new(i));
    }

    fn take(&mut self, id: &IslandId<K>) -> Option<Arc<Island<K>>> {
        let i = self.by.remove(id)?;
        for m in i.items.iter().chain(&i.holes) {
            if let Some(ids) = self.member.get_mut(m) {
                ids.remove(id);
                if ids.is_empty() {
                    self.member.remove(m);
                }
            }
        }
        Some(i)
    }

    /// Carried to `copper` after edits that changed `changed`: the IDs of
    /// every island gone or built again, so a cache keyed by island drops
    /// them, and the items and holes now on another island.
    pub fn apply(&mut self, copper: &Copper<K>, changed: &BTreeSet<K>) -> Moves<K> {
        // The islands taken out, as they were.
        let mut old: Vec<Arc<Island<K>>> = Vec::new();
        let mut redone: BTreeSet<IslandId<K>> = BTreeSet::new();
        // Islands holding a changed key go; their keys and the changed
        // ones seed the islands built again (a split's parts hold no
        // changed key).
        let mut seeds: Vec<K> = changed.iter().cloned().collect();
        let gone: BTreeSet<IslandId<K>> = changed
            .iter()
            .filter_map(|k| self.member.get(k))
            .flatten()
            .cloned()
            .collect();
        for id in gone {
            if let Some(i) = self.take(&id) {
                seeds.extend(i.items.iter().chain(&i.holes).cloned());
                old.push(i);
            }
            redone.insert(id);
        }
        // Nodes of islands built in this apply: each island is built once.
        let mut built: std::collections::HashSet<Node<K>> = std::collections::HashSet::new();
        // Islands built in this apply, by ID.
        let mut fresh: BTreeSet<IslandId<K>> = BTreeSet::new();
        for k in seeds {
            let nodes = (0..copper.pieces(&k).max(1))
                .map(|i| Node::Piece(k.clone(), i))
                .chain(std::iter::once(Node::Hole(k.clone())));
            for node in nodes {
                if built.contains(&node) {
                    continue;
                }
                let Some(i) = copper.island(&node) else {
                    continue;
                };
                built.extend(i.pieces.iter().map(|(k, p)| Node::Piece(k.clone(), *p)));
                built.extend(i.holes.iter().map(|h| Node::Hole(h.clone())));
                if self.by.get(&i.id).is_some_and(|x| **x == i) {
                    continue;
                }
                // Islands it merged: what they held is in it now.
                let merged: BTreeSet<IslandId<K>> = i
                    .items
                    .iter()
                    .chain(&i.holes)
                    .filter_map(|m| self.member.get(m))
                    .flatten()
                    // An item cut in pieces may share this island's items
                    // with one built already in this apply: that one stays.
                    .filter(|id| !fresh.contains(*id))
                    // Only one sharing a node: a cut item's other pieces
                    // may lie on islands this one never touched.
                    .filter(|id| {
                        self.by.get(*id).is_some_and(|o| {
                            o.pieces.iter().any(|p| i.pieces.binary_search(p).is_ok())
                                || o.holes.iter().any(|h| i.holes.binary_search(h).is_ok())
                        })
                    })
                    .cloned()
                    .collect();
                for id in merged {
                    old.extend(self.take(&id));
                    redone.insert(id);
                }
                old.extend(self.take(&i.id));
                redone.insert(i.id.clone());
                fresh.insert(i.id.clone());
                self.put(i);
            }
        }
        let moved = self.moved(&old, &fresh);
        Moves { redone, moved }
    }

    /// The items and holes whose island's ID or claims differ between the
    /// islands taken out and those built, piece by piece.
    fn moved(&self, old: &[Arc<Island<K>>], fresh: &BTreeSet<IslandId<K>>) -> BTreeSet<K> {
        let mut moved: BTreeSet<K> = BTreeSet::new();
        let was: BTreeMap<&IslandId<K>, &Arc<Island<K>>> = old.iter().map(|i| (&i.id, i)).collect();
        let whole = |i: &Island<K>, moved: &mut BTreeSet<K>| {
            moved.extend(i.items.iter().chain(&i.holes).cloned());
        };
        for (id, o) in &was {
            match self.by.get(*id) {
                // The same island with more or less on it.
                Some(n) if n.claims == o.claims => {
                    apart(&o.pieces, &n.pieces, |p| {
                        moved.insert(p.0.clone());
                    });
                    apart(&o.holes, &n.holes, |h| {
                        moved.insert(h.clone());
                    });
                }
                Some(n) => {
                    whole(o, &mut moved);
                    whole(n, &mut moved);
                }
                None => whole(o, &mut moved),
            }
        }
        for id in fresh.iter().filter(|id| !was.contains_key(id)) {
            if let Some(n) = self.by.get(id) {
                whole(n, &mut moved);
            }
        }
        moved
    }

    /// The island with this ID.
    pub fn get(&self, id: &IslandId<K>) -> Option<&Arc<Island<K>>> {
        self.by.get(id)
    }

    /// The islands holding an item or hole.
    pub fn of(&self, key: &K) -> impl Iterator<Item = &Arc<Island<K>>> {
        self.member
            .get(key)
            .into_iter()
            .flatten()
            .filter_map(|id| self.by.get(id))
    }

    /// Every island, by ID.
    pub fn iter(&self) -> impl Iterator<Item = &Arc<Island<K>>> {
        self.by.values()
    }

    pub fn len(&self) -> usize {
        self.by.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }
}
