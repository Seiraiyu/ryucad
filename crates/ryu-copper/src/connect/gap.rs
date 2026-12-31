//! Clearance: pieces of different islands closer than a distance on a
//! layer, each with its exact distance. Candidates are pairs of items
//! within the distance (the items' positive bodies hold their pieces);
//! each pair of their pieces on different islands is judged on the
//! pieces' bodies, exact for plain ones and within their bound for
//! resolved ones ([`Copper::settled`] settles most of those exactly from
//! their uncut shapes). Pieces of one item are never a gap.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::Hash;

use rayon::prelude::*;
use ryu_board::geom::{Nm, Point};

use super::{Copper, IslandId, Node};
use crate::measure::{self, Body, Distance, Verdict};
use crate::poly::FlattenOptions;

/// Two pieces of different islands closer than asked.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Gap<K> {
    pub layer: usize,
    /// The lesser piece first.
    pub a: (K, u32),
    pub b: (K, u32),
    /// Their islands, `a`'s first.
    pub islands: (IslandId<K>, IslandId<K>),
    pub distance: Distance,
    /// No less than this, whatever the distance's bound: cuts only take
    /// copper away, so pieces lie as far apart as their items uncut.
    pub least: Nm,
    /// `Yes`, or `Uncertain` where a bound can't say whether the gap is
    /// under the distance.
    pub verdict: Verdict,
}

impl<K: Ord + Hash + Clone + Send + Sync> Copper<K> {
    /// Every pair of pieces of different islands on `layer` closer than
    /// `below`, closest first, then by pieces. Empty for a layer that isn't
    /// copper or a distance that isn't positive.
    pub fn clearance(&self, layer: usize, below: Nm) -> Vec<Gap<K>> {
        if below <= 0 || !self.layers.get(layer).is_some_and(|l| l.copper) {
            return Vec::new();
        }
        let pairs = self.bodies.pairs(layer, below);
        self.gaps_of(layer, below, pairs)
    }

    /// [`Copper::clearance`]'s gaps with an end in `keys` (ryueda 7.E).
    pub fn clearance_of(&self, layer: usize, below: Nm, keys: &BTreeSet<K>) -> Vec<Gap<K>> {
        if below <= 0 || !self.layers.get(layer).is_some_and(|l| l.copper) {
            return Vec::new();
        }
        let pairs = self.bodies.pairs_with(layer, below, keys);
        self.gaps_of(layer, below, pairs)
    }

    fn gaps_of(&self, layer: usize, below: Nm, pairs: Vec<crate::index::Pair<K>>) -> Vec<Gap<K>> {
        let resolved: BTreeSet<&K> = pairs
            .iter()
            .flat_map(|p| [&p.a, &p.b])
            .filter(|k| self.is_resolved(k))
            .collect();
        let made: BTreeMap<&K, Vec<(u32, Body)>> = resolved
            .into_par_iter()
            .map(|k| (k, self.piece_bodies(k)))
            .collect();
        let pieces = |k: &K| -> Vec<(u32, &Body)> {
            match made.get(k) {
                Some(v) => v.iter().map(|(i, b)| (*i, b)).collect(),
                None => self.own(k),
            }
        };
        let mut out: Vec<Gap<K>> = pairs
            .par_iter()
            .flat_map_iter(|p| {
                let mut found = Vec::new();
                let uncut = (made.contains_key(&p.a) || made.contains_key(&p.b))
                    .then(|| {
                        self.uncut(
                            layer,
                            self.bodies.body(&p.a)?,
                            self.bodies.body(&p.b)?,
                            None,
                        )
                    })
                    .flatten();
                for (i, a) in pieces(&p.a) {
                    for (j, b) in pieces(&p.b) {
                        let na = Node::Piece(p.a.clone(), i);
                        let nb = Node::Piece(p.b.clone(), j);
                        let (Some(ia), Some(ib)) = (self.island_of(&na), self.island_of(&nb))
                        else {
                            continue;
                        };
                        if ia == ib {
                            continue;
                        }
                        let Some((distance, least, verdict)) =
                            self.settled(a, b, uncut.as_ref(), below)
                        else {
                            continue;
                        };
                        found.push(Gap {
                            layer,
                            a: (p.a.clone(), i),
                            b: (p.b.clone(), j),
                            islands: (ia, ib),
                            distance,
                            least,
                            verdict,
                        });
                    }
                }
                found
            })
            .collect();
        out.sort_by(|x, y| (x.distance.nm, &x.a, &x.b).cmp(&(y.distance.nm, &y.a, &y.b)));
        out
    }

    /// Two items' distance before any cut, and whether its nearest points
    /// lie clear of everything that cuts: then it is their pieces' own.
    /// `wall` is the hole `b` is, which cuts nothing it doesn't touch.
    pub(super) fn uncut(
        &self,
        layer: usize,
        a: &Body,
        b: &Body,
        wall: Option<&K>,
    ) -> Option<(Distance, bool)> {
        let d = measure::distance(a, b)?;
        // Past what a resolved piece's bound can blur, both ways.
        let reach = 2 * FlattenOptions::new(self.opts.bound()).bound() + 2;
        let clear = |p: Point| {
            let at = Body::point(p);
            self.negs.near_body(layer, &at, reach).is_empty()
                && (self.drills.near_body(0, &at, reach).iter()).all(|n| wall == Some(&n.key))
        };
        Some((d, d.nm > 0 && clear(d.a) && clear(d.b)))
    }

