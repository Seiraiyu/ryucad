//! A board's copper as `ryu-copper` takes it (design 732): two copper
//! layers; pads, tracks and vias as items claiming their nets; every
//! drill as a hole; one netlist point per pad with a net, so the copper
//! is compared with the design's own netlist.

use super::pour::PourInfo;
use super::shapes::{
    BoardShapes, CopperGraphicInfo, GraphicOf, HoleInfo, HoleOf, PadInfo, TrackInfo, ViaInfo,
};
use ryu_board::geom::Point;
use ryu_board::model::Side;
use ryu_copper::layout::{Hole, HoleShape, Item, Layer, Layout, NetPoint, PointSide};
use std::collections::BTreeMap;

/// What the copper engine keys a board's items and holes by. Pads by
/// occurrence and pad name, so two occurrences sharing a designator never
/// collide.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Key {
    Pad {
        occ: String,
        pad: String,
        layer: u8,
    },
    Track(String),
    Via(String, u8),
    PadDrill {
        occ: String,
        pad: String,
    },
    ViaDrill(String),
    Hole(String),
    /// A pour's filled piece: the `n`th in its tile, by the tile's corner
    /// (ryueda 7.E: stable while other tiles change).
    Pour {
        id: String,
        tile: (i64, i64),
        n: u32,
    },
    /// A footprint's copper graphic on one layer (#1381), by occurrence
    /// and graphic ID, with the designator it prints by.
    Graphic {
        occ: String,
        graphic: String,
        layer: u8,
        label: String,
    },
    /// A board drawing on a copper layer (ryueda 25.B). Last, so the keys
    /// before it keep their order.
    Drawing {
        id: String,
        layer: u8,
    },
}

/// A board's layout and the names its keys print by.
#[derive(Clone, Debug)]
pub struct Built {
    pub board: String,
    pub layout: Layout<Key>,
    /// Each pad's reference and kind by occurrence and pad name.
    pub pads: BTreeMap<(String, String), PadName>,
    /// The copper layers' names, by index (`copper.top`, `copper.in1`,
    /// …, `copper.bottom`).
    pub layers: Vec<String>,
    /// Every item's and hole's key by its reference, and by the owner
    /// before a `#` in it (`<label>#graphic/<g>` under `<label>`): the
    /// keys a dirty scope's references name, found without printing every
    /// key's reference (ryueda 21.C).
    pub by_ref: std::collections::HashMap<String, std::collections::BTreeSet<Key>>,
    /// How many items with copper each layer holds, edited with the
    /// items (ryueda 21.C, #1127): `board_layer_empty` reads it, not
    /// every item.
    pub(crate) used: Vec<usize>,
    /// Each net's flattened name by its local ID (ryueda 18.B).
    pub net_names: std::sync::Arc<BTreeMap<String, String>>,
    /// The whole pours' IDs: planes to rule scopes (ryueda 16.C).
    pub planes: std::collections::BTreeSet<String>,
    /// The parts' jumper and net-tie pad groups (ryueda 16.E).
    pub ties: Vec<super::shapes::TieInfo>,
}

/// What a pad's key prints as and is to a rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PadName {
    /// `<board>:<refdes>/<pad>`.
    pub reference: String,
    /// [`PadInfo::kind`].
    pub kind: crate::query::Kind,
}

impl PadName {
    pub fn of(pd: &PadInfo) -> PadName {
        PadName {
            reference: pd.reference.clone(),
            kind: pd.kind(),
        }
    }
}

/// Whether `it` puts copper on a layer of `n`: what [`Built::used`]
/// counts.
pub(crate) fn uses(it: &Item, n: usize) -> Option<usize> {
    (it.layer < n && !it.shape.parts.is_empty()).then_some(it.layer)
}

/// Each layer's items with copper, counted.
pub(crate) fn used_of(l: &Layout<Key>) -> Vec<usize> {
    let n = l.layers.len();
    let mut used = vec![0; n];
    for it in l.items.values() {
        if let Some(i) = uses(it, n) {
            used[i] += 1;
        }
    }
    used
}

impl Built {
    /// The keys `r` names, as [`crate::board::drc::Scope::reference`]
    /// matches them: those whose reference is `r` or is `r#…`.
    pub fn keys_named(&self, r: &str) -> impl Iterator<Item = &Key> {
        self.by_ref.get(r).into_iter().flatten()
    }

