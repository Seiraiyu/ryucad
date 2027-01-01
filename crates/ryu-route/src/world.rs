//! What the router sees (design 1036): items by key, each with its net,
//! layer, body and whether it may move; and the caller's clearances, as
//! its DRC resolves them.

use ryu_board::geom::{Edge, Nm, Point};
use ryu_copper::measure::Body;

/// A stroke of `edges` with a round pen of `w`, as a body.
pub fn stroke_body(edges: &[Edge], w: Nm) -> Body {
    let shape = ryu_board::shape::Shape {
        parts: vec![ryu_board::shape::Part {
            polarity: ryu_board::model::Polarity::Positive,
            piece: ryu_board::shape::Piece::Stroke(ryu_board::geom::Stroke {
                path: edges.to_vec(),
                pen: ryu_board::geom::Pen::Round(w),
            }),
        }],
        ..ryu_board::shape::Shape::default()
    };
    Body::of_shape(&shape, &Default::default())
}

/// Something a shove may move (design 1036): another net's unlocked
/// track or via, as one object across its layers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Movable<K> {
    /// A track: its corner points (an arc corner stands for the corner
    /// its tangents make) and width; `radius` > 0 rounds every corner
    /// again when it is drawn.
    Track {
        key: K,
        net: u32,
        layer: usize,
        pts: Vec<Point>,
        width: Nm,
        radius: Nm,
    },
    /// A via: its centre, sizes and span (first and last layer).
    Via {
        key: K,
        net: u32,
        at: Point,
        diameter: Nm,
        drill: Nm,
        span: (usize, usize),
        /// Its copper's diameter per layer of `span`, from its first: 0
        /// where its copper was left out (ryueda 22.B). Empty: `diameter`
        /// on every layer.
        diameters: Vec<Nm>,
    },
}

impl<K> Movable<K> {
    pub fn key(&self) -> &K {
        match self {
            Movable::Track { key, .. } | Movable::Via { key, .. } => key,
        }
    }

    pub fn net(&self) -> u32 {
        match self {
            Movable::Track { net, .. } | Movable::Via { net, .. } => *net,
        }
    }

    /// Its ends: a track's two, a via's centre.
    pub fn ends(&self) -> Vec<Point> {
        match self {
            Movable::Track { pts, .. } => {
                vec![pts[0], *pts.last().expect("a track has points")]
            }
            Movable::Via { at, .. } => vec![*at],
        }
    }

    /// A track's edges as drawn: lines, or arcs at its corners.
    pub fn edges(&self) -> Vec<Edge> {
        match self {
            Movable::Track { pts, radius, .. } if *radius > 0 => {
                crate::corner::edges(pts[0], &crate::corner::rounded_ops(pts, *radius))
            }
            Movable::Track { pts, .. } => crate::corner::edges(pts[0], &crate::corner::lines(pts)),
            Movable::Via { .. } => Vec::new(),
        }
    }

    /// Its body on `layer`, if it is on it.
    pub fn body(&self, layer: usize) -> Option<Body> {
        match self {
            Movable::Track {
                layer: l, width, ..
            } => (*l == layer).then(|| stroke_body(&self.edges(), *width)),
            Movable::Via { at, .. } => {
                let d = self.diameter_on(layer)?;
                (d > 0).then(|| Body::stroke(*at, *at, d))
            }
        }
    }

    /// A via's diameter on `layer` of its span: its own where no other is
    /// given, 0 where its copper was left out; `None` off its span or for a
    /// track.
    pub fn diameter_on(&self, layer: usize) -> Option<Nm> {
        match self {
            Movable::Track { .. } => None,
            Movable::Via {
                diameter,
                span,
                diameters,
                ..
            } => (span.0..=span.1)
                .contains(&layer)
                .then(|| diameters.get(layer - span.0).copied().unwrap_or(*diameter)),
        }
    }
}

/// What is being placed: a track's stroke or a via's disc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placing {
    Track,
    /// A via: the copper outside its drill on the layer, where it is known
    /// (one already on the board, that a shove moves). `None` for a new one,
    /// whose ring the caller's [`Clearances`] knows.
    Via {
        ring: Option<Nm>,
    },
}

