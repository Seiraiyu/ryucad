//! Test doubles: a world of items in a list, and one clearance for all.

use crate::world::{Clearances, Item, Movable, Obstacles};
use ryu_board::geom::Point;
use ryu_copper::measure::{self, Body, Verdict};

pub struct Pads(pub Vec<Item<u32>>);

impl Obstacles<u32> for Pads {
    fn near(&self, layer: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        self.0
            .iter()
            .filter(|i| i.layer == layer && measure::within(b, &i.body, d) != Verdict::No)
            .cloned()
            .collect()
    }
}

pub struct Flat(pub i64);

impl Clearances<u32> for Flat {
    fn need(&self, _: u32, _: &Item<u32>, _: usize) -> i64 {
        self.0
    }
    fn reach(&self) -> i64 {
        self.0
    }
}

/// A 1 × 1 mm pad of net 9 centred on `x, y`, on layer 0.
pub fn pad(key: u32, x: i64, y: i64) -> Item<u32> {
    Item {
        key,
        net: Some(9),
        layer: 0,
        fixed: true,
        blocks: crate::world::Blocks::All,
        body: Body::stroke(
            Point::new(x - 250_000, y),
            Point::new(x + 250_000, y),
            500_000,
        ),
    }
}

/// Movable tracks (one per key), and fixed items.
pub struct Tracks(pub Vec<Movable<u32>>, pub Vec<Item<u32>>);

impl Obstacles<u32> for Tracks {
    fn near(&self, layer: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        let mut out: Vec<Item<u32>> = self.0.iter().flat_map(|m| self.items_of(m)).collect();
        out.extend(self.1.iter().cloned());
        out.retain(|i| i.layer == layer && measure::within(b, &i.body, d) != Verdict::No);
        out.sort_by_key(|i| i.key);
        out
    }
    fn movable(&self, key: &u32) -> Option<Movable<u32>> {
        self.0.iter().find(|m| m.key() == key).cloned()
    }
}

/// Movable tracks and vias, joined at their ends.
pub struct Joined(pub Vec<Movable<u32>>);

impl Obstacles<u32> for Joined {
    fn near(&self, layer: usize, b: &Body, d: i64) -> Vec<Item<u32>> {
        let mut out: Vec<Item<u32>> = self.0.iter().flat_map(|m| self.items_of(m)).collect();
        out.retain(|i| i.layer == layer && measure::within(b, &i.body, d) != Verdict::No);
        out.sort_by_key(|i| i.key);
        out
    }
    fn movable(&self, key: &u32) -> Option<Movable<u32>> {
        self.0.iter().find(|m| m.key() == key).cloned()
    }
    fn attached(&self, net: u32, at: Point, span: (usize, usize)) -> Vec<Movable<u32>> {
        self.0
            .iter()
            .filter(|m| {
                matches!(m, Movable::Track { net: n, layer, .. }
                    if *n == net && (span.0..=span.1).contains(layer))
            })
            .filter(|m| m.ends().contains(&at))
            .cloned()
            .collect()
    }
}

/// A 0.2 mm track of `net` on layer 0 from x = 0 to 10 mm at `y`.
pub fn flat_track(key: u32, net: u32, y: i64) -> Movable<u32> {
    Movable::Track {
        key,
        net,
        layer: 0,
        pts: vec![Point::new(0, y), Point::new(10_000_000, y)],
        width: 200_000,
        radius: 0,
    }
}