    fn names(&self, k: &Key) -> (String, Option<String>) {
        let r = self.reference(k);
        let owner = r.split_once('#').map(|(a, _)| a.to_owned());
        (r, owner)
    }

    /// Indexes a key of the layout by its reference now.
    pub(crate) fn index_key(&mut self, k: &Key) {
        let (r, owner) = self.names(k);
        for n in std::iter::once(r).chain(owner) {
            self.by_ref.entry(n).or_default().insert(k.clone());
        }
    }

    /// Takes a key out of the index, by its reference now.
    pub(crate) fn unindex_key(&mut self, k: &Key) {
        let (r, owner) = self.names(k);
        for n in std::iter::once(r).chain(owner) {
            if let Some(ks) = self.by_ref.get_mut(&n) {
                ks.remove(k);
                if ks.is_empty() {
                    self.by_ref.remove(&n);
                }
            }
        }
    }

    /// Every key of a pad by occurrence and pad name: its copper on each
    /// layer and its drill.
    pub(crate) fn pad_keys(&self, occ: &str, pad: &str) -> Vec<Key> {
        let lo = Key::Pad {
            occ: occ.to_owned(),
            pad: pad.to_owned(),
            layer: 0,
        };
        let hi = Key::Pad {
            occ: occ.to_owned(),
            pad: pad.to_owned(),
            layer: u8::MAX,
        };
        let drill = Key::PadDrill {
            occ: occ.to_owned(),
            pad: pad.to_owned(),
        };
        let mut out: Vec<Key> = self
            .layout
            .items
            .range(lo..=hi)
            .map(|(k, _)| k.clone())
            .collect();
        if self.layout.holes.contains_key(&drill) {
            out.push(drill);
        }
        out
    }

    /// The reference a key prints as: a pad's (its drill's too),
    /// `<board>:track/<id>`, `<board>:via/<id>`, `<board>:hole/<id>`.
    pub fn reference(&self, k: &Key) -> String {
        let b = &self.board;
        match k {
            Key::Pad { occ, pad, .. } | Key::PadDrill { occ, pad } => self
                .pads
                .get(&(occ.clone(), pad.clone()))
                .map(|p| p.reference.clone())
                .unwrap_or_else(|| format!("{b}:{occ}/{pad}")),
            Key::Track(id) => format!("{b}:track/{id}"),
            Key::Via(id, _) | Key::ViaDrill(id) => format!("{b}:via/{id}"),
            Key::Hole(id) => format!("{b}:hole/{id}"),
            Key::Pour { id, .. } => format!("{b}:pour/{id}"),
            Key::Graphic { label, graphic, .. } => format!("{b}:{label}#graphic/{graphic}"),
            Key::Drawing { id, .. } => format!("{b}:drawing/{id}"),
        }
    }

    /// A net's name, by its local ID (the ID itself where it has none).
    pub fn net_name<'a>(&'a self, id: &'a str) -> &'a str {
        self.net_names.get(id).map_or(id, String::as_str)
    }

    pub fn layer_name(&self, l: usize) -> &str {
        self.layers.get(l).map_or("copper", String::as_str)
    }
}

fn centre(h: &HoleShape) -> Point {
    match *h {
        HoleShape::Round { at, .. } => at,
        HoleShape::Slot { a, b, .. } => Point::new(a.x + (b.x - a.x) / 2, a.y + (b.y - a.y) / 2),
    }
}

/// The copper layers of an `n`-layer board, and their names.
pub fn layers_of(n: usize) -> (Vec<Layer>, Vec<String>) {
    let names = super::stackup::names(n);
    let layers = names
        .iter()
        .enumerate()
        .map(|(i, name)| Layer {
            name: name.clone(),
            side: if i == 0 {
                Side::Top
            } else if i + 1 == n {
                Side::Bottom
            } else {
                Side::Inner
            },
            copper: true,
        })
        .collect();
    (layers, names)
}