    /// The distance of two pieces, the least it can be, and
    /// whether it is under `below`; `None` when it isn't. `uncut` is their
    /// items' ([`Copper::uncut`]), given when either is resolved: the
    /// pieces' own polygons lie within a bound of the copper they stand
    /// for, so a drilled trace's straight side measures nanometres off.
    /// Where the uncut items' nearest points are on these pieces and no
    /// cut is near them, that distance is the pieces', exactly.
    pub(super) fn settled(
        &self,
        a: &Body,
        b: &Body,
        uncut: Option<&(Distance, bool)>,
        below: Nm,
    ) -> Option<(Distance, Nm, Verdict)> {
        let verdict = measure::closer(a, b, below);
        if verdict == Verdict::No {
            return None;
        }
        let mut d = measure::distance(a, b)?;
        let Some((whole, clear)) = uncut else {
            return Some((d, d.nm - d.bound, verdict));
        };
        let least = (whole.nm - whole.bound).max(d.nm - d.bound);
        if least >= below {
            return None;
        }
        let on = |x: &Body, p: Point| measure::within(x, &Body::point(p), 1) != Verdict::No;
        if *clear && on(a, whole.a) && on(b, whole.b) {
            let v = if whole.bound == 0 {
                Verdict::Yes
            } else {
                verdict
            };
            return Some((*whole, whole.nm - whole.bound, v));
        }
        d.nm = d.nm.max(whole.nm - whole.bound);
        Some((d, least, verdict))
    }
}

#[cfg(test)]
mod tests {
    use crate::connect::Copper;
    use crate::connect::fixtures::*;
    use crate::measure::BodyOptions;

    #[test]
    fn gaps_between_islands_and_not_within_one() {
        let mut l = board(1);
        l.items.insert("a", pad(0, p(0, 0), 300_000, Some("A")));
        l.items
            .insert("b", pad(0, p(700_000, 0), 300_000, Some("B")));
        // On a's island: its trace passes b closer than a does, but a
        // trace and its pad are never a gap.
        l.items
            .insert("t", trace(0, p(0, 0), p(0, 2_000_000), 100_000, Some("A")));
        let c = Copper::new(&l, BodyOptions::default());
        let g = c.clearance(0, 150_000);
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!((g[0].a, g[0].b), (("a", 0), ("b", 0)));
        assert_eq!((g[0].distance.nm, g[0].distance.exact), (100_000, true));
        assert_ne!(g[0].islands.0, g[0].islands.1);
        // Closer than, not at: a gap of exactly 100 µm isn't under 100 µm.
        assert!(c.clearance(0, 100_000).is_empty());
        assert!(c.clearance(0, 0).is_empty());
        assert!(c.clearance(5, 150_000).is_empty());
    }

    /// A drill through a trace's end sends its copper through the boolean,
    /// whose polygons lie a few nanometres off a round cap and its sides.
    /// The gap beside it is still the trace's own.
    #[test]
    fn a_drilled_trace_keeps_its_own_gap() {
        for x in 0..20 {
            let mut l = board(1);
            let end = 1_500_000 + 12_345 * x;
            l.items
                .insert("a", trace(0, p(0, 0), p(1_403_397, 0), 150_000, Some("A")));
            l.items.insert(
                "b",
                trace(0, p(0, 300_000), p(end, 300_000), 150_000, Some("B")),
            );
            l.holes.insert("h", via(p(end, 300_000), 200_000, (0, 0)));
            let c = Copper::new(&l, BodyOptions::default());
            assert!(c.is_resolved(&"b"));
            let g = c.clearance(0, 160_000);
            assert_eq!(g.len(), 1, "{x}");
            let d = g[0].distance;
            assert_eq!((d.nm, d.exact, d.bound), (150_000, true, 0), "{x}");
            assert!(c.clearance(0, 150_000).is_empty(), "{x}");
        }
    }

    /// Where the drill takes the nearest copper itself, the gap says how
    /// far it may be off, and isn't called exact.
    #[test]
    fn a_gap_at_a_drilled_edge_says_its_bound() {
        let mut l = board(1);
        l.items
            .insert("a", trace(0, p(0, 0), p(0, 1_000), 150_000, Some("A")));
        l.items.insert(
            "b",
            trace(0, p(0, 300_000), p(0, 900_000), 150_000, Some("B")),
        );
        // Off the trace's end: it takes its cap, 225 µm to 250 µm up.
        l.holes.insert("h", via(p(0, 200_000), 100_000, (0, 0)));
        let c = Copper::new(&l, BodyOptions::default());
        assert!(c.is_resolved(&"b"));
        let g = c.clearance(0, 200_000);
        assert_eq!(g.len(), 1);
        let d = g[0].distance;
        // Uncut they are 149 µm apart; the copper left begins further off.
        assert!(!d.exact && d.bound > 0, "{d:?}");
        assert!(d.nm > 149_000 && g[0].least >= 149_000, "{d:?}");
    }
}
