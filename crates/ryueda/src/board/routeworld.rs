//! The route world over a board's check (ryueda 8.A, design 1036): what
//! `ryu-route` sees of a board. Other nets' copper and drills, keepouts
//! that keep tracks or vias, and the outline's edge are obstacles; pours
//! aren't (they refill round new copper). Clearances are the board's
//! resolved rules, as DRC applies them.

use std::collections::BTreeMap;

use ryu_board::geom::Nm;
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_route::world::{Blocks, Clearances, Item, Obstacles};

use super::drc::BoardCheck;
use super::layout::Key;

/// What the router names an obstacle by.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RouteKey {
    /// A piece of the copper layout (pads, tracks, vias, drills).
    Copper(Key),
    /// A keepout, by its board reference.
    Keepout(String),
    /// The outline's (or a cutout's) edge.
    Edge,
}

/// The kind of an obstacle, for its clearance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Copper,
    ViaHole,
    PadHole,
    Npth,
    Keepout,
    Edge,
}

pub struct RouteWorld<'a> {
    pub check: &'a BoardCheck,
    /// Net names by their router numbers, and back.
    names: Vec<String>,
    ids: BTreeMap<String, u32>,
    /// Obstacles the copper index doesn't hold: drills, keepouts, the edge.
    extra: Vec<(Item<RouteKey>, Kind)>,
    copper_layers: usize,
}

