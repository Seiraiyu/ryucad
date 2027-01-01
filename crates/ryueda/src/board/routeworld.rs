//! The route world over a board's check (ryueda 8.A, design 1036): what
//! `ryu-route` sees of a board. Other nets' copper and drills, keepouts
//! that keep tracks or vias, and the outline's edge are obstacles; pours
//! aren't (they refill round new copper). Clearances are the board's
//! resolved rules, as DRC applies them.

use std::collections::{BTreeMap, BTreeSet};

use ryu_board::geom::{Edge, Nm, Point};
use ryu_copper::measure::{self, Body, BodyOptions, Verdict};
use ryu_route::world::{Blocks, Clearances, Item, Movable, Obstacles, Placing};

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
    /// A part's courtyard on its side, by its owner (`<board>:<label>`;
    /// ryueda 16.E): its own nets pass, others go round.
    Courtyard(String),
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
    Courtyard,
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
    /// [`Clearances::reach`], worked out once: it reads every net's rules
    /// (ryueda 24.A: a search asked it once a cell).
    reach: std::cell::OnceCell<Nm>,
    /// The copper outside the drill of the new vias being placed (#2676):
    /// what their drills' clearance is measured from; `None` when none is.
    /// A via a shove moves brings its own.
    ring: Option<Nm>,
    /// The widest mask opening's change of any pad (ryueda 16.B).
    widest_mask: Nm,
    /// Whether courtyards are obstacles at all (ryueda 16.E): only for
    /// the point-to-point router, which asks by [`RouteWorld::courtyards`].
    with_courtyards: bool,
    /// Whether courtyards under `warn` are obstacles too (ryueda 16.E):
    /// the router's first pass; those under `forbid` always are.
    soft_courtyards: bool,
    /// Each part's `under_parts`, by its owner (ryueda 16.E).
    under: BTreeMap<String, super::rules::UnderParts>,
    /// The router numbers of the nets each part has a pad on, by owner.
    pads_of_owner: BTreeMap<String, BTreeSet<u32>>,
    /// The net being routed, whose own parts' courtyards are left out.
    routing: Option<u32>,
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
            reach: std::cell::OnceCell::new(),
            ring: None,
            widest_mask: check
                .shapes
                .pads
                .iter()
                .flat_map(|x| x.openings.mask.iter().flatten())
                .map(|c| c.change_nm)
                .fold(check.preset.mask_expansion_nm, Nm::max),
            with_courtyards: false,
            soft_courtyards: false,
            under: BTreeMap::new(),
            pads_of_owner: BTreeMap::new(),
            routing: None,
        };
        let s = &check.shapes;
        let labels = check.rules.labels();
        let owner_of: BTreeMap<&str, &str> = s
            .courtyards
            .iter()
            .map(|c| (c.occurrence.as_str(), c.owner.as_str()))
            .collect();
        for c in &s.courtyards {
            let level = check
                .rules
                .under_parts_of(&check.rules.subject_placed(&c.owner, &labels, c.bottom))
                .0;
            w.under.insert(c.owner.clone(), level);
        }
        for p in &s.pads {
            if let (Some(o), Some(n)) = (
                owner_of.get(p.occurrence.as_str()),
                p.net.as_deref().and_then(|n| w.ids.get(n)),
            ) {
                w.pads_of_owner
                    .entry((*o).to_owned())
                    .or_default()
                    .insert(*n);
            }
        }
        w.extra = w.extras();
        w
    }

    /// The same world with the courtyards of parts under `warn` as
    /// obstacles too (ryueda 16.E): the router's first pass goes round
    /// them, and only a second, without them, crosses one. Courtyards
    /// under `forbid` are obstacles either way, under `allow` never.
    pub fn courtyards(mut self, on: bool) -> Self {
        self.with_courtyards = true;
        self.soft_courtyards = on;
        self.extra = self.extras();
        self
    }

    /// [`RouteWorld::courtyards`] for a route of `net`: the courtyards of
    /// parts with a pad on it are left out, since the route starts or
    /// ends in them, and each part's `under_parts` is its level for `net`
    /// (ryueda 16.E).
    pub fn courtyards_for(mut self, on: bool, net: &str) -> Self {
        self.routing = self.net(net);
        // Each part's level for this net, as DRC resolves it: rules
        // scoped by net or net class count too (#1976 review).
        let labels = self.check.rules.labels();
        for c in &self.check.shapes.courtyards {
            let level = self
                .check
                .rules
                .under_parts_of(
                    &self
                        .check
                        .rules
                        .subject_under(&c.owner, net, &labels, c.bottom),
                )
                .0;
            self.under.insert(c.owner.clone(), level);
        }
        self.courtyards(on)
    }

    /// Whether a courtyard is one the second pass drops (ryueda 16.E):
    /// a part under `warn`.
    pub fn soft_courtyard(&self, key: &RouteKey) -> bool {
        matches!(key, RouteKey::Courtyard(o)
            if self.under.get(o) == Some(&super::rules::UnderParts::Warn))
    }

    /// Whether the board has a part under `warn`, which a second pass
    /// may cross (ryueda 16.E).
    pub fn has_soft_courtyards(&self) -> bool {
        self.under
            .values()
            .any(|u| *u == super::rules::UnderParts::Warn)
    }

    /// Whether a route's runs touch the courtyard of a part under `warn`
    /// on its side, but for the parts whose nets it is on (ryueda 16.E).
    pub fn crosses_soft(&self, routed: &ryu_route::route::Routed<RouteKey>, net: u32) -> bool {
        let opts = BodyOptions::default();
        self.check.shapes.courtyards.iter().any(|c| {
            if !self.soft_courtyard(&RouteKey::Courtyard(c.owner.clone()))
                || self
                    .pads_of_owner
                    .get(&c.owner)
                    .is_some_and(|o| o.contains(&net))
            {
                return false;
            }
            let layer = if c.bottom { self.copper_layers - 1 } else { 0 };
            let yard = Body::of_shape(&c.shape, &opts);
            routed.runs.iter().filter(|r| r.layer == layer).any(|r| {
                measure::touches(&yard, &ryu_route::world::stroke_body(&r.edges, r.width))
                    != Verdict::No
            })
        })
    }

    /// A surface pad's mask opening's change on `layer`'s side (ryueda
    /// 16.B), else the preset's.
    fn mask_change(&self, occ: &str, pad: &str, layer: usize) -> Nm {
        let side = usize::from(layer != 0);
        self.check
            .shapes
            .pads
            .iter()
            .find(|x| x.occurrence == occ && x.pad == pad)
            .and_then(|x| x.openings.mask[side].as_ref().map(|c| c.change_nm))
            .unwrap_or(self.check.preset.mask_expansion_nm)
    }

    /// The same world with other nets' unlocked tracks and vias movable
    /// (ryueda 8.B's shove).
    pub fn shoving(mut self, on: bool) -> Self {
        self.shoving = on;
        self
    }

    /// The same world for a caller that places vias of `via` (#2676): such
    /// a via's drill keeps its hole clearance from other nets' copper too.
    pub fn placing_vias(mut self, via: &super::rules::ViaRule) -> Self {
        // Rounded down, so the drill never comes nearer than its rule.
        self.ring = Some((via.diameter_nm - via.drill_nm) / 2);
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
        for c in shapes.courtyards.iter().filter(|_| self.with_courtyards) {
            use super::rules::UnderParts;
            match self.under.get(&c.owner) {
                Some(UnderParts::Forbid) => {}
                Some(UnderParts::Warn) if self.soft_courtyards => {}
                _ => continue,
            }
            if self.routing.is_some_and(|n| {
                self.pads_of_owner
                    .get(&c.owner)
                    .is_some_and(|o| o.contains(&n))
            }) {
                continue;
            }
            let layer = if c.bottom { self.copper_layers - 1 } else { 0 };
            out.push((
                Item {
                    key: RouteKey::Courtyard(c.owner.clone()),
                    net: None,
                    layer,
                    body: Body::of_shape(&c.shape, &opts),
                    fixed: true,
                    blocks: Blocks::All,
                },
                Kind::Courtyard,
            ));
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
            // An unplated pad's drill keeps its own clearance, as DRC
            // judges it (ryueda 27.D, #1999).
            RouteKey::Copper(k @ Key::PadDrill { .. })
                if (self.check.conn.built.layout.holes.get(k)).is_none_or(|h| h.plated) =>
            {
                Kind::PadHole
            }
            RouteKey::Copper(Key::PadDrill { .. } | Key::Hole(_)) => Kind::Npth,
            RouteKey::Copper(_) => Kind::Copper,
            RouteKey::Keepout(_) => Kind::Keepout,
            RouteKey::Edge => Kind::Edge,
            RouteKey::Courtyard(_) => Kind::Courtyard,
        }
    }

    /// The board reference an obstacle prints by.
    pub fn reference(&self, key: &RouteKey) -> String {
        match key {
            RouteKey::Copper(k) => self.check.conn.built.reference(k),
            RouteKey::Keepout(r) | RouteKey::Courtyard(r) => r.clone(),
            RouteKey::Edge => format!("{}:edge", self.check.conn.built.board),
        }
    }

    /// What a track of `net` keeps from `key` on `layer` and where that
    /// comes from (ryueda 27.D, #1999): `value`, as [`Clearances::need`]
    /// gave it, by its rule.
    pub(crate) fn need_by(
        &self,
        net: u32,
        key: &RouteKey,
        layer: usize,
        value: Nm,
    ) -> super::rules::Resolved {
        use super::preset::HoleKind;
        use crate::query::Kind as QKind;
        let rules = &self.check.rules;
        let mine = self.name(net);
        let hole = |k: HoleKind| {
            let of = |what| self.hole_rule(net, what, k, Some(key), layer);
            let (t, v) = (of(QKind::Track), of(QKind::Via));
            // The one that gave `value`, a track's where both did.
            if t.value == value || v.value != value {
                t
            } else {
                v
            }
        };
        let mut r = match (self.kind_of(key), key) {
            (Kind::Copper, RouteKey::Copper(k)) => {
                let mut me = rules.subject_net(mine);
                me.kind = Some(crate::query::Kind::Track);
                me.layer = (self.check.conn.built.layer_name(layer)).strip_prefix("copper.");
                let them = crate::board::drc::subject_of(&self.check.conn, rules, k, layer);
                rules.pair_need(&me, &them)
            }
            (Kind::ViaHole, _) => hole(HoleKind::Via),
            (Kind::PadHole, _) => hole(HoleKind::Pth),
            (Kind::Npth, _) => hole(HoleKind::Npth),
            (Kind::Edge, _) => rules.edge_clearance(mine),
            _ => super::rules::Resolved {
                value,
                source: "ryueda".into(),
            },
        };
        r.value = value;
        r
    }

    /// What a hole and copper keep from each other on `layer`, one being
    /// placed on `net` as a `what`, the other `key`: the floor of the
    /// hole's kind, or the wider rule of the two (ryueda 29), as DRC judges
    /// the gap. `what` is a track or a via beside the hole `key`, and a hole
    /// where it is a new drill beside the copper `key`.
    fn hole_rule(
        &self,
        net: u32,
        what: crate::query::Kind,
        kind: super::preset::HoleKind,
        key: Option<&RouteKey>,
        layer: usize,
    ) -> super::rules::Resolved {
        let rules = &self.check.rules;
        let inner = layer > 0 && layer + 1 < self.copper_layers;
        if !rules.has_hole_rules() {
            return super::drc::hole_need(rules, kind, inner, &[]);
        }
        let mut me = rules.subject_net(self.name(net));
        me.kind = Some(what);
        me.layer = (self.check.conn.built.layer_name(layer)).strip_prefix("copper.");
        let mut of = vec![me];
        if let Some(RouteKey::Copper(k)) = key {
            of.push(crate::board::drc::subject_of(
                &self.check.conn,
                rules,
                k,
                layer,
            ));
        }
        super::drc::hole_need(rules, kind, inner, &of)
    }

    /// What a track or via of `net` keeps from another net's copper `other`
    /// on `layer`, by the pair's subjects.
    fn copper_need(&self, net: u32, placing: Placing, other: &Item<RouteKey>, layer: usize) -> Nm {
        let RouteKey::Copper(k) = &other.key else {
            return 0;
        };
        let rules = &self.check.rules;
        let mut me = rules.subject_net(self.name(net));
        me.kind = Some(query_kind(placing));
        me.layer = (self.check.conn.built.layer_name(layer)).strip_prefix("copper.");
        let them = crate::board::drc::subject_of(&self.check.conn, rules, k, layer);
        rules.pair_need(&me, &them).value
    }

    /// A side of a gap as a person names it (ryueda 23.D): a drill as its
    /// owner's `#hole` (`J11/@p5#hole`), anything else by its reference.
    pub fn side(&self, key: &RouteKey) -> String {
        match key {
            RouteKey::Copper(Key::PadDrill { .. } | Key::ViaDrill(_)) => {
                format!("{}#hole", self.reference(key))
            }
            _ => self.reference(key),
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

/// The clearance a track of net `a` and one of net `b` need side by side
/// on copper `layer` (ryueda 24.B's lanes): what [`RouteWorld`] keeps
/// between them once both are laid.
pub(crate) fn track_need(check: &BoardCheck, a: &str, b: &str, layer: usize) -> Nm {
    let rules = &check.rules;
    if !rules.by_subject() {
        return rules.pair_clearance(&[a], &[b]).value;
    }
    let on = check.conn.built.layer_name(layer).strip_prefix("copper.");
    let mut me = rules.subject_net(Some(a));
    me.kind = Some(crate::query::Kind::Track);
    me.layer = on;
    let mut them = rules.subject_net(Some(b));
    them.kind = Some(crate::query::Kind::Track);
    them.layer = on;
    rules.pair_need(&me, &them).value
}

/// What a rule's query calls copper being placed.
fn query_kind(placing: Placing) -> crate::query::Kind {
    match placing {
        Placing::Track => crate::query::Kind::Track,
        Placing::Via { .. } => crate::query::Kind::Via,
    }
}

impl Clearances<RouteKey> for RouteWorld<'_> {
    /// A part's courtyard under `warn`, which `two_pass` crosses when the
    /// first pass is refused (ryueda 16.E): a cost to the search.
    fn soft(&self, other: &Item<RouteKey>) -> bool {
        self.soft_courtyard(&other.key)
    }

    fn need(&self, net: u32, other: &Item<RouteKey>, layer: usize) -> Nm {
        use super::preset::HoleKind;
        let rules = &self.check.rules;
        let mine = self.name(net);
        let hole = |k: HoleKind| {
            let of = |p| (self.hole_rule(net, query_kind(p), k, Some(&other.key), layer)).value;
            of(Placing::Track).max(of(Placing::NEW_VIA))
        };
        match self.kind_of(&other.key) {
            // By subject (ryueda 16.A): the larger of a track's and a
            // via's need, so a caller that doesn't say which still keeps
            // both; `need_placing` says which.
            Kind::Copper if rules.by_subject() => self
                .copper_need(net, Placing::Track, other, layer)
                .max(self.copper_need(net, Placing::NEW_VIA, other, layer)),
            Kind::Copper => {
                let theirs: Vec<&str> = other.net.and_then(|n| self.name(n)).into_iter().collect();
                let ours: Vec<&str> = mine.into_iter().collect();
                rules.pair_clearance(&ours, &theirs).value
            }
            Kind::ViaHole => hole(HoleKind::Via),
            Kind::PadHole => hole(HoleKind::Pth),
            Kind::Npth => hole(HoleKind::Npth),
            // Must not be touched at all: closer than 1 nm. A need of 0
            // asked `measure::closer` for nothing (it answers No for any
            // distance under 0), so the walkaround walked straight through
            // a tracks keepout and only DRC refused the route.
            Kind::Keepout => 1,
            Kind::Edge => rules.edge_clearance(mine).value,
            // A part's own nets pass under it (ryueda 16.E); others must
            // not touch its courtyard, as for a keepout.
            Kind::Courtyard => match &other.key {
                RouteKey::Courtyard(o)
                    if self.pads_of_owner.get(o).is_some_and(|n| n.contains(&net)) =>
                {
                    0
                }
                _ => 1,
            },
        }
    }

    fn need_placing(&self, net: u32, placing: Placing, other: &Item<RouteKey>, layer: usize) -> Nm {
        use super::preset::HoleKind;
        let hole = match self.kind_of(&other.key) {
            Kind::ViaHole => Some(HoleKind::Via),
            Kind::PadHole => Some(HoleKind::Pth),
            Kind::Npth => Some(HoleKind::Npth),
            _ => None,
        };
        if let Some(h) = hole {
            return (self.hole_rule(net, query_kind(placing), h, Some(&other.key), layer)).value;
        }
        if self.kind_of(&other.key) != Kind::Copper {
            return self.need(net, other, layer);
        }
        let copper = if self.check.rules.by_subject() {
            self.copper_need(net, placing, other, layer)
        } else {
            self.need(net, other, layer)
        };
        let ring = match placing {
            Placing::Track => None,
            Placing::Via { ring } => ring.or(self.ring),
        };
        let Some(ring) = ring else { return copper };
        // The via's drill to this copper, as DRC judges it, seen from the
        // via's own copper (#2676). To DRC a drill is a hole, not a via.
        let hole = crate::query::Kind::Hole;
        let drill = self.hole_rule(net, hole, HoleKind::Via, Some(&other.key), layer);
        copper.max(drill.value - ring)
    }

    /// A hole by the rule of the route's net alone, whatever is placed and on
    /// whichever layer: the track's own or the hole's may be wider, and a
    /// path found by this is held to them all the same.
    fn lesser(&self, net: u32, placing: Placing, other: &Item<RouteKey>, layer: usize) -> Nm {
        use super::preset::HoleKind;
        let full = self.need_placing(net, placing, other, layer);
        let kind = match self.kind_of(&other.key) {
            Kind::ViaHole => HoleKind::Via,
            Kind::PadHole => HoleKind::Pth,
            Kind::Npth => HoleKind::Npth,
            // A via by its copper, its drill left to the full need.
            Kind::Copper if matches!(placing, Placing::Via { .. }) => {
                return if self.check.rules.by_subject() {
                    self.copper_need(net, placing, other, layer)
                } else {
                    self.need(net, other, layer)
                };
            }
            _ => return full,
        };
        let rules = &self.check.rules;
        let inner = layer > 0 && layer + 1 < self.copper_layers;
        let floor = super::drc::hole_need(rules, kind, inner, &[]).value;
        let of_net = rules.hole_clearance(self.name(net)).map_or(0, |r| r.value);
        floor.max(of_net).min(full)
    }

    fn has_lesser(&self) -> bool {
        self.check.rules.has_hole_rules()
    }

    fn via_floor(&self, net: u32, other: &Item<RouteKey>, layer: usize) -> Option<Nm> {
        let p = &self.check.preset;
        match &other.key {
            // Hole to hole, measured from the via's copper, which never lies
            // inside its drill: a disc this far off is a drill at least this
            // far off (#1475's J1/1).
            RouteKey::Copper(Key::ViaDrill(_)) => Some(p.via_hole_spacing_nm),
            RouteKey::Copper(Key::PadDrill { .. } | Key::Hole(_)) => Some(p.hole_spacing_nm),
            // A surface pad's mask opening and the gap a via keeps from it.
            RouteKey::Copper(k @ Key::Pad { occ, pad, .. }) if self.surface(occ, pad) => {
                let gap = self.mask_change(occ, pad, layer) + p.mask_trace_clearance_nm;
                if other.net != Some(net) {
                    return Some(gap);
                }
                // Its own net's pad: where the pad's via_in_pad rule
                // (ryueda 16.A) is `allowed` a via may lie anywhere on it;
                // otherwise the floor is the larger of 3p2's gap and the
                // same-net spacing DRC judges. Under `filled` only a via
                // wholly in the pad passes DRC, and a legaliser looking for
                // the nearest free point would land one across its edge,
                // so it keeps off the pad as under `forbidden`; a via put
                // wholly in the pad by hand (or `fanout --via-in-pad`) is
                // DRC's to pass.
                let rules = &self.check.rules;
                let them = crate::board::drc::subject_of(&self.check.conn, rules, k, layer);
                if rules.via_in_pad_of(&them).0 == crate::board::rules::ViaInPad::Allowed {
                    return None;
                }
                let mut me = rules.subject_net(them.net);
                me.kind = Some(crate::query::Kind::Via);
                me.layer = them.layer;
                Some(
                    rules
                        .same_net_need(&me, &them)
                        .map_or(gap, |r| r.value.max(gap)),
                )
            }
            // Its own net's other copper, where a same-net spacing asks.
            RouteKey::Copper(k @ (Key::Via(..) | Key::Pad { .. } | Key::Track(_)))
                if other.net == Some(net) =>
            {
                let rules = &self.check.rules;
                let them = crate::board::drc::subject_of(&self.check.conn, rules, k, layer);
                let mut me = rules.subject_net(them.net);
                me.kind = Some(crate::query::Kind::Via);
                me.layer = them.layer;
                rules.same_net_need(&me, &them).map(|r| r.value)
            }
            _ => None,
        }
    }

    fn reach(&self) -> Nm {
        *self.reach.get_or_init(|| self.reach_now())
    }
}

impl RouteWorld<'_> {
    /// The farthest any clearance reaches: what [`Clearances::reach`]
    /// caches.
    fn reach_now(&self) -> Nm {
        // Any hole's own rule asks it of what comes near (ryueda 29).
        self.lane_reach()
            .max(self.check.rules.widest_hole_clearance())
    }

    /// [`RouteWorld::reach_now`] but for hole rules no whole net has (a
    /// kind's, a layer's, a room's): what a search spaces its lanes by.
    /// Such a rule asks nothing of most of a route, and lanes as far apart
    /// as it asks miss the short ways (#2865).
    pub(crate) fn lane_reach(&self) -> Nm {
        let p = &self.check.preset;
        [
            self.check.rules.widest_clearance(),
            self.check.rules.widest_same_net(),
            p.hole_spacing_nm,
            p.via_hole_spacing_nm,
            self.widest_mask + p.mask_trace_clearance_nm,
            p.via_hole_clearance_nm,
            p.pth_hole_clearance_nm,
            p.npth_hole_clearance_nm,
            p.inner_via_hole_clearance_nm.unwrap_or(0),
            p.inner_pth_hole_clearance_nm.unwrap_or(0),
            self.check.rules.edge_clearance(None).value,
        ]
        .into_iter()
        .chain(self.names.iter().map(|n| {
            let rules = &self.check.rules;
            (rules.hole_clearance(Some(n)).map_or(0, |r| r.value))
                .max(rules.edge_clearance(Some(n)).value)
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

    /// The surface pad item under a point on the top copper.
    fn pad_item(w: &RouteWorld, x: i64, y: i64) -> Item<RouteKey> {
        w.near(0, &probe(x, y), 0)
            .into_iter()
            .find(|i| matches!(&i.key, RouteKey::Copper(Key::Pad { .. })))
            .unwrap()
    }

    /// `placed()`'s check with its first part's courtyard grown to 6 mm
    /// square, so a track can cross it 2 mm from its pads.
    fn grown(p: &crate::project::Project, id: &crate::id::Id) -> crate::board::drc::BoardCheck {
        let mut check = crate::board::drc::check(p, &p.boards[id]).unwrap();
        let s = std::sync::Arc::make_mut(&mut check.shapes);
        let r = s.courtyards[0].shape.bounds().unwrap();
        let at = Point::new((r.min.x + r.max.x) / 2, (r.min.y + r.max.y) / 2);
        s.courtyards[0].shape = crate::board::testing::rect(at, 6_000_000, 6_000_000);
        check
    }

    #[allow(clippy::result_large_err)]
    /// A new net routed straight across `c`'s courtyard, 2 mm above its
    /// centre and 1.5 mm past its sides, on the top, walking round.
    fn across(
        w: &RouteWorld,
        c: &crate::board::shapes::CourtyardInfo,
    ) -> Result<ryu_route::route::Routed<RouteKey>, ryu_route::walk::Refusal<RouteKey>> {
        let r = c.shape.bounds().unwrap();
        let y = (r.min.y + r.max.y) / 2 + 2_000_000;
        let ask = ryu_route::route::Ask {
            net: w.net_or_new("sig_16e"),
            from: Point::new(r.min.x - 1_500_000, y),
            to: Point::new(r.max.x + 1_500_000, y),
            layer: 0,
            steps: vec![],
            corners: ryu_route::leg::Corners::Deg45,
            posture: ryu_route::leg::Posture::Straight,
            radius: 0,
            width: vec![150_000; w.copper_layers],
            via_diameter: 600_000,
            grid: super::super::routecmd::ROUTING_GRID_NM,
            via_search: super::super::routecmd::VIA_SEARCH_NM,
            sides: Vec::new(),
            detour_factor: super::super::routecmd::DETOUR_FACTOR,
            mode: ryu_route::route::Mode::Walkaround,
            caps: ryu_route::shove::Caps::DEFAULT,
            via_prefer: None,
        };
        ryu_route::route::route(&ask, w, w)
    }

    /// Whether a route's runs touch a courtyard.
    fn crosses(
        routed: &ryu_route::route::Routed<RouteKey>,
        c: &crate::board::shapes::CourtyardInfo,
    ) -> bool {
        let opts = BodyOptions::default();
        let yard = Body::of_shape(&c.shape, &opts);
        routed.runs.iter().any(|run| {
            measure::touches(&yard, &ryu_route::world::stroke_body(&run.edges, 150_000))
                != Verdict::No
        })
    }

    /// Review of #2718: what a route keeps from copper with no net is what
    /// DRC judges it by, for a rule scoped by a part, its footprint,
    /// category or room too, so a fresh route never breaks one.
    #[test]
    fn a_fresh_route_clears_copper_with_no_net_as_drc_asks() {
        use crate::board::testing::{MM, UM, board, rules_for_u1, scopes_of_u1};
        use crate::board::{connect::connect, drc, file::CopperLayer, shapes::BoardShapes};
        let (_d, p, id) = placed();
        let mut check = drc::check(&p, &p.boards[&id]).unwrap();
        let mut s = board(40 * MM, 20 * MM);
        // Off the line between the pads, so one way round is shorter.
        s.smd("r1", "1", (5 * MM, 10 * MM), (MM, MM), Some("sig"))
            .smd("r1", "2", (35 * MM, 10 * MM), (MM, MM), Some("sig"))
            .copper_graphic("u1", "g1", 0, (15 * MM, 9_800 * UM), (MM, MM))
            .smd("u1", "1", (25 * MM, 9_800 * UM), (MM, MM), None);
        s.id = "b".into();
        check.shapes = std::sync::Arc::new(s.clone());
        check.conn = std::sync::Arc::new(connect("b", &s));
        let bodies = [&s.copper_graphics[0].shape, &s.pads[2].copper]
            .map(|x| Body::of_shape(x, &BodyOptions::default()));
        for scope in scopes_of_u1() {
            check.rules = rules_for_u1(&scope, 1_500 * UM);
            let w = RouteWorld::new(&check);
            let sig = w.net("sig").unwrap();
            let logo = (w.near(0, &probe(15 * MM, 10 * MM), 0).into_iter())
                .find(|i| matches!(&i.key, RouteKey::Copper(Key::Graphic { .. })))
                .unwrap();
            for placing in [Placing::Track, Placing::NEW_VIA] {
                assert_eq!(
                    w.need_placing(sig, placing, &logo, 0),
                    1_500 * UM,
                    "{scope}"
                );
            }
            let ask = ryu_route::route::Ask {
                net: sig,
                from: Point::new(5 * MM, 10 * MM),
                to: Point::new(35 * MM, 10 * MM),
                layer: 0,
                steps: vec![],
                corners: ryu_route::leg::Corners::Deg45,
                posture: ryu_route::leg::Posture::Straight,
                radius: 0,
                width: vec![150_000; w.copper_layers],
                via_diameter: 600_000,
                grid: super::super::routecmd::ROUTING_GRID_NM,
                via_search: super::super::routecmd::VIA_SEARCH_NM,
                sides: Vec::new(),
                detour_factor: super::super::routecmd::DETOUR_FACTOR,
                mode: ryu_route::route::Mode::Walkaround,
                caps: ryu_route::shove::Caps::DEFAULT,
                via_prefer: None,
            };
            let routed = ryu_route::route::route(&ask, &w, &w)
                .unwrap_or_else(|e| panic!("{scope}: no route: {e:?}"));
            let mut laid = s.clone();
            for (i, run) in routed.runs.iter().enumerate() {
                let pts: Vec<_> = run.pts.iter().map(|p| (p.x, p.y)).collect();
                laid.track(&format!("t{i}"), "sig", CopperLayer::Top, run.width, &pts);
            }
            let judged =
                |s: &BoardShapes| drc::clearance(&connect("b", s), &check.rules, drc::Scope::All);
            assert!(judged(&laid).is_empty(), "{scope} {:?}", judged(&laid));
            // The logo is kept off by the rule, not by luck.
            let near = (laid.tracks.iter())
                .map(|t| Body::of_shape(&t.shape, &BodyOptions::default()))
                .filter_map(|t| measure::distance(&t, &bodies[0]).map(|d| d.nm))
                .min()
                .unwrap();
            assert!(near >= 1_500 * UM, "{scope} {near}");
            // Straight across, DRC says so.
            let mut across = s.clone();
            let straight = [(5 * MM, 10 * MM + 700 * UM), (35 * MM, 10 * MM + 700 * UM)];
            across.track("t", "sig", CopperLayer::Top, 150_000, &straight);
            assert!(!judged(&across).is_empty(), "{scope}");
        }
    }

    /// ryueda 16.E: the first pass goes round a part's courtyard, and
    /// without courtyards the same route runs straight under it.
    #[test]
    fn a_route_goes_round_a_foreign_part_when_it_can() {
        let (_d, p, id) = placed();
        let check = grown(&p, &id);
        let c = &check.shapes.courtyards[0];
        let hard = RouteWorld::new(&check).courtyards(false);
        assert!(
            crosses(&across(&hard, c).unwrap(), c),
            "the test needs a straight crossing"
        );
        let soft = RouteWorld::new(&check).courtyards(true);
        let routed = across(&soft, c).unwrap();
        assert!(!crosses(&routed, c), "it went round");
        assert!(soft.soft_courtyard(&RouteKey::Courtyard(c.owner.clone())));
    }

    /// ryueda 16.E: a part's own nets pass its courtyard, others must not
    /// touch it; under `forbid` it is an obstacle with courtyards off too.
    #[test]
    fn a_courtyard_lets_its_parts_nets_through_and_forbid_is_hard() {
        let (_d, p, id) = placed();
        let check = grown(&p, &id);
        let c = &check.shapes.courtyards[0];
        let own = check
            .shapes
            .pads
            .iter()
            .find(|x| x.occurrence == c.occurrence && x.net.is_some())
            .and_then(|x| x.net.clone())
            .expect("a pad on a net");
        let w = RouteWorld::new(&check).courtyards(true);
        let item = w
            .extra
            .iter()
            .find(|(i, _)| i.key == RouteKey::Courtyard(c.owner.clone()))
            .map(|(i, _)| i.clone())
            .expect("its courtyard");
        assert_eq!(w.need(w.net(&own).unwrap(), &item, 0), 0, "its own net");
        assert_eq!(w.need(w.net_or_new("sig_16e"), &item, 0), 1);
        // A route of the part's own net starts or ends in it: left out.
        assert!(
            !RouteWorld::new(&check)
                .courtyards_for(true, &own)
                .extra
                .iter()
                .any(|(i, _)| i.key == RouteKey::Courtyard(c.owner.clone()))
        );
        // The other routers see no courtyards at all.
        assert!(
            !RouteWorld::new(&check)
                .extra
                .iter()
                .any(|(i, _)| matches!(i.key, RouteKey::Courtyard(_)))
        );
        assert!(
            !RouteWorld::new(&check)
                .courtyards(false)
                .extra
                .iter()
                .any(|(i, _)| matches!(i.key, RouteKey::Courtyard(_))),
            "warn courtyards go in the second pass"
        );
        let rules =
            r#"{"format":3,"kind":"ryueda.board-rules","defaults":{"under_parts":"forbid"}}"#;
        let (_d, p, id) = placed_with(&[("boards/b/rules.json".into(), rules.into())]);
        let check = grown(&p, &id);
        let c = &check.shapes.courtyards[0];
        let w = RouteWorld::new(&check).courtyards(false);
        assert!(!w.soft_courtyard(&RouteKey::Courtyard(c.owner.clone())));
        let routed = across(&w, c).unwrap();
        assert!(!crosses(&routed, c), "forbid is a wall in both passes");
    }

    /// #1976 review: `forbid` scoped by net holds for a route of that
    /// net, as DRC resolves it per part and net; other nets still see a
    /// `warn` courtyard.
    #[test]
    fn a_net_scoped_forbid_is_hard_for_that_nets_route() {
        let rules = r#"{"format":3,"kind":"ryueda.board-rules","scoped":{"clk":{"priority":0,"scope":{"net":"CLK_16E"},"set":{"under_parts":"forbid"}}}}"#;
        let (_d, p, id) = placed_with(&[("boards/b/rules.json".into(), rules.into())]);
        let check = grown(&p, &id);
        let c = &check.shapes.courtyards[0];
        let key = RouteKey::Courtyard(c.owner.clone());
        let clk = RouteWorld::new(&check).courtyards_for(false, "CLK_16E");
        assert!(!clk.soft_courtyard(&key), "forbid for CLK_16E");
        assert!(
            clk.extra.iter().any(|(i, _)| i.key == key),
            "a wall in the second pass too"
        );
        let other = RouteWorld::new(&check).courtyards_for(true, "OTHER_16E");
        assert!(other.soft_courtyard(&key), "warn for any other net");
    }

    /// ryueda 16.E: a wall of courtyard across the whole board, so
    /// nothing goes round it: the second pass crosses it and says so,
    /// and under `forbid` the first refusal stands.
    #[test]
    fn a_route_crosses_a_part_only_when_nothing_else_fits() {
        use crate::board::routecmd::two_pass;
        let wall = |p: &crate::project::Project, id: &crate::id::Id| {
            let mut check = grown(p, id);
            let s = std::sync::Arc::make_mut(&mut check.shapes);
            let r = s.courtyards[0].shape.bounds().unwrap();
            let at = Point::new((r.min.x + r.max.x) / 2, 25_000_000);
            s.courtyards[0].shape = crate::board::testing::rect(at, 6_000_000, 60_000_000);
            check
        };
        let (_d, p, id) = placed();
        let check = wall(&p, &id);
        let c = &check.shapes.courtyards[0];
        let go = |w: &RouteWorld| across(w, &check.shapes.courtyards[0]).map_err(Box::new);
        assert!(
            go(&RouteWorld::new(&check).courtyards(true)).is_err(),
            "no way round"
        );
        let net = RouteWorld::new(&check).net_or_new("sig_16e");
        let (_, routed, crossed) = two_pass(
            RouteWorld::new(&check).courtyards(true),
            || RouteWorld::new(&check).courtyards(false),
            go,
            net,
        )
        .unwrap();
        assert!(crossed && crosses(&routed, c));
        let rules =
            r#"{"format":3,"kind":"ryueda.board-rules","defaults":{"under_parts":"forbid"}}"#;
        let (_d, p, id) = placed_with(&[("boards/b/rules.json".into(), rules.into())]);
        let check = wall(&p, &id);
        let go = |w: &RouteWorld| across(w, &check.shapes.courtyards[0]).map_err(Box::new);
        let net = RouteWorld::new(&check).net_or_new("sig_16e");
        let refused = two_pass(
            RouteWorld::new(&check).courtyards(true),
            || RouteWorld::new(&check).courtyards(false),
            go,
            net,
        );
        assert!(refused.is_err(), "forbid stays a wall");
    }

    /// ryueda 16.B: another net's via keeps the mask rule from the pad's
    /// opening as the rules grow it, not the preset's.
    #[test]
    fn a_vias_floor_from_another_nets_pad_follows_its_opening() {
        let (_d, p, id) = placed();
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let pad = check
            .shapes
            .pads
            .iter()
            .find(|x| {
                x.net.is_some()
                    && !x.inner
                    && x.top != x.bottom
                    && x.openings.mask[0]
                        .as_ref()
                        .is_some_and(|c| c.source.starts_with("preset:"))
            })
            .expect("a surface pad opened by the preset")
            .clone();
        let other = check
            .shapes
            .pads
            .iter()
            .filter_map(|x| x.net.as_deref())
            .find(|n| Some(*n) != pad.net.as_deref())
            .expect("another net")
            .to_owned();
        let w = RouteWorld::new(&check);
        let them = w.net(&other).unwrap();
        // jlc-2l: 1:1 openings and 0.09 mm.
        assert_eq!(
            w.via_floor(them, &pad_item(&w, pad.at.x, pad.at.y), 0),
            Some(90_000)
        );
        let part = pad
            .reference
            .split(':')
            .nth(1)
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        let rules = format!(
            r#"{{"format":3,"kind":"ryueda.board-rules","scoped":{{"grow":{{"priority":1,"scope":{{"part":"{part}"}},"set":{{"mask":{{"expansion_nm":100000}}}}}}}}}}"#
        );
        let (_d2, p2, _) = placed_with(&[("boards/b/rules.json".into(), rules)]);
        let check2 = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        let w2 = RouteWorld::new(&check2);
        let them2 = w2.net(&other).unwrap();
        assert_eq!(
            w2.via_floor(them2, &pad_item(&w2, pad.at.x, pad.at.y), 0),
            Some(190_000)
        );
    }

    /// ryueda 16.A: a via's floor from a surface pad of its own net comes
    /// from the pad's via_in_pad rule and the same-net spacing.
    #[test]
    fn a_vias_own_net_floor_follows_the_rules() {
        let (_d, p, id) = placed();
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check);
        let pad = check
            .shapes
            .pads
            .iter()
            .find(|x| x.net.is_some() && !x.inner && x.top != x.bottom)
            .expect("a surface pad");
        let net = w.net(pad.net.as_deref().unwrap()).unwrap();
        let item = pad_item(&w, pad.at.x, pad.at.y);
        // jlc-2l: the larger of 3p2.A's 0.09 mm floor and the 0.10 mm bridge.
        assert_eq!(w.via_floor(net, &item, 0), Some(100_000));
        // A rule letting vias into that part's pads: no floor from its own net.
        let part = pad
            .reference
            .split(':')
            .nth(1)
            .unwrap()
            .split('/')
            .next()
            .unwrap();
        let rules = format!(
            r#"{{"format":3,"kind":"ryueda.board-rules","scoped":{{"vip":{{"priority":1,"scope":{{"part":"{part}"}},"set":{{"via_in_pad":"allowed"}}}}}}}}"#
        );
        let (_d2, p2, _) = placed_with(&[("boards/b/rules.json".into(), rules)]);
        let check2 = crate::board::drc::check(&p2, &p2.boards[&id]).unwrap();
        let w2 = RouteWorld::new(&check2);
        let item2 = pad_item(&w2, pad.at.x, pad.at.y);
        assert_eq!(w2.via_floor(net, &item2, 0), None);
        // A raised same-net spacing raises the floor.
        let rules = r#"{"defaults":{"same_net":{"smd_pad/via":250000}},"format":3,"kind":"ryueda.board-rules"}"#;
        let (_d3, p3, _) = placed_with(&[("boards/b/rules.json".into(), rules.into())]);
        let check3 = crate::board::drc::check(&p3, &p3.boards[&id]).unwrap();
        let w3 = RouteWorld::new(&check3);
        let item3 = pad_item(&w3, pad.at.x, pad.at.y);
        assert_eq!(w3.via_floor(net, &item3, 0), Some(250_000));
    }

    /// ryueda 29: a hole's own rule is kept by another net's track, as
    /// DRC judges the gap, whichever of the two states it.
    #[test]
    fn a_route_keeps_the_holes_own_rule() {
        let (_d, p0, _) = placed();
        let theirs = a_net(&p0);
        let at = Point::new(30_000_000, 30_000_000);
        let via = format!(
            r#"{{"at":[{},{}],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{theirs}"}}"#,
            at.x, at.y
        );
        let rules = format!(
            r#"{{"format":3,"kind":"ryueda.board-rules","scoped":{{"wide":{{"priority":1,"scope":{{"net":"{theirs}"}},"set":{{"hole_clearance_nm":1000000}}}}}}}}"#
        );
        let (_d, p, id) = placed_with(&[
            ("boards/b/vias/v1.json".into(), via),
            ("boards/b/rules.json".into(), rules),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check);
        let net = w.net_or_new("sig_29");
        let drill = RouteKey::Copper(Key::ViaDrill("v1".into()));
        let item = (w.near(0, &probe(at.x, at.y), 0).into_iter())
            .find(|i| i.key == drill)
            .unwrap();
        assert_eq!(w.need(net, &item, 0), 1_000_000);
        for placing in [Placing::Track, Placing::NEW_VIA] {
            assert_eq!(w.need_placing(net, placing, &item, 0), 1_000_000);
        }
        // Said to be the rule's, and seen from as far as it asks.
        assert_eq!(w.need_by(net, &drill, 0, 1_000_000).source, "rule:wide");
        assert!(w.reach() >= 1_000_000);
        // A route past it keeps a millimetre from the hole's wall.
        let ask = ryu_route::route::Ask {
            net,
            from: Point::new(at.x - 3_000_000, at.y + 200_000),
            to: Point::new(at.x + 3_000_000, at.y + 200_000),
            layer: 0,
            steps: vec![],
            corners: ryu_route::leg::Corners::Deg45,
            posture: ryu_route::leg::Posture::Straight,
            radius: 0,
            width: vec![150_000; w.copper_layers],
            via_diameter: 600_000,
            grid: super::super::routecmd::ROUTING_GRID_NM,
            via_search: super::super::routecmd::VIA_SEARCH_NM,
            sides: Vec::new(),
            detour_factor: super::super::routecmd::DETOUR_FACTOR,
            mode: ryu_route::route::Mode::Walkaround,
            caps: ryu_route::shove::Caps::DEFAULT,
            via_prefer: None,
        };
        let routed = ryu_route::route::route(&ask, &w, &w).unwrap_or_else(|e| panic!("{e:?}"));
        for run in &routed.runs {
            let body = ryu_route::world::stroke_body(&run.edges, 150_000);
            assert_eq!(
                measure::closer(&body, &item.body, 1_000_000),
                Verdict::No,
                "{:?}",
                run.edges
            );
        }
    }

    /// #2676: a new via's drill keeps another net's hole clearance rule
    /// from that net's copper, as DRC judges the same via.
    #[test]
    fn a_new_vias_drill_keeps_the_coppers_own_rule() {
        let (_d, p0, _) = placed();
        let theirs = a_net(&p0);
        // A track along y = 30 mm, 0.1 mm to its edge.
        let track = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","net":"{theirs}","points":[[28000000,30000000],[32000000,30000000]],"width_nm":200000}}"#
        );
        let rules = format!(
            r#"{{"format":3,"kind":"ryueda.board-rules","scoped":{{"wide":{{"priority":1,"scope":{{"net":"{theirs}"}},"set":{{"hole_clearance_nm":1000000}}}}}}}}"#
        );
        let via = crate::board::rules::ViaRule {
            diameter_nm: 600_000,
            drill_nm: 300_000,
        };
        // The drill's wall is 1 mm from the track's edge at 1.25 mm.
        for (dy, fits) in [(900_000, false), (1_249_000, false), (1_250_000, true)] {
            let at = Point::new(30_000_000, 30_000_000 + dy);
            let v1 = format!(
                r#"{{"at":[{},{}],"diameter_nm":600000,"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"GND"}}"#,
                at.x, at.y
            );
            let (_d, p, id) = placed_with(&[
                ("boards/b/tracks/t1.json".into(), track.clone()),
                ("boards/b/vias/v1.json".into(), v1),
                ("boards/b/rules.json".into(), rules.clone()),
            ]);
            let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
            let bad = (check.findings.iter()).any(|f| {
                f.code == crate::error::Code::DrcHoleClearance && f.message.contains("via/v1")
            });
            assert_eq!(bad, !fits, "DRC at {dy}");
            // The router, on the same board without the via.
            let (_d, p, id) = placed_with(&[
                ("boards/b/tracks/t1.json".into(), track.clone()),
                ("boards/b/rules.json".into(), rules.clone()),
            ]);
            let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
            let w = RouteWorld::new(&check).placing_vias(&via);
            let net = w.net_or_new("GND");
            let by = ryu_route::via::via_blocker(at, 600_000, &[0], net, &w, &w);
            assert_eq!(by.is_none(), fits, "the router at {dy}: {by:?}");
            // A track has no drill, and keeps what it did.
            let t1 = (w.near(0, &probe(30_000_000, 30_000_000), 0).into_iter())
                .find(|i| w.kind_of(&i.key) == Kind::Copper)
                .unwrap();
            let plain = RouteWorld::new(&check);
            assert_eq!(
                w.need_placing(net, Placing::Track, &t1, 0),
                plain.need_placing(net, Placing::Track, &t1, 0)
            );
            assert_eq!(w.need(net, &t1, 0), plain.need(net, &t1, 0));
        }
    }

    /// A board file of one scoped rule, `scope`'s hole clearance, 1 mm.
    fn a_millimetre_from_holes(scope: &str) -> (String, String) {
        let rules = format!(
            r#"{{"format":3,"kind":"ryueda.board-rules","scoped":{{"wide":{{"priority":1,"scope":{scope},"set":{{"hole_clearance_nm":1000000}}}}}}}}"#
        );
        ("boards/b/rules.json".into(), rules)
    }

    fn via_file(id: &str, net: &str, y: i64, diameter: i64) -> (String, String) {
        let v = format!(
            r#"{{"at":[30000000,{y}],"diameter_nm":{diameter},"drill_nm":300000,"format":1,"kind":"ryueda.via","net":"{net}"}}"#
        );
        (format!("boards/b/vias/{id}.json"), v)
    }

    /// A track across x = 30 mm on top, 0.2 mm wide.
    fn track_file(net: &str, y: i64, locked: bool) -> (String, String) {
        let t = format!(
            r#"{{"format":1,"kind":"ryueda.track","layer":"top","locked":{locked},"net":"{net}","points":[[28000000,{y}],[32000000,{y}]],"width_nm":200000}}"#
        );
        ("boards/b/tracks/t1.json".into(), t)
    }

    /// Whether DRC finds a hole clearance error on a board of `files`.
    fn hole_error(files: &[(String, String)]) -> bool {
        let (_d, p, id) = placed_with(files);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        (check.findings.iter()).any(|f| f.code == crate::error::Code::DrcHoleClearance)
    }

    /// #2676: to DRC a new via's drill is a hole, and its copper a via. A
    /// rule for vias says nothing of the drill beside a track; one for
    /// holes does.
    #[test]
    fn a_new_vias_drill_is_asked_about_as_a_hole() {
        let (_d, p0, _) = placed();
        let theirs = a_net(&p0);
        let y = 30_000_000;
        for (scope, errs) in [
            (r#"{"kind":"via"}"#, false),
            (r#"{"kind":"hole"}"#, true),
            (r#"{"kind":"track"}"#, true),
            (r#"{"everything":true}"#, true),
        ] {
            let rules = a_millimetre_from_holes(scope);
            let track = track_file(&theirs, y, false);
            // The drill's wall 0.75 mm from the track, its copper 0.5 mm.
            let via = via_file("v1", "rail:gnd", y + 1_000_000, 800_000);
            assert_eq!(
                hole_error(&[track.clone(), via, rules.clone()]),
                errs,
                "{scope}"
            );
            let (_d, p, id) = placed_with(&[track, rules]);
            let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
            let w = RouteWorld::new(&check).placing_vias(&crate::board::rules::ViaRule {
                diameter_nm: 800_000,
                drill_nm: 300_000,
            });
            let at = Point::new(30_000_000, y + 1_000_000);
            let net = w.net_or_new("rail:gnd");
            let by = ryu_route::via::via_blocker(at, 800_000, &[0], net, &w, &w);
            assert_eq!(by.is_some(), errs, "{scope}: {by:?}");
        }
    }

    /// A via moved keeps its drill from another net's track by that net's
    /// rule, as `via move` asks it, whether it may push or not.
    #[test]
    fn a_moved_vias_drill_keeps_the_coppers_own_rule() {
        let (_d, p0, _) = placed();
        let theirs = a_net(&p0);
        let y = 30_000_000;
        let rules = a_millimetre_from_holes(&format!(r#"{{"net":"{theirs}"}}"#));
        let track = track_file(&theirs, y, true);
        let (_d, p, id) = placed_with(&[
            track.clone(),
            via_file("v1", "rail:gnd", y + 3_000_000, 600_000),
            rules.clone(),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let w = RouteWorld::new(&check).shoving(true);
        let was = w
            .movable(&RouteKey::Copper(Key::ViaDrill("v1".into())))
            .unwrap();
        // The drill's wall is 1 mm from the track's edge at 1.25 mm.
        for (dy, fits) in [(900_000, false), (1_249_000, false), (1_250_000, true)] {
            let moved = via_file("v1", "rail:gnd", y + dy, 600_000);
            let bad = hole_error(&[track.clone(), moved, rules.clone()]);
            assert_eq!(bad, !fits, "DRC at {dy}");
            let place = || {
                let mut now = was.clone();
                if let Movable::Via { at, .. } = &mut now {
                    at.y = y + dy;
                }
                let mut trial = ryu_route::trial::Trial::new(&w);
                let group = ryu_route::shove::move_with(&mut trial, &was, now);
                let placed: Vec<_> = (group.iter())
                    .flat_map(ryu_route::shove::pushers_of)
                    .collect();
                (trial, placed)
            };
            let (trial, placed) = place();
            let clear = ryu_route::shove::clear(&placed, &trial, &w);
            assert_eq!(clear.is_ok(), fits, "clear at {dy}: {clear:?}");
            let (mut trial, placed) = place();
            let caps = ryu_route::shove::Caps::DEFAULT;
            let shoved = ryu_route::shove::shove(placed, &mut trial, &w, caps);
            assert_eq!(shoved.is_ok(), fits, "shove at {dy}: {shoved:?}");
        }
    }

    /// A rule for vias alone never stops a track beside a hole in a shove,
    /// as DRC never fails it.
    #[test]
    fn a_shoved_track_isnt_held_to_a_rule_for_vias() {
        let (_d, p0, _) = placed();
        let theirs = a_net(&p0);
        let y = 30_000_000;
        for (scope, errs) in [
            (r#"{"kind":"via"}"#, false),
            (r#"{"kind":"track"}"#, true),
            (r#"{"everything":true}"#, true),
        ] {
            let rules = a_millimetre_from_holes(scope);
            let via = via_file("v0", &theirs, y, 600_000);
            let track = track_file("rail:gnd", y + 800_000, false);
            assert_eq!(
                hole_error(&[via.clone(), track, rules.clone()]),
                errs,
                "{scope}"
            );
            let (_d, p, id) = placed_with(&[via, rules]);
            let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
            let w = RouteWorld::new(&check).shoving(true);
            let m = Movable::Track {
                key: RouteKey::Copper(Key::Track("t1".into())),
                net: w.net_or_new("rail:gnd"),
                layer: 0,
                pts: vec![
                    Point::new(28_000_000, y + 800_000),
                    Point::new(32_000_000, y + 800_000),
                ],
                width: 200_000,
                radius: 0,
            };
            let trial = ryu_route::trial::Trial::new(&w);
            let r = ryu_route::shove::clear(&ryu_route::shove::pushers_of(&m), &trial, &w);
            assert_eq!(r.is_err(), errs, "{scope}: {r:?}");
        }
    }

    /// A via pushed for its drill's rule goes as far as its drill needs,
    /// not its copper: 1 mm from the drill's wall. Seen through an overlay,
    /// as `route` sees it, its old copper is gone.
    #[test]
    fn a_pushed_via_goes_as_far_as_its_drill_needs() {
        let (_d, p0, _) = placed();
        let theirs = a_net(&p0);
        let y = 30_000_000;
        let (_d, p, id) = placed_with(&[
            via_file("v1", &theirs, y + 300_000, 600_000),
            a_millimetre_from_holes(&format!(r#"{{"net":"{theirs}"}}"#)),
        ]);
        let check = crate::board::drc::check(&p, &p.boards[&id]).unwrap();
        let base = RouteWorld::new(&check).shoving(true);
        let w = ryu_route::world::Overlay {
            base: &base,
            added: &[],
        };
        let m = Movable::Track {
            key: RouteKey::Copper(Key::Track("t1".into())),
            net: base.net_or_new("rail:gnd"),
            layer: 0,
            pts: vec![Point::new(28_000_000, y), Point::new(32_000_000, y)],
            width: 200_000,
            radius: 0,
        };
        let mut trial = ryu_route::trial::Trial::new(&w);
        let caps = ryu_route::shove::Caps::DEFAULT;
        ryu_route::shove::shove(ryu_route::shove::pushers_of(&m), &mut trial, &base, caps).unwrap();
        let moved = trial.moved();
        let [(_, Movable::Via { at, .. })] = &moved[..] else {
            panic!("{moved:?}")
        };
        // 0.1 mm of track, 1 mm, 0.15 mm of drill, and a few nm.
        assert!((1_250_000..=1_250_008).contains(&(at.y - y)), "{at:?}");
        let there: Vec<_> = trial.near(0, &probe(30_000_000, y + 300_000), 0);
        assert!(there.is_empty(), "its old copper: {there:?}");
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
        assert!(k.blocks.stops(Placing::NEW_VIA) && !k.blocks.stops(Placing::Track));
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
