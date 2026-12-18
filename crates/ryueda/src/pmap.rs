//! An ordered map shared in chunks (ryueda 21.B, #1126): a clone copies
//! a pointer per chunk, and a write copies only the chunk it lands in.
//! A project carried by a write ([`crate::project::Project::with_writes`])
//! shares every unchanged board file this way, where a `BTreeMap` of the
//! scale board's 39,724 tracks was copied whole.
//!
//! The chunks are disjoint and ascending, so iteration is in key order
//! and two maps with the same entries are equal (and print the same)
//! however their chunks fell.

use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::sync::Arc;

/// Entries a chunk holds before it splits in two.
const CHUNK: usize = 512;

#[derive(Clone)]
pub struct PMap<K, V> {
    /// Non-empty, each key below every key of the next.
    chunks: Vec<Arc<BTreeMap<K, V>>>,
    len: usize,
}

impl<K, V> Default for PMap<K, V> {
    fn default() -> Self {
        PMap {
            chunks: Vec::new(),
            len: 0,
        }
    }
}

impl<K: Ord + Clone, V: Clone> PMap<K, V> {
    pub fn new() -> Self {
        PMap::default()
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The chunk `k` belongs in: the last whose first key is at most `k`,
    /// else the first.
    fn chunk_for<Q>(&self, k: &Q) -> usize
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let after = self.chunks.partition_point(|c| {
            c.first_key_value()
                .is_some_and(|(first, _)| first.borrow() <= k)
        });
        after.saturating_sub(1)
    }

    pub fn get<Q>(&self, k: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.chunks.get(self.chunk_for(k))?.get(k)
    }

