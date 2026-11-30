//! Trial edits over an index (design 1036): keys hidden and items added
//! in a scratch layer, answered as the index would answer after them,
//! without changing it. The router tries candidates here.

use std::collections::HashSet;
use std::hash::Hash;

use ryu_board::geom::Nm;

use crate::index::{Index, Near};
use crate::measure::{self, Body, MAX_REACH, Verdict};

pub struct Overlay<'a, K> {
    base: &'a Index<K>,
    hidden: HashSet<K>,
    added: Vec<(K, usize, Body)>,
}

impl<'a, K: Ord + Hash + Clone + Send + Sync> Overlay<'a, K> {
    pub fn new(base: &'a Index<K>) -> Self {
        Overlay {
            base,
            hidden: HashSet::new(),
            added: Vec::new(),
        }
    }

    /// The index under the overlay.
    pub fn base(&self) -> &'a Index<K> {
        self.base
    }

    /// Hides `key`, whether it is the base's or added here.
    pub fn remove(&mut self, key: &K) {
        self.added.retain(|(k, _, _)| k != key);
        self.hidden.insert(key.clone());
    }

    /// Adds `key` on `layer`, replacing any item of that key.
    pub fn insert(&mut self, key: K, layer: usize, body: Body) {
        self.hidden.remove(&key);
        self.added.retain(|(k, _, _)| k != &key);
        self.added.push((key, layer, body));
    }

    fn shadowed(&self, key: &K) -> bool {
        self.hidden.contains(key) || self.added.iter().any(|(k, _, _)| k == key)
    }

    /// The body of `key` as the overlay has it.
    pub fn body(&self, key: &K) -> Option<&Body> {
        if let Some((_, _, b)) = self.added.iter().find(|(k, _, _)| k == key) {
            return Some(b);
        }
        if self.hidden.contains(key) {
            return None;
        }
        self.base.body(key)
    }

    /// The layer of `key` as the overlay has it.
    pub fn layer(&self, key: &K) -> Option<usize> {
        if let Some((_, l, _)) = self.added.iter().find(|(k, _, _)| k == key) {
            return Some(*l);
        }
        if self.hidden.contains(key) {
            return None;
        }
        self.base.layer(key)
    }

    /// [`Index::near_body`] over the overlay: items on `layer` within `d`
    /// of `body`, sorted by key.
    pub fn near_body(&self, layer: usize, body: &Body, d: Nm) -> Vec<Near<K>> {
        let d = d.clamp(0, MAX_REACH);
        let mut out: Vec<Near<K>> = self
            .base
            .near_body(layer, body, d)
            .into_iter()
            .filter(|n| !self.shadowed(&n.key))
            .collect();
        for (k, l, b) in &self.added {
            if *l != layer {
                continue;
            }
            let verdict = measure::within(body, b, d);
            if verdict != Verdict::No {
                out.push(Near {
                    key: k.clone(),
                    verdict,
                });
            }
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::BodyOptions;
    use ryu_board::geom::Point;

    fn idx() -> Index<u32> {
        let mut i = Index::new(1, BodyOptions::default());
        i.insert(
            1,
            0,
            Body::stroke(Point::new(0, 0), Point::new(1_000_000, 0), 100_000),
        );
        i.insert(
            2,
            0,
            Body::stroke(
                Point::new(0, 500_000),
                Point::new(1_000_000, 500_000),
                100_000,
            ),
        );
        i
    }

    #[test]
    fn an_overlay_hides_removed_items_and_sees_added_ones() {
        let base = idx();
        let mut o = Overlay::new(&base);
        let probe = Body::stroke(
            Point::new(500_000, 200_000),
            Point::new(500_000, 300_000),
            0,
        );
        let keys = |o: &Overlay<u32>| {
            o.near_body(0, &probe, 300_000)
                .into_iter()
                .map(|n| n.key)
                .collect::<Vec<_>>()
        };
        assert_eq!(keys(&o), [1, 2]);
        o.remove(&1);
        assert_eq!(keys(&o), [2]);
        assert!(o.body(&1).is_none());
        o.insert(
            7,
            0,
            Body::stroke(
                Point::new(400_000, 250_000),
                Point::new(600_000, 250_000),
                0,
            ),
        );
        assert_eq!(keys(&o), [2, 7]);
        assert_eq!(o.layer(&7), Some(0));
        // A moved item answers where it now is, once.
        o.insert(
            2,
            0,
            Body::stroke(Point::new(0, 5_000_000), Point::new(1, 5_000_000), 0),
        );
        assert_eq!(keys(&o), [7]);
        // The base is untouched.
        assert_eq!(base.len(), 2);
    }
}
