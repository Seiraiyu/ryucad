//! The route world over a board's check (ryueda 8.A, design 1036): what
//! `ryu-route` sees of a board. Other nets' copper and drills, keepouts
//! that keep tracks or vias, and the outline's edge are obstacles; pours
//! aren't (they refill round new copper). Clearances are the board's
//! resolved rules, as DRC applies them.

use std::collections::BTreeMap;

use ryu_board::geom::{Edge, Nm, Point};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_route::world::{Blocks, Clearances, Item, Movable, Obstacles};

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
    /// Whether other nets' unlocked tracks and vias may be shoved
    /// (ryueda 8.B).
    shoving: bool,
    /// The shapes' tracks and vias by ID, built when a shove first asks.
    by_id: std::cell::OnceCell<(BTreeMap<String, usize>, BTreeMap<String, usize>)>,
}

/// A track shape's stroke edges.
fn stroke_edges(s: &ryu_board::shape::Shape) -> Vec<Edge> {
    match s.parts.first().map(|p| &p.piece) {
        Some(ryu_board::shape::Piece::Stroke(st)) => st.path.clone(),
        _ => Vec::new(),
    }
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
            shoving: false,
            by_id: std::cell::OnceCell::new(),
        };
        w.extra = w.extras();
        w
    }

    /// The same world with other nets' unlocked tracks and vias movable
    /// (ryueda 8.B's shove).
    pub fn shoving(mut self, on: bool) -> Self {
        self.shoving = on;
        self
    }

    fn ids(&self) -> &(BTreeMap<String, usize>, BTreeMap<String, usize>) {
        self.by_id.get_or_init(|| {
            let s = &self.check.shapes;
            (
                s.tracks
                    .iter()
                    .enumerate()
                    .map(|(i, t)| (t.id.to_string(), i))
                    .collect(),
                s.vias
                    .iter()
                    .enumerate()
                    .map(|(i, v)| (v.id.to_string(), i))
                    .collect(),
            )
        })
    }

    /// Whether a pad is a surface pad: on one outer side only (#1475).
    pub fn surface(&self, occ: &str, pad: &str) -> bool {
        self.check
            .shapes
            .pads
            .iter()
            .find(|x| x.occurrence == occ && x.pad == pad)
            .is_some_and(|x| !x.inner && x.top != x.bottom)
    }

    fn track_info(&self, id: &str) -> Option<&super::shapes::TrackInfo> {
        self.ids().0.get(id).map(|&i| &self.check.shapes.tracks[i])
    }

    fn via_info(&self, id: &str) -> Option<&super::shapes::ViaInfo> {
        self.ids().1.get(id).map(|&i| &self.check.shapes.vias[i])
    }

    /// Tracks of `net` with an end at `at` on a layer of `span`, locked
    /// or not.
    fn ending_at(
        &self,
        net: &str,
        at: Point,
        span: (usize, usize),
    ) -> Vec<&super::shapes::TrackInfo> {
        let copper = &self.check.conn.copper;
        let probe = Body::stroke(at, at, 0);
        let mut out: Vec<&super::shapes::TrackInfo> = Vec::new();
        for l in span.0..=span.1 {
            for n in copper.bodies().near_body(l, &probe, 0) {
                let Key::Track(id) = &n.key else { continue };
                let Some(t) = self.track_info(id) else {
                    continue;
                };
                let edges = stroke_edges(&t.shape);
                let ends = [edges.first().map(Edge::start), edges.last().map(Edge::end)];
                if t.net == net && ends.contains(&Some(at)) && !out.iter().any(|x| x.id == t.id) {
                    out.push(t);
                }
            }
        }
        out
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
                let key = RouteKey::Copper(n.key);
                Some(Item {
                    fixed: !(self.shoving && self.movable(&key).is_some()),
                    key,
                    net,
                    layer,
                    body: b,
                    blocks: Blocks::All,
                })
            })
            .collect();
        for (it, kind) in &self.extra {
            if it.layer == layer && measure::within(body, &it.body, d) != Verdict::No {
                let mut it = it.clone();
                // A via's drill moves with its via.
                if *kind == Kind::ViaHole && self.shoving {
                    it.fixed = self.movable(&it.key).is_none();
                }
                out.push(it);
            }
        }
        out.sort_by(|a, b| a.key.cmp(&b.key));
        out
    }

    fn movable(&self, key: &RouteKey) -> Option<Movable<RouteKey>> {
        if !self.shoving {
            return None;
        }
        let n = self.copper_layers;
        match key {
            RouteKey::Copper(Key::Track(id)) => {
                let t = self.track_info(id).filter(|t| !t.locked)?;
                let (pts, radius) = ryu_route::corner::unround(&stroke_edges(&t.shape))?;
                Some(Movable::Track {
                    key: RouteKey::Copper(Key::Track(id.clone())),
                    net: self.net(&t.net)?,
                    layer: t.layer.index(n)?,
                    pts,
                    width: t.width_nm,
                    radius,
                })
            }
            RouteKey::Copper(Key::Via(id, _)) | RouteKey::Copper(Key::ViaDrill(id)) => {
                let v = self.via_info(id).filter(|v| !v.locked)?;
                // A locked track ending on it holds it.
                if self
                    .ending_at(&v.net, v.at, (v.from, v.to))
                    .iter()
                    .any(|t| t.locked)
                {
                    return None;
                }
                Some(Movable::Via {
                    key: RouteKey::Copper(Key::ViaDrill(id.clone())),
                    net: self.net(&v.net)?,
                    at: v.at,
                    diameter: v.diameter_nm,
                    drill: v.drill_nm,
                    span: (v.from, v.to),
                    // Its copper per layer, 0 where it was left out
                    // (ryueda 22.B).
                    diameters: (v.from..=v.to)
                        .map(|l| {
                            if v.copper_on(l, 0).is_some() {
                                v.diameter_on(l)
                            } else {
                                0
                            }
                        })
                        .collect(),
                })
            }
            _ => None,
        }
    }

    fn attached(&self, net: u32, at: Point, span: (usize, usize)) -> Vec<Movable<RouteKey>> {
        let Some(name) = self.name(net) else {
            return Vec::new();
        };
        self.ending_at(name, at, span)
            .into_iter()
            .filter_map(|t| self.movable(&RouteKey::Copper(Key::Track(t.id.to_string()))))
            .collect()
    }

    fn items_of(&self, m: &Movable<RouteKey>) -> Vec<Item<RouteKey>> {
        match m {
            Movable::Track {
                key, net, layer, ..
            } => vec![Item {
                key: key.clone(),
                net: Some(*net),
                layer: *layer,
                body: m.body(*layer).expect("a track is on its layer"),
                fixed: false,
                blocks: Blocks::All,
            }],
            Movable::Via {
                key,
                net,
                at,
                drill,
                span,
                ..
            } => {
                let RouteKey::Copper(Key::ViaDrill(id)) = key else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                for l in span.0..=span.1 {
                    // Its copper where it has some (ryueda 22.B); its
                    // drill on every layer.
                    if let Some(body) = m.body(l) {
                        out.push(Item {
                            key: RouteKey::Copper(Key::Via(id.clone(), l as u8)),
                            net: Some(*net),
                            layer: l,
                            body,
                            fixed: false,
                            blocks: Blocks::All,
                        });
                    }
                    out.push(Item {
                        key: key.clone(),
                        net: Some(*net),
                        layer: l,
                        body: Body::stroke(*at, *at, *drill),
                        fixed: false,
                        blocks: Blocks::All,
                    });
                }
                out
            }
        }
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

    fn via_floor(&self, net: u32, other: &Item<RouteKey>, _layer: usize) -> Option<Nm> {
        let p = &self.check.preset;
        match &other.key {
            // Hole to hole, measured from the via's copper, which never lies
            // inside its drill: a disc this far off is a drill at least this
            // far off (#1475's J1/1).
            RouteKey::Copper(Key::ViaDrill(_)) => Some(p.via_hole_spacing_nm),
            RouteKey::Copper(Key::PadDrill { .. } | Key::Hole(_)) => Some(p.hole_spacing_nm),
            // A surface pad's mask opening and the gap a via keeps from it;
            // from its own net's only where the process can't fill vias.
            RouteKey::Copper(Key::Pad { occ, pad, .. }) if self.surface(occ, pad) => {
                (other.net != Some(net) || p.via_in_pad == crate::board::preset::ViaInPadOffer::None)
                    .then_some(p.mask_expansion_nm + p.mask_trace_clearance_nm)
            }
            _ => None,
        }
    }

    fn reach(&self) -> Nm {
        let p = &self.check.preset;
        [
            self.check.rules.widest_clearance(),
            p.hole_spacing_nm,
            p.via_hole_spacing_nm,
            p.mask_expansion_nm + p.mask_trace_clearance_nm,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::shapes::tests::{a_net, placed, placed_with};
    use ryu_route::world::Placing;

    fn track(net: &str, y: i64, locked: bool) -> String {
        format!(
            r#"{{"format":2,"kind":"ryueda.track","layer":"top",{}"net":"{net}","points":[[1000000,{y}],[4000000,{y}]],"width_nm":250000}}"#,
            if locked { r#""locked":true,"# } else { "" }
        )
    }

    fn probe(x: i64, y: i64) -> Body {
        Body::stroke(Point::new(x, y), Point::new(x, y), 0)
    }

    #[test]
    fn unlocked_tracks_move_only_when_shoving_and_locked_ones_never() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let (_d, p, id) = placed_with(&[
            (
                "boards/b/tracks/t1.json".into(),
                track(&net, 1_000_000, false),
            ),
            (
                "boards/b/tracks/t2.json".into(),
                track(&net, 3_000_000, true),
            ),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let t1 = RouteKey::Copper(Key::Track("t1".into()));
        let t2 = RouteKey::Copper(Key::Track("t2".into()));
        let w = RouteWorld::new(&check);
        assert!(w.movable(&t1).is_none(), "walkaround: nothing moves");
        let near = w.near(0, &probe(2_000_000, 1_000_000), 0);
        assert!(near.iter().find(|i| i.key == t1).unwrap().fixed);
        let w = RouteWorld::new(&check).shoving(true);
        let Some(Movable::Track { pts, width, .. }) = w.movable(&t1) else {
            panic!("t1 moves")
        };
        assert_eq!(
            (pts, width),
            (
                vec![
                    Point::new(1_000_000, 1_000_000),
                    Point::new(4_000_000, 1_000_000)
                ],
                250_000
            )
        );
        assert!(w.movable(&t2).is_none(), "a locked track never moves");
        let near = w.near(0, &probe(2_000_000, 1_000_000), 0);
        assert!(!near.iter().find(|i| i.key == t1).unwrap().fixed);
        let near = w.near(0, &probe(2_000_000, 3_000_000), 0);
        assert!(near.iter().find(|i| i.key == t2).unwrap().fixed);
    }

    #[test]
    fn a_keepout_of_vias_alone_blocks_vias_not_tracks() {
        let keepout = r#"{"format":1,"kind":"ryueda.keepout","contour":{"start":[0,0],"edges":[{"type":"line","to":[2000000,0]},{"type":"line","to":[2000000,2000000]},{"type":"line","to":[0,2000000]},{"type":"line","to":[0,0]}]},"layers":["all"],"keeps":["vias"]}"#;
        let (_d, p, id) = placed_with(&[("boards/b/keepouts/k1.json".into(), keepout.into())]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check);
        let k = w
            .near(0, &probe(1_000_000, 1_000_000), 0)
            .into_iter()
            .find(|i| matches!(i.key, RouteKey::Keepout(_)))
            .expect("the keepout is an obstacle");
        assert_eq!(k.blocks, Blocks::Vias);
        assert!(k.blocks.stops(Placing::Via) && !k.blocks.stops(Placing::Track));
    }

    #[test]
    fn a_vias_items_are_its_discs_and_drill_on_each_layer_and_its_tracks_follow() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let via = format!(
            r#"{{"at":[4000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
        );
        let (_d, p, id) = placed_with(&[
            ("boards/b/vias/v1.json".into(), via),
            (
                "boards/b/tracks/t1.json".into(),
                track(&net, 1_000_000, false),
            ),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check).shoving(true);
        let m = w
            .movable(&RouteKey::Copper(Key::Via("v1".into(), 0)))
            .expect("the via moves");
        assert_eq!(m.key(), &RouteKey::Copper(Key::ViaDrill("v1".into())));
        let keys: Vec<RouteKey> = w.items_of(&m).into_iter().map(|i| i.key).collect();
        assert!(keys.contains(&RouteKey::Copper(Key::Via("v1".into(), 0))));
        assert!(keys.contains(&RouteKey::Copper(Key::Via("v1".into(), 1))));
        assert!(keys.contains(&RouteKey::Copper(Key::ViaDrill("v1".into()))));
        let n = w.net(&net).unwrap();
        let tracks = w.attached(n, Point::new(4_000_000, 1_000_000), (0, 1));
        assert_eq!(tracks.len(), 1, "t1 ends on the via");
        assert_eq!(
            w.reference(m.key()),
            format!("{}:via/v1", check.conn.built.board)
        );
    }

    /// A via removing unused copper, a track of its net on the top only:
    /// its copper item on the top, none on the bottom (ryueda 22.B).
    #[test]
    fn a_vias_left_out_copper_is_no_item() {
        let (_d, p0, _) = placed();
        let net = a_net(&p0);
        let via = format!(
            r#"{{"at":[4000000,1000000],"diameter_nm":600000,"drill_nm":300000,"format":3,"kind":"ryueda.via","net":"{net}","unused":"remove"}}"#
        );
        let (_d, p, id) = placed_with(&[
            ("boards/b/vias/v1.json".into(), via),
            (
                "boards/b/tracks/t1.json".into(),
                track(&net, 1_000_000, false),
            ),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check).shoving(true);
        let m = w
            .movable(&RouteKey::Copper(Key::Via("v1".into(), 0)))
            .expect("the via moves");
        let keys: Vec<RouteKey> = w.items_of(&m).into_iter().map(|i| i.key).collect();
        assert!(keys.contains(&RouteKey::Copper(Key::Via("v1".into(), 0))));
        assert!(!keys.contains(&RouteKey::Copper(Key::Via("v1".into(), 1))));
        assert!(keys.contains(&RouteKey::Copper(Key::ViaDrill("v1".into()))));
    }
}
