//! A trial over a world (design 1036, ryueda 8.B): objects a shove moves,
//! their old items hidden and their new ones added, answered as the
//! world would answer after the moves, without changing the world. A
//! refusal drops the trial, so nothing was ever moved.

use std::collections::{BTreeMap, BTreeSet};

use ryu_board::geom::{Nm, Point};
use ryu_copper::measure::{self, Body, Verdict};

use crate::world::{Item, Movable, Obstacles};

pub struct Trial<'a, K, O> {
    base: &'a O,
    hidden: BTreeSet<K>,
    added: Vec<Item<K>>,
    /// Each moved object by its key: as the world has it, and now.
    moved: BTreeMap<K, (Movable<K>, Movable<K>)>,
}

impl<'a, K: Clone + Ord, O: Obstacles<K>> Trial<'a, K, O> {
    pub fn new(base: &'a O) -> Self {
        Trial {
            base,
            hidden: BTreeSet::new(),
            added: Vec::new(),
            moved: BTreeMap::new(),
        }
    }

    /// `m` as the trial has it now.
    pub fn current(&self, m: &Movable<K>) -> Movable<K> {
        self.moved
            .get(m.key())
            .map_or_else(|| m.clone(), |(_, now)| now.clone())
    }

    /// Moves `was` (as the trial has it now) to `now`.
    pub fn moveto(&mut self, was: &Movable<K>, now: Movable<K>) {
        let old: BTreeSet<K> = self.base.items_of(was).into_iter().map(|i| i.key).collect();
        self.added.retain(|i| !old.contains(&i.key));
        self.hidden.extend(old);
        self.added.extend(self.base.items_of(&now));
        let first = self
            .moved
            .remove(was.key())
            .map_or_else(|| was.clone(), |(w, _)| w);
        self.moved.insert(now.key().clone(), (first, now));
    }

    /// Every object moved, as the world has it and now, by key.
    pub fn moved(&self) -> Vec<(Movable<K>, Movable<K>)> {
        self.moved.values().cloned().collect()
    }

    /// The keys of every object moved.
    pub(crate) fn moved_keys(&self) -> BTreeSet<K> {
        self.moved.keys().cloned().collect()
    }

    pub fn moved_count(&self) -> usize {
        self.moved.len()
    }
}

impl<K: Clone + Ord, O: Obstacles<K>> Obstacles<K> for Trial<'_, K, O> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>> {
        let mut out: Vec<Item<K>> = self
            .base
            .near(layer, body, d)
            .into_iter()
            .filter(|i| !self.hidden.contains(&i.key))
            .collect();
        out.extend(
            self.added
                .iter()
                .filter(|i| i.layer == layer && measure::within(body, &i.body, d) != Verdict::No)
                .cloned(),
        );
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    fn movable(&self, key: &K) -> Option<Movable<K>> {
        self.base.movable(key).map(|m| self.current(&m))
    }

    fn attached(&self, net: u32, at: Point, span: (usize, usize)) -> Vec<Movable<K>> {
        let mut out: BTreeMap<K, Movable<K>> = BTreeMap::new();
        for m in self.base.attached(net, at, span) {
            let now = self.current(&m);
            if now.ends().contains(&at) {
                out.insert(now.key().clone(), now);
            }
        }
        for (_, now) in self.moved.values() {
            if let Movable::Track { net: n, layer, .. } = now
                && *n == net
                && (span.0..=span.1).contains(layer)
                && now.ends().contains(&at)
            {
                out.insert(now.key().clone(), now.clone());
            }
        }
        out.into_values().collect()
    }

    fn items_of(&self, m: &Movable<K>) -> Vec<Item<K>> {
        self.base.items_of(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ryu_board::geom::Point as P;

    /// One movable via (key 1, net 2) and one track ending on it (key 2).
    struct W;
    impl Obstacles<u32> for W {
        fn near(&self, layer: usize, b: &Body, d: Nm) -> Vec<Item<u32>> {
            let mut out: Vec<Item<u32>> = self.items_of(&via(P::new(0, 0)));
            out.extend(self.items_of(&track(P::new(0, 0))));
            out.retain(|i| i.layer == layer && measure::within(b, &i.body, d) != Verdict::No);
            out
        }
        fn movable(&self, key: &u32) -> Option<Movable<u32>> {
            match key {
                1 => Some(via(P::new(0, 0))),
                2 => Some(track(P::new(0, 0))),
                _ => None,
            }
        }
        fn attached(&self, net: u32, at: P, _: (usize, usize)) -> Vec<Movable<u32>> {
            if net == 2 && at == P::new(0, 0) {
                vec![track(at)]
            } else {
                Vec::new()
            }
        }
    }

    fn via(at: P) -> Movable<u32> {
        Movable::Via {
            key: 1,
            net: 2,
            at,
            diameter: 600_000,
            drill: 300_000,
            span: (0, 1),
            diameters: Vec::new(),
        }
    }

    fn track(end: P) -> Movable<u32> {
        Movable::Track {
            key: 2,
            net: 2,
            layer: 0,
            pts: vec![end, P::new(5_000_000, 0)],
            width: 200_000,
            radius: 0,
        }
    }

    #[test]
    fn a_trial_answers_as_the_world_would_after_its_moves() {
        let w = W;
        let mut t = Trial::new(&w);
        let at = P::new(0, 0);
        let probe = Body::stroke(at, at, 0);
        assert_eq!(t.near(0, &probe, 0).len(), 2);
        t.moveto(&via(at), via(P::new(0, 2_000_000)));
        // The via's disc left the origin on both layers; the track is
        // still there.
        assert_eq!(
            t.near(0, &probe, 0)
                .iter()
                .map(|i| i.key)
                .collect::<Vec<_>>(),
            [2]
        );
        assert!(t.near(1, &probe, 0).is_empty());
        let there = Body::stroke(P::new(0, 2_000_000), P::new(0, 2_000_000), 0);
        assert_eq!(t.near(1, &there, 0).len(), 1);
        assert_eq!(t.movable(&1), Some(via(P::new(0, 2_000_000))));
        assert_eq!(t.attached(2, at, (0, 1)), [track(at)]);
        // Moved twice: what it was is still the world's.
        t.moveto(&via(P::new(0, 2_000_000)), via(P::new(0, 3_000_000)));
        assert_eq!(t.moved(), [(via(at), via(P::new(0, 3_000_000)))]);
        assert_eq!(t.moved_count(), 1);
        // The world never moved.
        assert_eq!(w.near(0, &probe, 0).len(), 2);
    }
}
