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

    /// The items on `layer` whose copper may lie within `d` of `key`'s,
    /// whatever layer that is on, by key (ryueda 16.K).
    pub fn beside(&self, key: &K, layer: usize, d: Nm) -> Vec<K> {
        let Some(body) = self.bodies.body(key) else {
            return Vec::new();
        };
        let near = self.bodies.near_body(layer, body, d);
        near.into_iter().map(|n| n.key).collect()
    }

    /// The closest pieces of each pair of items, seen flat, where they are
    /// closer than the pair's distance, and whether that is certain: among
    /// those `counts` takes, given the pair's place, so a gap the caller
    /// judges finer than a nanometre can't hide another beside it. The
    /// two may be on different layers (ryueda 16.K). Settled as
    /// [`Copper::clearance`]'s are, each item's cuts on its own layer
    /// (#2812).
    pub fn flat_gaps(
        &self,
        pairs: &[(K, K, Nm)],
        counts: impl Fn(usize, &Distance) -> bool + Sync,
    ) -> Vec<Option<(Distance, Verdict)>> {
        let resolved: BTreeSet<&K> = (pairs.iter())
            .flat_map(|(a, b, _)| [a, b])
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
        (pairs.par_iter().enumerate())
            .map(|(i, (a, b, below))| {
                let (pa, pb) = (pieces(a), pieces(b));
                let uncut = (made.contains_key(a) || made.contains_key(b))
                    .then(|| {
                        let on = [self.item(a)?.layer, self.item(b)?.layer];
                        self.uncut(on, self.bodies.body(a)?, self.bodies.body(b)?, None)
                    })
                    .flatten();
                (pa.iter())
                    .flat_map(|(_, x)| pb.iter().map(move |(_, y)| (x, y)))
                    .filter_map(|(x, y)| {
                        let (d, _, v) = self.settled(x, y, uncut.as_ref(), *below)?;
                        counts(i, &d).then_some((d, v))
                    })
                    .min_by_key(|(d, v)| (*v != Verdict::Yes, d.pm))
            })
            .collect()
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
                            [layer; 2],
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

    /// Two pieces' distance on `layer`, each its item and its body
    /// ([`Copper::piece_bodies`]), as [`Copper::clearance`] says it, and
    /// the least it can be. `None` when either is empty.
    pub fn piece_distance(
        &self,
        layer: usize,
        a: (&K, &Body),
        b: (&K, &Body),
    ) -> Option<(Distance, Nm)> {
        let uncut = (self.is_resolved(a.0) || self.is_resolved(b.0))
            .then(|| {
                self.uncut(
                    [layer; 2],
                    self.bodies.body(a.0)?,
                    self.bodies.body(b.0)?,
                    None,
                )
            })
            .flatten();
        self.settled(a.1, b.1, uncut.as_ref(), measure::MAX_REACH)
            .map(|(d, least, _)| (d, least))
    }

    /// Whether nothing cuts the copper of `layer` near `p`, but `wall`.
    pub(super) fn is_uncut_at(&self, layer: usize, p: Point, wall: Option<&K>) -> bool {
        // Past what a resolved piece's bound can blur, both ways.
        let reach = 2 * FlattenOptions::new(self.opts.bound()).bound() + 2;
        let at = Body::point(p);
        self.negs.near_body(layer, &at, reach).is_empty()
            && (self.drills.near_body(0, &at, reach).iter()).all(|n| wall == Some(&n.key))
    }

    /// Two items' distance before any cut, the whole nanometres it holds,
    /// and whether its nearest points lie clear of everything that cuts,
    /// each on its item's layer: then it is their pieces' own.
    /// `wall` is the hole `b` is, which cuts nothing it doesn't touch.
    pub(super) fn uncut(
        &self,
        [la, lb]: [usize; 2],
        a: &Body,
        b: &Body,
        wall: Option<&K>,
    ) -> Option<(Distance, Nm, bool)> {
        let d = measure::distance(a, b)?;
        let clear = |layer: usize, p: Point| self.is_uncut_at(layer, p, wall);
        Some((
            d,
            measure::floor(a, b, &d),
            d.nm > 0 && clear(la, d.a) && clear(lb, d.b),
        ))
    }

    /// The distance of two pieces, the least it can be, and
    /// whether it is under `below`; `None` when it isn't. `uncut` is their
    /// items' ([`Copper::uncut`]), given when either is resolved: the
    /// pieces' own polygons lie within a bound of the copper they stand
    /// for, so a drilled trace's straight side measures nanometres off.
    /// Where the uncut items' nearest points are on these pieces and no
    /// cut is near them, that distance is the pieces', exactly; it is said
    /// unless theirs is the closer figure (an arc's sweep is drawn within
    /// a bound of its own).
    pub(super) fn settled(
        &self,
        a: &Body,
        b: &Body,
        uncut: Option<&(Distance, Nm, bool)>,
        below: Nm,
    ) -> Option<(Distance, Nm, Verdict)> {
        let verdict = measure::closer(a, b, below);
        if verdict == Verdict::No {
            return None;
        }
        let mut d = measure::distance(a, b)?;
        let Some((whole, under, clear)) = uncut else {
            return Some((d, measure::floor(a, b, &d), verdict));
        };
        let least = (*under).max(measure::floor(a, b, &d));
        if least >= below {
            return None;
        }
        let on = |x: &Body, p: Point| measure::within(x, &Body::point(p), 1) != Verdict::No;
        if *clear && whole.bound <= d.bound && on(a, whole.a) && on(b, whole.b) {
            let v = if whole.bound == 0 {
                Verdict::Yes
            } else {
                verdict
            };
            return Some((*whole, *under, v));
        }
        d.nm = d.nm.max(whole.nm - whole.bound);
        d.pm = d.pm.max(whole.pm - whole.bound * 1000);
        Some((d, least, verdict))
    }
}