/// The items of pads, tracks and vias on an `n`-layer board, put in
/// `items` (one object's, or the whole board's: ryueda 7.E builds the
/// layout of the objects an update changed alone).
pub fn put_items(
    n: usize,
    pads: &[PadInfo],
    tracks: &[TrackInfo],
    vias: &[ViaInfo],
    items: &mut BTreeMap<Key, Item>,
) {
    for pd in pads {
        for layer in 0..n as u8 {
            if let Some(shape) = pd.copper_on(usize::from(layer), n) {
                items.insert(
                    Key::Pad {
                        occ: pd.occurrence.clone(),
                        pad: pd.pad.clone(),
                        layer,
                    },
                    Item {
                        layer: usize::from(layer),
                        shape: std::sync::Arc::new(shape.clone()),
                        net: pd.net.clone(),
                    },
                );
            }
        }
    }
    for t in tracks {
        let Some(layer) = t.layer.index(n) else {
            continue;
        };
        items.insert(
            Key::Track(t.id.to_string()),
            Item {
                layer,
                shape: t.shape.clone(),
                net: Some(t.net.clone()),
            },
        );
    }
    for v in vias {
        for layer in v.from as u8..=v.to.min(n - 1) as u8 {
            if let Some(shape) = v.copper_on(usize::from(layer), n) {
                items.insert(
                    Key::Via(v.id.to_string(), layer),
                    Item {
                        layer: usize::from(layer),
                        shape: std::sync::Arc::new(shape.clone()),
                        net: Some(v.net.clone()),
                    },
                );
            }
        }
    }
}

/// A pour's filled pieces as items, put in `items`.
pub fn put_pour(f: &PourInfo, items: &mut BTreeMap<Key, Item>) {
    for (r, (x, y, n)) in f.regions.iter().zip(&f.places) {
        items.insert(
            Key::Pour {
                id: f.id.to_string(),
                tile: (*x, *y),
                n: *n,
            },
            Item {
                layer: f.layer,
                shape: r.clone(),
                net: Some(f.net.clone()),
            },
        );
    }
}

/// The items of a pour refilled from `was` to `now` (same id, net and
/// layer) whose places changed: a place whose region is the same `Arc`
/// in both is left out, the rest go into `before` and `after` as
/// [`put_pour`] would put them (21.C).
pub fn put_pour_changed(
    was: &PourInfo,
    now: &PourInfo,
    before: &mut BTreeMap<Key, Item>,
    after: &mut BTreeMap<Key, Item>,
) {
    let old: std::collections::HashMap<&(i64, i64, u32), &std::sync::Arc<ryu_board::shape::Shape>> =
        was.places.iter().zip(&was.regions).collect();
    let new: std::collections::HashMap<&(i64, i64, u32), &std::sync::Arc<ryu_board::shape::Shape>> =
        now.places.iter().zip(&now.regions).collect();
    let item =
        |f: &PourInfo, (x, y, n): &(i64, i64, u32), r: &std::sync::Arc<ryu_board::shape::Shape>| {
            (
                Key::Pour {
                    id: f.id.to_string(),
                    tile: (*x, *y),
                    n: *n,
                },
                Item {
                    layer: f.layer,
                    shape: r.clone(),
                    net: Some(f.net.clone()),
                },
            )
        };
    for (place, r) in was.places.iter().zip(&was.regions) {
        if new.get(place).is_none_or(|s| !std::sync::Arc::ptr_eq(s, r)) {
            let (k, it) = item(was, place, r);
            before.insert(k, it);
        }
    }
    for (place, r) in now.places.iter().zip(&now.regions) {
        if old.get(place).is_none_or(|s| !std::sync::Arc::ptr_eq(s, r)) {
            let (k, it) = item(now, place, r);
            after.insert(k, it);
        }
    }
}

/// Copper graphics, a footprint's (#1381) or board drawings (ryueda 25.B),
/// as items claiming no net: they join whatever copper they touch, and
/// clearance holds their island apart from every other.
pub fn put_graphics(n: usize, graphics: &[CopperGraphicInfo], items: &mut BTreeMap<Key, Item>) {
    for g in graphics.iter().filter(|g| g.layer < n) {
        items.insert(
            match &g.of {
                GraphicOf::Part {
                    occurrence,
                    refdes,
                    graphic,
                } => Key::Graphic {
                    occ: occurrence.clone(),
                    graphic: graphic.clone(),
                    layer: g.layer as u8,
                    label: refdes.clone(),
                },
                GraphicOf::Drawing(id) => Key::Drawing {
                    id: id.to_string(),
                    layer: g.layer as u8,
                },
            },
            Item {
                layer: g.layer,
                shape: std::sync::Arc::new(g.shape.clone()),
                net: None,
            },
        );
    }
}