    pub fn contains_key<Q>(&self, k: &Q) -> bool
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        self.get(k).is_some()
    }

    /// Puts `v` at `k`, giving back what was there: one chunk copied when
    /// another map shares it.
    pub fn insert(&mut self, k: K, v: V) -> Option<V> {
        if self.chunks.is_empty() {
            self.chunks.push(Arc::new(BTreeMap::from([(k, v)])));
            self.len = 1;
            return None;
        }
        let i = self.chunk_for(&k);
        let c = Arc::make_mut(&mut self.chunks[i]);
        let old = c.insert(k, v);
        if old.is_none() {
            self.len += 1;
        }
        if c.len() > 2 * CHUNK {
            let mid = c.keys().nth(CHUNK).cloned().expect("a full chunk");
            let right = c.split_off(&mid);
            self.chunks.insert(i + 1, Arc::new(right));
        }
        old
    }

    /// Takes `k` out: its chunk copied only when it holds `k`.
    pub fn remove<Q>(&mut self, k: &Q) -> Option<V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let i = self.chunk_for(k);
        if !self.chunks.get(i)?.contains_key(k) {
            return None;
        }
        let c = Arc::make_mut(&mut self.chunks[i]);
        let old = c.remove(k);
        if c.is_empty() {
            self.chunks.remove(i);
        }
        self.len -= 1;
        old
    }

    /// The entry at `k`, to change in place: its chunk copied when shared.
    pub fn get_mut<Q>(&mut self, k: &Q) -> Option<&mut V>
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let i = self.chunk_for(k);
        if !self.chunks.get(i)?.contains_key(k) {
            return None;
        }
        Arc::make_mut(&mut self.chunks[i]).get_mut(k)
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = (&K, &V)> + Clone + '_ {
        self.chunks.iter().flat_map(|c| c.iter())
    }

    pub fn keys(&self) -> impl DoubleEndedIterator<Item = &K> + Clone + '_ {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl DoubleEndedIterator<Item = &V> + Clone + '_ {
        self.iter().map(|(_, v)| v)
    }

    /// Every entry to change in place: every shared chunk copied.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&K, &mut V)> + '_ {
        self.chunks
            .iter_mut()
            .flat_map(|c| Arc::make_mut(c).iter_mut())
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> + '_ {
        self.iter_mut().map(|(_, v)| v)
    }

    pub fn first_key_value(&self) -> Option<(&K, &V)> {
        self.chunks.first()?.first_key_value()
    }

    pub fn last_key_value(&self) -> Option<(&K, &V)> {
        self.chunks.last()?.last_key_value()
    }

    /// The entries from `from` on, in key order.
    pub fn range_from<'a, Q>(&'a self, from: &'a Q) -> impl Iterator<Item = (&'a K, &'a V)> + 'a
    where
        K: Borrow<Q>,
        Q: Ord + ?Sized,
    {
        let i = self.chunk_for(from);
        self.chunks[i..]
            .iter()
            .flat_map(|c| c.iter())
            .skip_while(move |(k, _)| (*k).borrow() < from)
    }

    /// The keys whose entries differ between this map and `other`: in
    /// one only, or with different values; in key order.
    pub fn changed(&self, other: &PMap<K, V>) -> Vec<K>
    where
        V: PartialEq,
    {
        if self.ptr_eq(other) {
            return Vec::new();
        }
        let mut out = Vec::new();
        let (mut a, mut b) = (self.iter().peekable(), other.iter().peekable());
        loop {
            match (a.peek(), b.peek()) {
                (None, None) => break,
                (Some((ka, va)), Some((kb, vb))) if ka == kb => {
                    if va != vb {
                        out.push((*ka).clone());
                    }
                    a.next();
                    b.next();
                }
                (Some((ka, _)), Some((kb, _))) if ka < kb => {
                    out.push((*ka).clone());
                    a.next();
                }
                (Some((ka, _)), None) => {
                    out.push((*ka).clone());
                    a.next();
                }
                (_, Some((kb, _))) => {
                    out.push((*kb).clone());
                    b.next();
                }
            }
        }
        out
    }

    /// Every key whose entries may differ between this map and `other`,
    /// in key order, with its entry in each (ryueda 21.C, #1130): a chunk
    /// both maps share, met at the same key, is skipped whole, so two maps
    /// one written from the other cost in the chunks the writes copied.
    /// The entries given may still be equal: the caller compares them.
    #[allow(clippy::type_complexity)]
    pub fn pairs<'a>(
        &'a self,
        other: &'a PMap<K, V>,
    ) -> Vec<(&'a K, Option<&'a V>, Option<&'a V>)> {
        self.walk(other)
            .into_iter()
            .filter_map(|w| match w {
                Walk::Entry(k, a, b) => Some((k, a, b)),
                Walk::Shared(..) => None,
            })
            .collect()
    }

    /// This map and `other` side by side, in key order: each chunk both
    /// share, met at the same key, as one [`Walk::Shared`] (its index in
    /// each), and every entry of the rest with its entry in each.
    pub fn walk<'a>(&'a self, other: &'a PMap<K, V>) -> Vec<Walk<'a, K, V>> {
        type Cursor<'a, K, V> = std::iter::Peekable<std::collections::btree_map::Iter<'a, K, V>>;
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        let mut a: Option<Cursor<'a, K, V>> = None;
        let mut b: Option<Cursor<'a, K, V>> = None;
        loop {
            if a.as_mut().is_some_and(|x| x.peek().is_none()) {
                a = None;
            }
            if b.as_mut().is_some_and(|x| x.peek().is_none()) {
                b = None;
            }
            // Both at a chunk's start: a shared chunk holds the same keys
            // and values on both sides, and none of them anywhere else.
            if a.is_none()
                && b.is_none()
                && i < self.chunks.len()
                && j < other.chunks.len()
                && Arc::ptr_eq(&self.chunks[i], &other.chunks[j])
            {
                out.push(Walk::Shared(i, j));
                i += 1;
                j += 1;
                continue;
            }
            if a.is_none() && i < self.chunks.len() {
                a = Some(self.chunks[i].iter().peekable());
                i += 1;
                continue;
            }
            if b.is_none() && j < other.chunks.len() {
                b = Some(other.chunks[j].iter().peekable());
                j += 1;
                continue;
            }
            let pa = a.as_mut().and_then(|x| x.peek().copied());
            let pb = b.as_mut().and_then(|x| x.peek().copied());
            match (pa, pb) {
                (None, None) => break,
                (Some((k, v)), None) => {
                    out.push(Walk::Entry(k, Some(v), None));
                    a.as_mut().map(Iterator::next);
                }
                (None, Some((k, v))) => {
                    out.push(Walk::Entry(k, None, Some(v)));
                    b.as_mut().map(Iterator::next);
                }
                (Some((ka, va)), Some((kb, vb))) => match ka.cmp(kb) {
                    std::cmp::Ordering::Less => {
                        out.push(Walk::Entry(ka, Some(va), None));
                        a.as_mut().map(Iterator::next);
                    }
                    std::cmp::Ordering::Greater => {
                        out.push(Walk::Entry(kb, None, Some(vb)));
                        b.as_mut().map(Iterator::next);
                    }
                    std::cmp::Ordering::Equal => {
                        out.push(Walk::Entry(ka, Some(va), Some(vb)));
                        a.as_mut().map(Iterator::next);
                        b.as_mut().map(Iterator::next);
                    }
                },
            }
        }
        out
    }

    /// Its chunks, in key order: each a handle that compares by pointer.
    pub fn chunks(&self) -> impl ExactSizeIterator<Item = Chunk<K, V>> + '_ {
        self.chunks.iter().map(|c| Chunk(c.clone()))
    }

    /// Whether `other` shares every chunk with this map: true only for a
    /// clone neither has written to since (a cheap test, never needed for
    /// equality).
    pub fn ptr_eq(&self, other: &PMap<K, V>) -> bool {
        self.chunks.len() == other.chunks.len()
            && self
                .chunks
                .iter()
                .zip(&other.chunks)
                .all(|(a, b)| Arc::ptr_eq(a, b))
    }
}

