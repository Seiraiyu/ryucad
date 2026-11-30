//! What the router sees (design 1036): items by key, each with its net,
//! layer, body and whether it may move; and the caller's clearances, as
//! its DRC resolves them.

use ryu_board::geom::Nm;
use ryu_copper::measure::Body;

/// What is being placed: a track's stroke or a via's disc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placing {
    Track,
    Via,
}

/// What an item keeps out (#1231): copper of every kind, or only tracks
/// or only vias (a keepout that keeps one but not the other).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blocks {
    #[default]
    All,
    Tracks,
    Vias,
}

impl Blocks {
    /// Whether it stops copper of kind `what`.
    pub fn stops(self, what: Placing) -> bool {
        match self {
            Blocks::All => true,
            Blocks::Tracks => what == Placing::Track,
            Blocks::Vias => what == Placing::Via,
        }
    }
}

/// One piece of the board on one layer.
#[derive(Clone, Debug)]
pub struct Item<K> {
    pub key: K,
    /// The net it carries, if any (a keepout or the outline has none).
    pub net: Option<u32>,
    pub layer: usize,
    pub body: Body,
    /// Never moved: pads, holes, keepouts, the outline, locked items, and
    /// every other-net item in walkaround mode.
    pub fixed: bool,
    /// What it keeps out; copper keeps out everything.
    pub blocks: Blocks,
}

/// The caller's rules.
pub trait Clearances<K> {
    /// What copper of `net` on `layer` must keep from `other`: the pair's
    /// clearance, a hole's clearance, the edge clearance; 0 for an item
    /// that must not be touched at all (a keepout).
    fn need(&self, net: u32, other: &Item<K>, layer: usize) -> Nm;
    /// The largest `need` any item can ask: how far a query must reach.
    fn reach(&self) -> Nm;
}

/// The items near a body: the caller's index, usually through an overlay.
pub trait Obstacles<K> {
    /// Items on `layer` within `d` of `body`, sorted by key.
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>>;
}