impl Placing {
    /// The via the caller places.
    pub const NEW_VIA: Placing = Placing::Via { ring: None };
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
            Blocks::Vias => matches!(what, Placing::Via { .. }),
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
    /// clearance, a hole's clearance, the edge clearance; 1 for an item
    /// that must not be touched at all (a keepout: closer than 1 nm, since
    /// `measure::closer` finds nothing closer than 0).
    fn need(&self, net: u32, other: &Item<K>, layer: usize) -> Nm;
    /// What `placing` of `net` must keep from `other`, of another net
    /// (ryueda 16.A: a via may need more of an SMD pad than a track does,
    /// by the caller's matrix). By default, `need`.
    fn need_placing(&self, net: u32, placing: Placing, other: &Item<K>, layer: usize) -> Nm {
        let _ = placing;
        self.need(net, other, layer)
    }
    /// A need no larger than [`Clearances::need_placing`]'s, to look for a
    /// path by where none was found by that: what is found must keep the
    /// full need all the same. By default the same, so nothing is looked
    /// for again.
    fn lesser(&self, net: u32, placing: Placing, other: &Item<K>, layer: usize) -> Nm {
        self.need_placing(net, placing, other, layer)
    }
    /// Whether any [`Clearances::lesser`] is less.
    fn has_lesser(&self) -> bool {
        false
    }
    /// The largest `need` any item can ask: how far a query must reach.
    fn reach(&self) -> Nm;

    /// The least distance a via of `net`'s copper keeps from `other` on
    /// `layer`, whatever its net (#1475): a surface pad's mask gap, a
    /// hole's spacing. `None`: no floor, so an item of the via's own net
    /// never stops it. [`Clearances::reach`] covers every floor.
    fn via_floor(&self, _net: u32, _other: &Item<K>, _layer: usize) -> Option<Nm> {
        None
    }

    /// An obstacle the caller's router may cross on a second pass (ryueda
    /// 16.E: the courtyard of a part under `warn`): to the search a cost,
    /// not a wall (ryueda 24.A). By default, none.
    fn soft(&self, _other: &Item<K>) -> bool {
        false
    }
}

/// A caller's clearances at the least it would try a path by
/// ([`Clearances::lesser`]): what is found by them is held to the full ones.
pub struct Lesser<'a, C>(pub &'a C);

impl<K, C: Clearances<K>> Clearances<K> for Lesser<'_, C> {
    fn need(&self, net: u32, other: &Item<K>, layer: usize) -> Nm {
        self.0.need(net, other, layer)
    }
    fn need_placing(&self, net: u32, placing: Placing, other: &Item<K>, layer: usize) -> Nm {
        self.0.lesser(net, placing, other, layer)
    }
    fn reach(&self) -> Nm {
        self.0.reach()
    }
    fn via_floor(&self, net: u32, other: &Item<K>, layer: usize) -> Option<Nm> {
        self.0.via_floor(net, other, layer)
    }
    fn soft(&self, other: &Item<K>) -> bool {
        self.0.soft(other)
    }
}

/// The items near a body: the caller's index, usually through an overlay.
pub trait Obstacles<K> {
    /// Items on `layer` within `d` of `body`, sorted by key.
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>>;

    /// The movable object the item `key` belongs to, as it is now; `None`
    /// for a fixed item. The default: nothing moves.
    fn movable(&self, _key: &K) -> Option<Movable<K>> {
        None
    }

    /// Movable tracks of `net` on a layer of `span` with an end at `at`:
    /// what follows a via moved from `at`.
    fn attached(&self, _net: u32, _at: Point, _span: (usize, usize)) -> Vec<Movable<K>> {
        Vec::new()
    }

    /// The items `m` has where it is: the world's own keys for them (a
    /// via's disc and drill on each layer), so a trial can hide the old
    /// ones and add the new.
    fn items_of(&self, m: &Movable<K>) -> Vec<Item<K>>
    where
        K: Clone,
    {
        let layers: Vec<usize> = match m {
            Movable::Track { layer, .. } => vec![*layer],
            Movable::Via { span, .. } => (span.0..=span.1).collect(),
        };
        layers
            .into_iter()
            .filter_map(|l| {
                Some(Item {
                    key: m.key().clone(),
                    net: Some(m.net()),
                    layer: l,
                    body: m.body(l)?,
                    fixed: false,
                    blocks: Blocks::All,
                })
            })
            .collect()
    }
}