impl<'a> RouteWorld<'a> {
    pub fn new(check: &'a BoardCheck) -> RouteWorld<'a> {
        let built = &check.conn.built;
        let mut ids = BTreeMap::new();
        for it in built.layout.items.values() {
            if let Some(n) = &it.net {
                let k = ids.len() as u32;
                ids.entry(n.clone()).or_insert(k);
            }
        }
        // Numbered in name order, so the numbering never depends on keys.
        let names: Vec<String> = ids.keys().cloned().collect();
        let ids: BTreeMap<String, u32> = names
            .iter()
            .enumerate()
            .map(|(i, n)| (n.clone(), i as u32))
            .collect();
        let copper_layers = built.layers.len();
        let mut w = RouteWorld {
            check,
            names,
            ids,
            extra: Vec::new(),
            copper_layers,
        };
        w.extra = w.extras();
        w
    }

    /// A net's router number (new nets get none: nothing is on them).
    pub fn net(&self, name: &str) -> Option<u32> {
        self.ids.get(name).copied()
    }

    /// The number the route uses for `name`: its own, or one past every
    /// net on the board when nothing is on it yet.
    pub fn net_or_new(&self, name: &str) -> u32 {
        self.net(name).unwrap_or(self.names.len() as u32)
    }

    fn name(&self, n: u32) -> Option<&str> {
        self.names.get(n as usize).map(String::as_str)
    }

    /// The net a layout key claims, if any.
    fn claimed(&self, key: &Key) -> Option<String> {
        let items = &self.check.conn.built.layout.items;
        match key {
            // The pad's or the via's first layer, by the map's order: a
            // lookup, not a scan of every item for each hole.
            Key::PadDrill { occ, pad } => items
                .range(
                    Key::Pad {
                        occ: occ.clone(),
                        pad: pad.clone(),
                        layer: 0,
                    }..,
                )
                .next()
                .and_then(|(k, it)| match k {
                    Key::Pad { occ: o, pad: p, .. } if o == occ && p == pad => it.net.clone(),
                    _ => None,
                }),
            Key::ViaDrill(id) => {
                items
                    .range(Key::Via(id.clone(), 0)..)
                    .next()
                    .and_then(|(k, it)| match k {
                        Key::Via(v, _) if v == id => it.net.clone(),
                        _ => None,
                    })
            }
            k => items.get(k).and_then(|it| it.net.clone()),
        }
    }

    fn extras(&self) -> Vec<(Item<RouteKey>, Kind)> {
        let mut out = Vec::new();
        let opts = BodyOptions::default();
        for (key, h) in &self.check.conn.built.layout.holes {
            let body = h.shape.body();
            let kind = match key {
                Key::ViaDrill(_) => Kind::ViaHole,
                Key::PadDrill { .. } if h.plated => Kind::PadHole,
                _ => Kind::Npth,
            };
            let net = if h.plated {
                self.claimed(key).and_then(|n| self.net(&n))
            } else {
                None
            };
            for layer in h.span.0..=h.span.1 {
                out.push((
                    Item {
                        key: RouteKey::Copper(key.clone()),
                        net,
                        layer,
                        body: body.clone(),
                        fixed: true,
                        blocks: Blocks::All,
                    },
                    kind,
                ));
            }
        }
        let shapes = &self.check.shapes;
        for k in &shapes.keepouts {
            use crate::footprint::Keep;
            // What it keeps (#1231): a keepout of vias alone lets tracks
            // through, and one of tracks alone lets vias in.
            let (copper, tracks, vias) = (
                k.keeps.contains(&Keep::Copper),
                k.keeps.contains(&Keep::Tracks),
                k.keeps.contains(&Keep::Vias),
            );
            let blocks = match (copper || (tracks && vias), tracks, vias) {
                (true, _, _) => Blocks::All,
                (false, true, false) => Blocks::Tracks,
                (false, false, true) => Blocks::Vias,
                _ => continue,
            };
            let body = Body::of_shape(&k.shape, &opts);
            for &layer in &k.layers {
                out.push((
                    Item {
                        key: RouteKey::Keepout(k.reference.clone()),
                        net: None,
                        layer,
                        body: body.clone(),
                        fixed: true,
                        blocks,
                    },
                    Kind::Keepout,
                ));
            }
        }
        let edge = Body::of_shape(&shapes.edges, &opts);
        if !edge.is_empty() {
            for layer in 0..self.copper_layers {
                out.push((
                    Item {
                        key: RouteKey::Edge,
                        net: None,
                        layer,
                        body: edge.clone(),
                        fixed: true,
                        blocks: Blocks::All,
                    },
                    Kind::Edge,
                ));
            }
        }
        out
    }

    fn kind_of(&self, key: &RouteKey) -> Kind {
        match key {
            RouteKey::Copper(Key::ViaDrill(_)) => Kind::ViaHole,
            RouteKey::Copper(Key::PadDrill { .. }) => Kind::PadHole,
            RouteKey::Copper(Key::Hole(_)) => Kind::Npth,
            RouteKey::Copper(_) => Kind::Copper,
            RouteKey::Keepout(_) => Kind::Keepout,
            RouteKey::Edge => Kind::Edge,
        }
    }

    /// The board reference an obstacle prints by.
    pub fn reference(&self, key: &RouteKey) -> String {
        match key {
            RouteKey::Copper(k) => self.check.conn.built.reference(k),
            RouteKey::Keepout(r) => r.clone(),
            RouteKey::Edge => format!("{}:edge", self.check.conn.built.board),
        }
    }
}

impl Obstacles<RouteKey> for RouteWorld<'_> {
    fn near(&self, layer: usize, body: &Body, d: Nm) -> Vec<Item<RouteKey>> {
        let copper = &self.check.conn.copper;
        let mut out: Vec<Item<RouteKey>> = copper
            .bodies()
            .near_body(layer, body, d)
            .into_iter()
            // Pours refill round new copper: never an obstacle.
            .filter(|n| !matches!(n.key, Key::Pour { .. }))
            .filter_map(|n| {
                let b = copper.bodies().body(&n.key)?.clone();
                let net = copper
                    .item(&n.key)
                    .and_then(|it| it.net.as_deref())
                    .and_then(|x| self.net(x));
                Some(Item {
                    key: RouteKey::Copper(n.key),
                    net,
                    layer,
                    body: b,
                    fixed: true,
                    blocks: Blocks::All,
                })
            })
            .collect();
        for (it, _) in &self.extra {
            if it.layer == layer && measure::within(body, &it.body, d) != Verdict::No {
                out.push(it.clone());
            }
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }
}

impl Clearances<RouteKey> for RouteWorld<'_> {
    fn need(&self, net: u32, other: &Item<RouteKey>, layer: usize) -> Nm {
        let rules = &self.check.rules;
        let mine = self.name(net);
        let inner = layer > 0 && layer + 1 < self.copper_layers;
        let p = &self.check.preset;
        let hole = |floor: Nm| -> Nm {
            rules
                .hole_clearance(mine)
                .map_or(floor, |r| r.value.max(floor))
        };
        match self.kind_of(&other.key) {
            Kind::Copper => {
                let theirs: Vec<&str> = other.net.and_then(|n| self.name(n)).into_iter().collect();
                let ours: Vec<&str> = mine.into_iter().collect();
                rules.pair_clearance(&ours, &theirs).value
            }
            Kind::ViaHole => hole(if inner {
                p.inner_via_hole_clearance_nm
                    .unwrap_or(p.via_hole_clearance_nm)
            } else {
                p.via_hole_clearance_nm
            }),
            Kind::PadHole => hole(if inner {
                p.inner_pth_hole_clearance_nm
                    .unwrap_or(p.pth_hole_clearance_nm)
            } else {
                p.pth_hole_clearance_nm
            }),
            Kind::Npth => hole(p.npth_hole_clearance_nm),
            Kind::Keepout => 0,
            Kind::Edge => rules.edge_clearance(mine).value,
        }
    }

    fn reach(&self) -> Nm {
        let p = &self.check.preset;
        [
            self.check.rules.widest_clearance(),
            p.via_hole_clearance_nm,
            p.pth_hole_clearance_nm,
            p.npth_hole_clearance_nm,
            p.inner_via_hole_clearance_nm.unwrap_or(0),
            p.inner_pth_hole_clearance_nm.unwrap_or(0),
            self.check.rules.edge_clearance(None).value,
        ]
        .into_iter()
        .chain(self.names.iter().map(|n| {
            self.check
                .rules
                .hole_clearance(Some(n))
                .map_or(0, |r| r.value)
                .max(self.check.rules.edge_clearance(Some(n)).value)
        }))
        .max()
        .unwrap_or(0)
    }
}