pub(crate) fn hole_key(h: &HoleInfo) -> Key {
    match &h.of {
        HoleOf::Pad { occ, pad } => Key::PadDrill {
            occ: occ.clone(),
            pad: pad.clone(),
        },
        HoleOf::Via(id) => Key::ViaDrill(id.to_string()),
        HoleOf::Hole(id) => Key::Hole(id.to_string()),
    }
}

/// Drills as holes on an `n`-layer board, put in `out`.
pub fn put_holes(n: usize, holes: &[HoleInfo], out: &mut BTreeMap<Key, Hole>) {
    for h in holes {
        out.insert(
            hole_key(h),
            Hole {
                shape: h.shape,
                span: (h.span.0, h.span.1.min(n - 1)),
                plated: h.plated,
                backdrilled: h.backdrilled.map(|(s, _)| s).into_iter().collect(),
            },
        );
    }
}

/// The netlist points of an `n`-layer board's pads, in the pads' order:
/// a pad with a plated drill through its drill, a surface pad on its
/// side's outer layer.
pub fn points_of(n: usize, pads: &[PadInfo], holes: &[HoleInfo]) -> Vec<NetPoint<Key>> {
    let drills: std::collections::HashMap<(&str, &str), &HoleShape> = holes
        .iter()
        .filter(|h| h.plated)
        .filter_map(|h| match &h.of {
            HoleOf::Pad { occ, pad } => Some(((occ.as_str(), pad.as_str()), &h.shape)),
            _ => None,
        })
        .collect();
    let mut points = Vec::new();
    for pd in pads {
        let Some(net) = &pd.net else { continue };
        let at_drill = drills.get(&(pd.occurrence.as_str(), pd.pad.as_str()));
        let (key, at, side) = match at_drill {
            Some(h) => (
                Key::PadDrill {
                    occ: pd.occurrence.clone(),
                    pad: pd.pad.clone(),
                },
                centre(h),
                None,
            ),
            None if pd.top => (
                Key::Pad {
                    occ: pd.occurrence.clone(),
                    pad: pd.pad.clone(),
                    layer: 0,
                },
                pd.at,
                Some(PointSide::Top),
            ),
            None if pd.bottom => (
                Key::Pad {
                    occ: pd.occurrence.clone(),
                    pad: pd.pad.clone(),
                    layer: (n - 1) as u8,
                },
                pd.at,
                Some(PointSide::Bottom),
            ),
            None => continue,
        };
        points.push(NetPoint {
            joined: pd.joined.clone(),
            net: net.clone(),
            at,
            side,
            key,
        });
    }
    points
}