/// A step of [`PMap::walk`].
pub enum Walk<'a, K, V> {
    /// A chunk both maps share: its index in the first and the second.
    Shared(usize, usize),
    /// A key of a chunk not shared, with its entry in each.
    Entry(&'a K, Option<&'a V>, Option<&'a V>),
}

/// One chunk of a [`PMap`], held: the same chunk in two maps is the same
/// pointer, and while it is held its address names no other.
pub struct Chunk<K, V>(Arc<BTreeMap<K, V>>);

impl<K, V> Clone for Chunk<K, V> {
    fn clone(&self) -> Self {
        Chunk(self.0.clone())
    }
}

impl<K, V> Chunk<K, V> {
    pub fn ptr_eq(&self, other: &Chunk<K, V>) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.0.values()
    }
}

impl<K, V> std::fmt::Debug for Chunk<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Chunk({} entries)", self.0.len())
    }
}

impl<K: Ord + Clone, V: Clone> From<BTreeMap<K, V>> for PMap<K, V> {
    fn from(m: BTreeMap<K, V>) -> Self {
        let len = m.len();
        let mut chunks = Vec::with_capacity(len / CHUNK + 1);
        let mut now = BTreeMap::new();
        for (k, v) in m {
            now.insert(k, v);
            if now.len() == CHUNK {
                chunks.push(Arc::new(std::mem::take(&mut now)));
            }
        }
        if !now.is_empty() {
            chunks.push(Arc::new(now));
        }
        PMap { chunks, len }
    }
}

impl<K: Ord + Clone, V: Clone> FromIterator<(K, V)> for PMap<K, V> {
    fn from_iter<I: IntoIterator<Item = (K, V)>>(it: I) -> Self {
        PMap::from(it.into_iter().collect::<BTreeMap<K, V>>())
    }
}

impl<'a, K: Ord + Clone, V: Clone> IntoIterator for &'a PMap<K, V> {
    type Item = (&'a K, &'a V);
    type IntoIter = Box<dyn DoubleEndedIterator<Item = (&'a K, &'a V)> + 'a>;
    fn into_iter(self) -> Self::IntoIter {
        Box::new(self.iter())
    }
}

impl<K: Ord + Clone, V: Clone> IntoIterator for PMap<K, V> {
    type Item = (K, V);
    type IntoIter = std::iter::FlatMap<
        std::vec::IntoIter<Arc<BTreeMap<K, V>>>,
        std::collections::btree_map::IntoIter<K, V>,
        fn(Arc<BTreeMap<K, V>>) -> std::collections::btree_map::IntoIter<K, V>,
    >;
    fn into_iter(self) -> Self::IntoIter {
        fn open<K: Clone, V: Clone>(
            c: Arc<BTreeMap<K, V>>,
        ) -> std::collections::btree_map::IntoIter<K, V> {
            Arc::try_unwrap(c)
                .unwrap_or_else(|c| (*c).clone())
                .into_iter()
        }
        self.chunks.into_iter().flat_map(open as fn(_) -> _)
    }
}

impl<K, Q, V> std::ops::Index<&Q> for PMap<K, V>
where
    K: Ord + Clone + Borrow<Q>,
    Q: Ord + ?Sized,
    V: Clone,
{
    type Output = V;
    fn index(&self, k: &Q) -> &V {
        self.get(k).expect("no entry for the key")
    }
}

impl<K: Ord + Clone, V: Clone + PartialEq> PartialEq for PMap<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && (self.ptr_eq(other) || self.iter().eq(other.iter()))
    }
}

impl<K: Ord + Clone, V: Clone + Eq> Eq for PMap<K, V> {}