#[cfg(test)]
mod tests {
    use crate::connect::Copper;
    use crate::connect::fixtures::*;
    use crate::layout::Hole;
    use crate::measure::{BodyOptions, Verdict};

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
        // Half a nanometre short reads as the rule, and is still under it.
        let mut h = board(1);
        h.items
            .insert("a", trace(0, p(0, 0), p(9_000, 0), 100, None));
        h.items
            .insert("b", trace(0, p(0, 1_100), p(9_000, 1_100), 101, None));
        let g = Copper::new(&h, BodyOptions::default()).clearance(0, 1_000);
        assert_eq!((g[0].distance.nm, g[0].distance.exact), (1_000, false));
        assert_eq!((g[0].least, g[0].verdict), (999, Verdict::Yes));
        // Closer than, not at: a gap of exactly 100 µm isn't under 100 µm.
        assert!(c.clearance(0, 100_000).is_empty());
        assert!(c.clearance(0, 0).is_empty());
        assert!(c.clearance(5, 150_000).is_empty());
    }

    /// ryueda 16.K: items on two layers, measured flat.
    #[test]
    fn a_flat_gap_is_across_layers() {
        let mut l = board(2);
        l.items.insert("a", pad(0, p(0, 0), 300_000, Some("A")));
        l.items
            .insert("b", pad(1, p(700_000, 0), 300_000, Some("B")));
        l.items
            .insert("c", trace(1, p(0, 0), p(0, 900_000), 100_000, Some("C")));
        let c = Copper::new(&l, BodyOptions::default());
        assert_eq!(c.beside(&"a", 1, 100_000), ["b", "c"]);
        assert_eq!(c.beside(&"a", 1, 99_999), ["c"]);
        assert!(c.beside(&"a", 0, 100_000).iter().all(|k| *k == "a"));
        let g = c.flat_gaps(
            &[
                ("a", "b", 100_001),
                ("a", "b", 100_000),
                ("a", "c", 1),
                ("b", "c", 1_000_000),
            ],
            |_, _| true,
        );
        let nm: Vec<Option<i64>> = g.iter().map(|g| g.as_ref().map(|(d, _)| d.nm)).collect();
        assert_eq!(nm, [Some(100_000), None, Some(0), Some(350_000)]);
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
            // Asked for alone, the same.
            let (pa, pb) = (c.piece_bodies(&"a"), c.piece_bodies(&"b"));
            let one = c.piece_distance(0, (&"a", &pa[0].1), (&"b", &pb[0].1));
            assert_eq!(one, Some((d, 150_000)), "{x}");
            assert!(c.clearance(0, 150_000).is_empty(), "{x}");
        }
    }

    /// #2812: the same seen flat across two layers, where a cut counts on
    /// the layer of the copper it takes and no other.
    #[test]
    fn a_drilled_trace_keeps_its_own_flat_gap() {
        for x in 0..20 {
            let end = 1_500_000 + 12_345 * x;
            let (a, b) = (
                trace(0, p(0, 0), p(1_403_397, 0), 150_000, Some("A")),
                trace(1, p(0, 300_000), p(end, 300_000), 150_000, Some("B")),
            );
            let mut l = board(2);
            l.items.insert("a", a.clone());
            l.items.insert("b", b);
            l.holes.insert("h", via(p(end, 300_000), 200_000, (0, 1)));
            let asked = |l: &_, d| {
                let c = Copper::new(l, BodyOptions::default());
                assert!(c.is_resolved(&"b"));
                let g = c.flat_gaps(&[("a", "b", d), ("b", "a", d)], |_, _| true);
                assert_eq!(g[0].map(|g| g.1), g[1].map(|g| g.1), "{x}");
                g[0]
            };
            assert!(asked(&l, 150_000).is_none(), "{x}");
            let (d, v) = asked(&l, 150_001).expect("closer");
            assert_eq!((d.nm, d.exact, d.bound), (150_000, true, 0), "{x}");
            assert_eq!(v, Verdict::Yes, "{x}");
        }
        // Copper taken off b's own layer, where it lies nearest: the gap
        // left is wider, and says its bound. Taken off a's layer there,
        // it cuts nothing of b.
        let gap = |cut: usize| {
            let mut l = board(2);
            l.items
                .insert("a", trace(0, p(0, 0), p(0, 1_000), 150_000, Some("A")));
            l.items.insert(
                "b",
                trace(1, p(0, 300_000), p(0, 900_000), 150_000, Some("B")),
            );
            l.items.insert("n", blot(cut, p(0, 200_000), 50_000));
            l.holes.insert("h", via(p(0, 900_000), 200_000, (0, 1)));
            let c = Copper::new(&l, BodyOptions::default());
            assert!(c.is_resolved(&"b"));
            c.flat_gaps(&[("a", "b", 200_000)], |_, _| true)[0]
                .expect("closer")
                .0
        };
        assert_eq!((gap(0).nm, gap(0).bound), (149_000, 0));
        assert!(gap(1).nm > 149_000 && gap(1).bound > 0);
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

    /// A gap truly under its rule is always said, and never as wider than
    /// it is: seeded traces, drilled at random, against points walked round
    /// the copper that is left.
    #[test]
    fn no_gap_is_said_wider_than_it_is() {
        const HALF: f64 = 75_000.0;
        let mut state = 7u64;
        let mut next = |n: i64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            ((state >> 33) as i64).rem_euclid(n)
        };
        let (mut exact, mut bounded) = (0, 0);
        for case in 0..300 {
            let (dy, end) = (
                180_000 + next(200_000),
                p(1_000_000, next(120_000) - 60_000),
            );
            let from = p(0, dy);
            let to = p(end.x, end.y + dy);
            let mut l = board(1);
            l.items.insert(
                "a",
                trace(0, p(-50_000, 0), p(1_100_000, 0), 150_000, Some("A")),
            );
            l.items.insert("b", trace(0, from, to, 150_000, Some("B")));
            let mut holes = Vec::new();
            for h in ["h0", "h1"] {
                let d = 60_000 + 2 * next(60_000);
                // Clear of `a`, which stays whole.
                let y = (dy + next(200_000) - 130_000).max(77_000 + d / 2);
                // Every other board's first takes b's nearest copper.
                let low = if to.y < from.y { to } else { from };
                let at = if case % 2 == 1 && h == "h0" {
                    p(
                        low.x + next(40_000) - 20_000,
                        (low.y - 75_000).max(77_000 + d / 2),
                    )
                } else {
                    p(next(1_100_000) - 50_000, y)
                };
                holes.push((at, d as f64 / 2.0));
                l.holes.insert(
                    h,
                    Hole {
                        plated: false,
                        ..via(at, d, (0, 0))
                    },
                );
            }
            let c = Copper::new(&l, BodyOptions::default());
            // How far a point lies from a segment.
            let off = |x: f64, y: f64, a: crate::connect::Point, b: crate::connect::Point| {
                let (ux, uy) = ((b.x - a.x) as f64, (b.y - a.y) as f64);
                let (vx, vy) = (x - a.x as f64, y - a.y as f64);
                let t = ((vx * ux + vy * uy) / (ux * ux + uy * uy)).clamp(0.0, 1.0);
                ryu_math::hypot(vx - t * ux, vy - t * uy)
            };
            // The copper left of b, walked: its sides, its caps, and the
            // drills' walls inside it.
            let mut near = f64::INFINITY;
            let mut walk = |x: f64, y: f64| {
                let drilled = (holes.iter())
                    .any(|(o, r)| ryu_math::hypot(x - o.x as f64, y - o.y as f64) < r - 1e-6);
                if !drilled && off(x, y, from, to) <= HALF + 1e-6 {
                    near = near.min(off(x, y, p(-50_000, 0), p(1_100_000, 0)) - HALF);
                }
            };
            let rings = [(from, HALF), (to, HALF)];
            for (o, r) in rings.iter().chain(&holes) {
                for k in 0..20_000 {
                    let (sin, cos) =
                        ryu_math::sin_cos(f64::from(k) * std::f64::consts::PI / 10_000.0);
                    walk(o.x as f64 + r * cos, o.y as f64 + r * sin);
                }
            }
            let (ux, uy) = ((to.x - from.x) as f64, (to.y - from.y) as f64);
            let len = ryu_math::hypot(ux, uy);
            for k in 0..=20_000 {
                let t = f64::from(k) / 20_000.0;
                for side in [-HALF, HALF] {
                    walk(
                        from.x as f64 + t * ux - side * uy / len,
                        from.y as f64 + t * uy + side * ux / len,
                    );
                }
            }
            for below in [150_000, 200_000, 250_000] {
                let said = (c.clearance(0, below).iter())
                    .map(|g| (g.distance.nm - g.distance.bound, g.least, g.distance))
                    .min_by_key(|g| g.0);
                // Overlapping, the two are one island.
                if near > 1.0 && near < below as f64 - 1e-3 {
                    let (low, least, d) = said.unwrap_or_else(|| panic!("{case}: {near} missed"));
                    assert!(low as f64 <= near + 1.0, "{case}: {near} said {d:?}");
                    assert!(least as f64 <= near + 1.0, "{case}: {near} least {least}");
                    if d.exact || d.bound == 0 {
                        exact += 1
                    } else {
                        bounded += 1
                    }
                }
            }
        }
        assert!(exact > 100 && bounded > 20, "{exact} {bounded}");
    }
}