/// The layout of board `board`'s shapes.
pub fn build(board: &str, s: &BoardShapes) -> Built {
    let n = s.n();
    let (layers, names) = layers_of(n);
    let mut layout = Layout {
        layers,
        ..Layout::default()
    };
    put_items(n, &s.pads, &s.tracks, &s.vias, &mut layout.items);
    for f in &s.pours {
        put_pour(f, &mut layout.items);
    }
    put_graphics(n, &s.copper_graphics, &mut layout.items);
    put_holes(n, &s.holes, &mut layout.holes);
    layout.points = points_of(n, &s.pads, &s.holes);
    let pads = s
        .pads
        .iter()
        .map(|pd| ((pd.occurrence.clone(), pd.pad.clone()), PadName::of(pd)))
        .collect();
    let mut b = Built {
        board: board.to_owned(),
        layout,
        pads,
        layers: names,
        by_ref: Default::default(),
        used: Vec::new(),
        net_names: s.net_names.clone(),
        planes: s
            .pours
            .iter()
            .filter(|f| f.whole)
            .map(|f| f.id.as_str().to_owned())
            .collect(),
        ties: s.ties.clone(),
    };
    b.used = used_of(&b.layout);
    let keys: Vec<Key> = b
        .layout
        .items
        .keys()
        .chain(b.layout.holes.keys())
        .cloned()
        .collect();
    for k in &keys {
        b.index_key(k);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::file::CopperLayer;
    use crate::board::testing::{MM, UM, board};

    #[test]
    fn four_layers_blind_vias_and_inner_tracks() {
        let mut s = board(20 * MM, 10 * MM);
        s.through(
            "j1",
            "1",
            (10 * MM, 5 * MM),
            1700 * UM,
            1000 * UM,
            Some("a"),
        )
        .smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
        .layers(4)
        .track(
            "t1",
            "a",
            CopperLayer::Inner(1),
            250 * UM,
            &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
        )
        .blind("v1", "a", (2 * MM, 5 * MM), 300 * UM, 600 * UM, (0, 1));
        let b = build("b", &s);
        let l = &b.layout;
        assert_eq!(
            l.layers.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["copper.top", "copper.in1", "copper.in2", "copper.bottom"]
        );
        assert_eq!(l.layers[1].side, Side::Inner);
        assert_eq!(l.items[&Key::Track("t1".into())].layer, 1);
        // The through pad on all four, the blind via on its two, the surface pad on top.
        let count = |f: &dyn Fn(&Key) -> bool| l.items.keys().filter(|k| f(k)).count();
        assert_eq!(
            count(&|k| matches!(k, Key::Pad { occ, .. } if occ == "j1")),
            4
        );
        assert_eq!(count(&|k| matches!(k, Key::Via(..))), 2);
        assert_eq!(
            count(&|k| matches!(k, Key::Pad { occ, .. } if occ == "r1")),
            1
        );
        assert_eq!(l.holes[&Key::ViaDrill("v1".into())].span, (0, 1));
        assert_eq!(
            l.holes[&Key::PadDrill {
                occ: "j1".into(),
                pad: "1".into()
            }]
                .span,
            (0, 3)
        );
        assert_eq!(b.layer_name(2), "copper.in2");
        // The blind via and the inner track join the surface pad to the through pad.
        let c = crate::board::connect::connect("b", &s);
        assert!(c.report.opens.is_empty(), "{:?}", c.report.opens);
    }

    #[test]
    fn pads_tracks_vias_and_drills_are_keyed_and_pads_are_points() {
        let mut s = board(20 * MM, 10 * MM);
        s.smd("r1", "1", (2 * MM, 5 * MM), (600 * UM, 600 * UM), Some("a"))
            .smd("r1", "2", (4 * MM, 5 * MM), (600 * UM, 600 * UM), None)
            .through(
                "j1",
                "1",
                (10 * MM, 5 * MM),
                1700 * UM,
                1000 * UM,
                Some("a"),
            )
            .track(
                "t1",
                "a",
                CopperLayer::Top,
                250 * UM,
                &[(2 * MM, 5 * MM), (10 * MM, 5 * MM)],
            )
            .via("v1", "a", (15 * MM, 5 * MM), 300 * UM, 600 * UM)
            .hole("h1", (18 * MM, 8 * MM), 3200 * UM);
        let b = build("b", &s);
        let l = &b.layout;
        assert_eq!(l.layers.len(), 2);
        let keys: Vec<String> = l.items.keys().map(|k| b.reference(k)).collect();
        assert_eq!(
            keys,
            [
                "b:j1/1",
                "b:j1/1",
                "b:r1/1",
                "b:r1/2",
                "b:track/t1",
                "b:via/v1",
                "b:via/v1"
            ]
        );
        assert_eq!(l.items[&Key::Track("t1".into())].layer, 0);
        assert_eq!(l.items[&Key::Track("t1".into())].net.as_deref(), Some("a"));
        assert_eq!(
            l.items[&Key::Pad {
                occ: "r1".into(),
                pad: "2".into(),
                layer: 0
            }]
                .net,
            None
        );
        assert_eq!(l.holes.len(), 3);
        assert!(l.holes[&Key::ViaDrill("v1".into())].plated);
        assert!(!l.holes[&Key::Hole("h1".into())].plated);
        // Points: the surface pad from the top, the through pad through its drill.
        assert_eq!(l.points.len(), 2);
        let smd = l
            .points
            .iter()
            .find(|p| matches!(p.key, Key::Pad { .. }))
            .unwrap();
        assert_eq!(smd.side, Some(PointSide::Top));
        let th = l
            .points
            .iter()
            .find(|p| matches!(p.key, Key::PadDrill { .. }))
            .unwrap();
        assert_eq!(th.side, None);
        assert_eq!(b.reference(&th.key), "b:j1/1");
        assert_eq!(b.layer_name(1), "copper.bottom");
    }
}