impl<K: Ord + Clone + std::fmt::Debug, V: Clone + std::fmt::Debug> std::fmt::Debug for PMap<K, V> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A seeded walk of inserts and removes against a `BTreeMap`.
    #[test]
    fn a_pmap_holds_what_a_btreemap_holds() {
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut m: PMap<u32, u64> = PMap::new();
        let mut want: BTreeMap<u32, u64> = BTreeMap::new();
        let mut kept: Vec<(PMap<u32, u64>, BTreeMap<u32, u64>)> = Vec::new();
        for step in 0..20_000 {
            let k = (next() % 3_000) as u32;
            if next() % 3 == 0 {
                assert_eq!(m.remove(&k), want.remove(&k));
            } else {
                let v = next();
                assert_eq!(m.insert(k, v), want.insert(k, v));
            }
            if step % 2_000 == 0 {
                kept.push((m.clone(), want.clone()));
            }
            assert_eq!(m.len(), want.len());
        }
        assert!(m.iter().eq(want.iter()));
        assert!(m.iter().rev().eq(want.iter().rev()));
        for k in 0..3_000 {
            assert_eq!(m.get(&k), want.get(&k));
        }
        assert_eq!(m.first_key_value(), want.first_key_value());
        assert_eq!(m.last_key_value(), want.last_key_value());
        assert!(m.range_from(&1_500).eq(want.range(1_500..)));
        // Clones taken along the way are untouched by later writes.
        for (k, w) in &kept {
            assert!(k.iter().eq(w.iter()));
        }
        assert_eq!(PMap::from(want.clone()), m);
        assert_eq!(format!("{m:?}"), format!("{want:?}"));
        assert!(m.clone().into_iter().eq(want.clone().into_iter()));
        // What changed between two maps, both ways.
        let (old, w_old) = &kept[3];
        let mut moved: Vec<u32> = (0..3_000u32)
            .filter(|k| w_old.get(k) != want.get(k))
            .collect();
        moved.sort();
        assert_eq!(old.changed(&m), moved);
        assert_eq!(m.changed(old), moved);
        assert!(m.changed(&m.clone()).is_empty());
    }

    /// `pairs` names every key `changed` names, whatever the writes
    /// between the maps, and skips the chunks they share: two maps one
    /// write apart give one chunk's keys, not the map's (21.C).
    #[test]
    fn pairs_hold_every_change_and_skip_what_is_shared() {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let base: PMap<u32, u64> = (0..20_000u32).map(|i| (i * 2, u64::from(i))).collect();
        for round in 0..40 {
            let mut m = base.clone();
            let writes = 1 + round % 7;
            for _ in 0..writes {
                let k = (next() % 41_000) as u32;
                match next() % 3 {
                    0 => {
                        m.remove(&k);
                    }
                    1 => {
                        m.insert(k, next());
                    }
                    _ => {
                        // A write of the same value: copied, not changed.
                        if let Some(v) = base.get(&k) {
                            m.insert(k, *v);
                        }
                    }
                }
            }
            for (x, y) in [(&base, &m), (&m, &base)] {
                let got: Vec<u32> = x
                    .pairs(y)
                    .into_iter()
                    .filter(|(_, a, b)| a != b)
                    .map(|(k, _, _)| *k)
                    .collect();
                assert_eq!(got, x.changed(y), "round {round}");
                // Every key at most once, in order.
                let keys: Vec<u32> = x.pairs(y).into_iter().map(|(k, _, _)| *k).collect();
                assert!(keys.windows(2).all(|w| w[0] < w[1]), "round {round}");
                // At most the copied chunks' keys, each chunk under
                // 2 * CHUNK + 1 entries, with a split's neighbour.
                assert!(
                    keys.len() <= writes as usize * 2 * (2 * CHUNK + 1),
                    "round {round}: {}",
                    keys.len()
                );
            }
        }
        // A walk's shared chunks are the same chunk on both sides.
        let mut m = base.clone();
        m.insert(1, 7);
        let (x, y): (Vec<_>, Vec<_>) = (base.chunks().collect(), m.chunks().collect());
        let shared = base
            .walk(&m)
            .into_iter()
            .filter_map(|w| match w {
                Walk::Shared(i, j) => Some((i, j)),
                Walk::Entry(..) => None,
            })
            .inspect(|&(i, j)| assert!(x[i].ptr_eq(&y[j])))
            .count();
        assert_eq!(shared, x.len() - 1);
        assert!(base.pairs(&base.clone()).is_empty());
        let empty: PMap<u32, u64> = PMap::new();
        assert_eq!(empty.pairs(&base).len(), base.len());
        assert_eq!(base.pairs(&empty).len(), base.len());
    }

    #[test]
    fn a_write_copies_one_chunk() {
        let m: PMap<u32, u32> = (0..10_000).map(|i| (i, i)).collect();
        let mut n = m.clone();
        assert!(n.ptr_eq(&m));
        n.insert(5_000, 0);
        let shared = n
            .chunks
            .iter()
            .zip(&m.chunks)
            .filter(|(a, b)| Arc::ptr_eq(a, b))
            .count();
        assert_eq!(shared, m.chunks.len() - 1);
        assert_eq!(m[&5_000], 5_000);
        assert_eq!(n[&5_000], 0);
        assert_ne!(m, n);
    }
}
