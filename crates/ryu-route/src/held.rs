//! A world some of whose movable objects a shove may not move: what lanes
//! and routes stand on (ryueda 24.B, 27.D).

use std::collections::BTreeSet;

use ryu_board::geom::{Nm, Point};
use ryu_copper::measure::Body;

use crate::world::{Item, Movable, Obstacles};

/// A world whose objects of `keys` don't move.
pub(crate) struct Held<'a, K, O> {
    base: &'a O,
    keys: BTreeSet<K>,
}

impl<'a, K: Clone + Ord, O: Obstacles<K>> Held<'a, K, O> {
    /// `base` with the objects of `holds` held, and the vias a held track
    /// ends on, which would take its end with them.
    pub(crate) fn new(base: &'a O, holds: &[K]) -> Self {
        let mut keys = BTreeSet::new();
        // One the world doesn't move anyway (a pad, or locked) needs none.
        for m in holds.iter().filter_map(|k| base.movable(k)) {
            if let Movable::Track { net, layer, .. } = &m {
                for end in m.ends() {
                    // Joined by their one point, exactly, as a via's move
                    // finds the tracks it takes along.
                    keys.extend(
                        base.near(*layer, &Body::point(end), 0)
                            .iter()
                            .filter(|it| it.net == Some(*net))
                            .filter_map(|it| base.movable(&it.key))
                            .filter(|v| matches!(v, Movable::Via { at, .. } if *at == end))
                            .map(|v| v.key().clone()),
                    );
                }
            }
            keys.insert(m.key().clone());
        }
        Held { base, keys }
    }
}

impl<K: Clone + Ord, O: Obstacles<K>> Obstacles<K> for Held<'_, K, O> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>> {
        let mut out = self.base.near(layer, body, d);
        if !self.keys.is_empty() {
            for it in out.iter_mut().filter(|it| !it.fixed) {
                it.fixed = self.movable(&it.key).is_none();
            }
        }
        out
    }

    fn movable(&self, key: &K) -> Option<Movable<K>> {
        self.base
            .movable(key)
            .filter(|m| !self.keys.contains(m.key()))
    }

    fn attached(&self, net: u32, at: Point, span: (usize, usize)) -> Vec<Movable<K>> {
        self.base.attached(net, at, span)
    }

    fn items_of(&self, m: &Movable<K>) -> Vec<Item<K>> {
        self.base.items_of(m)
    }
}