/// A world with items added over another (ryueda 17.C's fanout): each
/// pad's via and stub, seen by the pads fanned after it, before any of
/// them is written. Movables and attachments are the base world's.
pub struct Overlay<'a, K, O> {
    pub base: &'a O,
    pub added: &'a [Item<K>],
}

impl<K: Clone + Ord, O: Obstacles<K>> Obstacles<K> for Overlay<'_, K, O> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<K>> {
        let mut out = self.base.near(layer, body, d);
        if self.added.is_empty() {
            return out;
        }
        out.extend(
            self.added
                .iter()
                .filter(|i| {
                    i.layer == layer
                        && ryu_copper::measure::within(body, &i.body, d)
                            != ryu_copper::measure::Verdict::No
                })
                .cloned(),
        );
        // Sorted by key, as the trait promises; stable, so the base's
        // order holds among equal keys.
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    fn movable(&self, key: &K) -> Option<Movable<K>> {
        self.base.movable(key)
    }

    fn attached(&self, net: u32, at: Point, span: (usize, usize)) -> Vec<Movable<K>> {
        self.base.attached(net, at, span)
    }

    // The base's own keys: by the default a pushed via would leave its old
    // copper behind, and be one item, its copper under its drill's key.
    fn items_of(&self, m: &Movable<K>) -> Vec<Item<K>> {
        self.base.items_of(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_movables_items_are_its_bodies_on_its_layers() {
        struct Empty;
        impl Obstacles<u32> for Empty {
            fn near(&self, _: usize, _: &Body, _: Nm) -> Vec<Item<u32>> {
                Vec::new()
            }
        }
        let v = Movable::Via {
            key: 7,
            net: 2,
            at: Point::new(0, 0),
            diameter: 600_000,
            drill: 300_000,
            span: (0, 3),
            diameters: Vec::new(),
        };
        let items = Empty.items_of(&v);
        assert_eq!(
            items.iter().map(|i| i.layer).collect::<Vec<_>>(),
            [0, 1, 2, 3]
        );
        assert!(items.iter().all(|i| !i.fixed && i.net == Some(2)));
        let t = Movable::Track {
            key: 8,
            net: 2,
            layer: 1,
            pts: vec![Point::new(0, 0), Point::new(1_000_000, 0)],
            width: 200_000,
            radius: 0,
        };
        assert_eq!(Empty.items_of(&t).len(), 1);
        assert_eq!(t.ends(), [Point::new(0, 0), Point::new(1_000_000, 0)]);
    }

    #[test]
    fn a_movable_via_has_no_body_where_its_copper_was_left_out() {
        let m: Movable<u32> = Movable::Via {
            key: 1,
            net: 0,
            at: Point::new(0, 0),
            diameter: 600_000,
            drill: 300_000,
            span: (0, 3),
            diameters: vec![600_000, 0, 450_000, 600_000],
        };
        assert!(m.body(0).is_some());
        assert!(m.body(1).is_none(), "left out");
        assert_eq!(
            m.body(2),
            Some(Body::stroke(Point::new(0, 0), Point::new(0, 0), 450_000))
        );
        assert!(m.body(4).is_none());
    }

    #[test]
    fn an_overlay_adds_its_items_by_layer_and_distance() {
        use crate::testing::{Pads, pad};
        let base = Pads(vec![pad(1, 0, 0)]);
        let mut far = pad(3, 10_000_000, 0);
        far.layer = 0;
        let mut other_layer = pad(2, 0, 0);
        other_layer.layer = 1;
        let added = [far, other_layer, pad(0, 1_500_000, 0)];
        let o = Overlay {
            base: &base,
            added: &added,
        };
        let probe = Body::stroke(Point::new(0, 0), Point::new(0, 0), 100_000);
        let keys: Vec<u32> = o
            .near(0, &probe, 1_000_000)
            .into_iter()
            .map(|i| i.key)
            .collect();
        // The base's pad and the added one within reach, by key; not the
        // far one, nor the one on layer 1.
        assert_eq!(keys, [0, 1]);
        assert_eq!(o.near(1, &probe, 0).len(), 1);
    }
}
