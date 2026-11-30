//! Test doubles: a world of items in a list, and one clearance for all.

use crate::world::{Clearances, Item, Obstacles};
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
