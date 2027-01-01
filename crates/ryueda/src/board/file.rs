//! The board's files: `board.json` (kind `ryueda.board`),
//! `placements/<occurrence>.json` (kind `ryueda.placement`) and the routes,
//! `tracks/<id>.json`, `vias/<id>.json` and `holes/<id>.json`, canonical
//! JSON, unknown fields refused. Coordinates are integer nanometres, y up;
//! angles millidegrees counterclockwise.

use crate::id::Id;
use crate::source::join;
use crate::symbol::Point;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const BOARDS: &str = "boards";
pub const BOARD_FILE: &str = "board.json";
pub const PLACEMENTS: &str = "placements";
pub const BOARD_KIND: &str = "ryueda.board";
pub const PLACEMENT_KIND: &str = "ryueda.placement";
pub const FORMAT: u64 = 1;
/// The newest format read; a file is written at 2 only when it holds
/// what format 1 can't (a stackup, a bottom placement, an inner track, a
/// via's span).
pub const NEWEST: u64 = 2;
/// The newest placement format read: 3 when a field override says
/// whether it reads mirrored (ryueda 26.B, #1814), else as `NEWEST` says.
pub const PLACEMENT_NEWEST: u64 = 3;
/// The newest drawing format read: 2 when a text says whether it reads
/// mirrored (ryueda 26.B, #1814), 3 when it aligns its lines (`justify`,
/// ryueda 27.C, #2191), 4 when it holds its own outline (`outline`,
/// #2331), else 1.
pub const DRAWING_NEWEST: u64 = 4;
/// The newest board format read: 4 when its stackup holds loss data
/// (`roughness_nm`, `er_at_hz`, ryueda 12.D), 3 when an envelope set its
/// shape (`mcad`, ryueda 9.C), else as `NEWEST` says; 5 when its envelope
/// carried a thickness (`mcad.thickness_nm`, ryueda 20.A); 6 when its
/// stackup holds roles, nets, forms, spans, a finish, colours or a
/// thickness tolerance (ryueda 19.D); 7 while a text of it holds its own
/// outline (`outlined_texts`, #2331).
pub const BOARD_NEWEST: u64 = 7;
/// The newest hole and keepout format read: 2 when an envelope wrote the
/// item (`mcad`), or a keepout has a height or side (ryueda 9.C).
pub const NEWEST_ITEM: u64 = 2;
/// The newest via format read: 4 when it is back-drilled (ryueda 16.F);
/// 3 when it holds a stack (`layers`) or an `unused` rule (ryueda 22.B);
/// else as `NEWEST` says.
pub const VIA_NEWEST: u64 = 4;
/// The newest hole format read: 4 when its ring is tented or it is plated
/// with no ring (ryueda 25.B);
/// 3 when the hole is plated (#1383), else
/// as `NEWEST_ITEM` says.
pub const HOLE_NEWEST: u64 = 4;
pub const TRACKS: &str = "tracks";
pub const VIAS: &str = "vias";
pub const HOLES: &str = "holes";
pub const TRACK_KIND: &str = "ryueda.track";
pub const VIA_KIND: &str = "ryueda.via";
pub const HOLE_KIND: &str = "ryueda.hole";
/// A board's rules (design 924): `boards/<board>/rules.json`.
pub const RULES_FILE: &str = "rules.json";
pub const RULES_KIND: &str = "ryueda.board-rules";
/// A board's keepouts and drawings (ryueda 7.C).
pub const KEEPOUTS: &str = "keepouts";
pub const KEEPOUT_KIND: &str = "ryueda.keepout";
/// Rooms (ryueda 16.E).
pub const ROOMS: &str = "rooms";
pub const ROOM_KIND: &str = super::room::ROOM_KIND;
/// A board's pours (ryueda 7.D).
pub const POURS: &str = "pours";
pub const POUR_KIND: &str = "ryueda.pour";
pub const DRAWINGS: &str = "drawings";
pub const DRAWING_KIND: &str = "ryueda.board-drawing";

/// A copper layer by its position in the stackup: the top, the `k`th
/// inner layer from the top (1 or more), or the bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CopperLayer {
    Top,
    Inner(u8),
    Bottom,
}

impl CopperLayer {
    /// Its index among `n` copper layers; `None` for an inner layer the
    /// stackup lacks.
    pub fn index(self, n: usize) -> Option<usize> {
        match self {
            CopperLayer::Top => Some(0),
            CopperLayer::Bottom => Some(n.max(2) - 1),
            CopperLayer::Inner(k) => {
                let k = usize::from(k);
                (k >= 1 && k + 1 < n).then_some(k)
            }
        }
    }

    /// The layer at `index` of `n`.
    pub fn at(index: usize, n: usize) -> CopperLayer {
        if index == 0 {
            CopperLayer::Top
        } else if index + 1 >= n {
            CopperLayer::Bottom
        } else {
            CopperLayer::Inner(index as u8)
        }
    }

    /// A position name on a board of `n` copper layers, if it has it
    /// (ryueda 16.A's rule scopes).
    pub fn parse_short(name: &str, n: usize) -> Option<CopperLayer> {
        (0..n.max(2))
            .map(|l| CopperLayer::at(l, n.max(2)))
            .find(|c| c.short() == name)
    }

    /// `top`, `in<k>` or `bottom`: how files and commands name it.
    pub fn short(self) -> String {
        match self {
            CopperLayer::Top => "top".into(),
            CopperLayer::Bottom => "bottom".into(),
            CopperLayer::Inner(k) => format!("in{k}"),
        }
    }

    /// Its shapes layer: `copper.top`, `copper.in1`, `copper.bottom`.
    pub fn name(self) -> String {
        format!("copper.{}", self.short())
    }

    /// `top`, `in1` … `in32`, `bottom`, each with or without `copper.`.
    pub fn parse(text: &str) -> Option<CopperLayer> {
        let t = text.strip_prefix("copper.").unwrap_or(text);
        match t {
            "top" => Some(CopperLayer::Top),
            "bottom" => Some(CopperLayer::Bottom),
            _ => {
                let k = t.strip_prefix("in")?;
                if k.is_empty() || k.starts_with('0') || !k.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                let k: u8 = k.parse().ok()?;
                (usize::from(k) + 2 <= super::stackup::MAX_COPPER).then_some(CopperLayer::Inner(k))
            }
        }
    }
}

impl Serialize for CopperLayer {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&self.short())
    }
}

impl<'de> Deserialize<'de> for CopperLayer {
    fn deserialize<D: serde::Deserializer<'de>>(
        d: D,
    ) -> std::result::Result<CopperLayer, D::Error> {
        let text = String::deserialize(d)?;
        // Files name it bare: `top`, never `copper.top`.
        (!text.starts_with("copper."))
            .then(|| CopperLayer::parse(&text))
            .flatten()
            .ok_or_else(|| {
                serde::de::Error::custom(format!(
                    "{text} isn't a copper layer (top, in1 …, bottom)"
                ))
            })
    }
}

/// A board file as an answer prints it, at the format it is written in.
pub fn value<T: Serialize>(t: &T, kind: &str) -> serde_json::Value {
    let v = serde_json::to_value(t).expect("file types serialize");
    let format = crate::conn::format_of(kind, &v);
    crate::doc::to_value(t, kind, format)
}

/// A track: a polyline (`points`, format 1) or a path of lines and arcs
/// (`path`, format 2, ryueda 8.A), drawn with a round pen. Exactly one is
/// set.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Track {
    /// The board's local net reference (`sda`, `s1/n1`, `rail:gnd`).
    pub net: String,
    pub layer: CopperLayer,
    pub width_nm: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<Point>,
    /// An open contour: from `start`, each edge to its `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<Contour>,
    /// Never moved by a shove (ryueda 8.A).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}

impl Track {
    /// A straight track: `points` as lines.
    pub fn straight(net: String, layer: CopperLayer, width_nm: i64, points: Vec<Point>) -> Track {
        Track {
            net,
            layer,
            width_nm,
            points,
            path: None,
            locked: false,
        }
    }

    /// Its edges, repeated points skipped, or why the file can't give any
    /// (with the pointer the fault names).
    pub fn edges(
        &self,
    ) -> std::result::Result<Vec<ryu_board::geom::Edge>, (&'static str, &'static str)> {
        use ryu_board::geom::{Arc, Edge, Point as P};
        let pt = |p: Point| P::new(p[0], p[1]);
        match (&self.path, self.points.is_empty()) {
            (Some(_), false) => Err(("a track holds points or a path, not both", "/path")),
            (None, true) => Err(("a track has two or more distinct points", "/points")),
            (None, false) => {
                let pts: Vec<P> = self.points.iter().map(|p| pt(*p)).collect();
                let e: Vec<Edge> = pts
                    .windows(2)
                    .filter(|w| w[0] != w[1])
                    .map(|w| Edge::line(w[0], w[1]))
                    .collect();
                if e.is_empty() {
                    Err(("a track has two or more distinct points", "/points"))
                } else {
                    Ok(e)
                }
            }
            (Some(c), true) => {
                let mut at = pt(c.start);
                let mut out = Vec::with_capacity(c.edges.len());
                for op in &c.edges {
                    let e = match op {
                        Op::Line { to } if pt(*to) == at => {
                            return Err(("an edge of no length", "/path"));
                        }
                        Op::Line { to } => Edge::line(at, pt(*to)),
                        Op::Arc { mid, to } => match Arc::through(at, pt(*mid), pt(*to)) {
                            Some(a) => Edge::Arc(a),
                            None => return Err(("an arc through three points in a line", "/path")),
                        },
                    };
                    at = e.end();
                    out.push(e);
                }
                if out.is_empty() {
                    Err(("a track's path needs an edge", "/path"))
                } else {
                    Ok(out)
                }
            }
        }
    }

    /// Every point it names, for the range check.
    pub fn all_points(&self) -> Vec<Point> {
        match &self.path {
            Some(c) => c.points(),
            None => self.points.clone(),
        }
    }
}

/// A plated via: through the board, or blind or buried over a span.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Via {
    pub net: String,
    pub at: Point,
    pub drill_nm: i64,
    pub diameter_nm: i64,
    /// The first and last copper layers it joins; the top and the bottom
    /// when absent (a through via).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<CopperLayer>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<CopperLayer>,
    /// Never moved by a shove (ryueda 8.A).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// Diameters other than `diameter_nm` on given copper layers of its
    /// span (ryueda 22.B, #1402).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<CopperLayer, i64>,
    /// Its copper on layers where nothing of its net connects.
    #[serde(default, skip_serializing_if = "crate::footprint::Unused::is_keep")]
    pub unused: crate::footprint::Unused,
    /// Its barrel drilled out from the far surface (ryueda 16.F).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrill: Option<Backdrill>,
}

/// A via's back-drill (ryueda 16.F), in Allegro's form: the layer its
/// barrel must still reach. The plating is drilled out from the surface
/// farther from `from` down to it, `from` itself kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Backdrill {
    pub from: CopperLayer,
    /// The back-drill's diameter; the via's drill and
    /// [`BACKDRILL_OVERSIZE_NM`] when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill_nm: Option<i64>,
}

/// What a back-drill is larger than its via's drill by when not given:
/// 0.1 mm a side, the common oversize (ryueda 16.F).
pub const BACKDRILL_OVERSIZE_NM: i64 = 200_000;

impl Via {
    /// The span its back-drill removes, as layer indices of `n`: from
    /// the surface farther from the back-drill's layer to the layer
    /// beside it. `None` when it has none, or when it would remove
    /// nothing of its span (its layer at that end, or outside it).
    pub fn backdrilled(&self, n: usize) -> Option<(usize, usize)> {
        let b = self.backdrill?;
        let (f, t) = self.span(n)?;
        let k = b.from.index(n)?;
        if !(f..=t).contains(&k) {
            return None;
        }
        // Nearer the top: drilled from the bottom up.
        if 2 * k < n - 1 {
            (k < t).then_some((k + 1, t))
        } else {
            (k > f).then_some((f, k - 1))
        }
    }

    /// Its back-drill's diameter, if it has one.
    pub fn backdrill_drill_nm(&self) -> Option<i64> {
        self.backdrill
            .map(|b| b.drill_nm.unwrap_or(self.drill_nm + BACKDRILL_OVERSIZE_NM))
    }
    /// Its diameter on copper layer `l` of `n`.
    pub fn diameter_on(&self, l: usize, n: usize) -> i64 {
        self.layers
            .get(&CopperLayer::at(l, n))
            .copied()
            .unwrap_or(self.diameter_nm)
    }

    /// Its span as layer indices of `n`, if both layers exist and `from`
    /// lies above `to`.
    pub fn span(&self, n: usize) -> Option<(usize, usize)> {
        let f = self.from.unwrap_or(CopperLayer::Top).index(n)?;
        let t = self.to.unwrap_or(CopperLayer::Bottom).index(n)?;
        (f < t).then_some((f, t))
    }
}

/// A drilled hole of no part: unplated, or plated with a ring of copper
/// on every copper layer and, if given, a net (#1383: a stitched mounting
/// hole).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hole {
    pub at: Point,
    pub drill_nm: i64,
    /// Plated through, with a ring of `pad_nm` (#1383).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plated: bool,
    /// A plated hole's ring diameter: its copper on every layer. None for
    /// a bare plated barrel, as an imported via no wider than its drill
    /// (ryueda 25.B, format 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_nm: Option<i64>,
    /// A plated hole's net, by ID; none for copper of no net.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// A plated hole's ring where nothing of its net connects, as a via's
    /// (#1382).
    #[serde(default, skip_serializing_if = "crate::footprint::Unused::is_keep")]
    pub unused: crate::footprint::Unused,
    /// A plated hole's ring under the mask on both sides (ryueda 25.B): an
    /// imported via of no net keeps its own tenting. Otherwise the mask
    /// opens over the ring.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tented: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcad: Option<McadItem>,
}

/// The envelope a board's shape came from (ryueda 9.C): its file name and
/// BLAKE3 as applied, the board frame in the MCAD part, and the envelope
/// item each of the board's cutouts came from, in order (a cutout has no
/// file to mark).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mcad {
    pub envelope: String,
    pub blake3: String,
    pub frame: ryu_mcad::Frame,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutouts: Vec<String>,
    /// The plate's thickness the envelope carried, so `--check` and
    /// `board edit --stackup` judge the stackup without the file (ryueda 20.A).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thickness_nm: Option<i64>,
}

/// The envelope item a hole or keepout was written from (ryueda 9.C).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McadItem {
    pub item: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Board {
    pub name: String,
    /// The design it realises, by ID.
    pub design: Id,
    pub preset: String,
    pub outline: Contour,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutouts: Vec<Contour>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stackup: Option<super::stackup::Stackup>,
    /// The envelope that set its outline and cutouts (ryueda 9.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcad: Option<Mcad>,
    /// Whether a drawing of it holds its own outline (#2331). It says
    /// nothing the drawings don't: a ryueda that can't read one leaves it out
    /// of DRC and a package without a word, but refuses a board of a newer
    /// format. `write::commit` keeps it true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outlined_texts: bool,
}

/// A `board.json`'s bytes read, or `None` where they can't be.
pub(crate) fn read_board(bytes: &[u8]) -> Option<Board> {
    crate::doc::read(bytes, BOARD_FILE, BOARD_KIND, BOARD_NEWEST).ok()
}

/// A board as its file holds it, at the format it needs.
pub(crate) fn board_text(b: &Board) -> String {
    let v = serde_json::to_value(b).expect("file types serialize");
    crate::doc::to_string(&v, BOARD_KIND, crate::conn::format_of(BOARD_KIND, &v))
}

/// A drawing's bytes read, or `None` where they can't be.
pub(crate) fn read_drawing(bytes: &[u8]) -> Option<crate::footprint::Graphic> {
    crate::doc::read(bytes, DRAWINGS, DRAWING_KIND, DRAWING_NEWEST).ok()
}

/// Whether a drawing's bytes hold a text's own outline (#2331). Only those
/// with the word are read: a board has thousands.
pub(crate) fn holds_outline(bytes: &[u8]) -> bool {
    let word = b"\"outline\"";
    bytes.windows(word.len()).any(|w| w == word)
        && read_drawing(bytes).is_some_and(|g| g.shape.has_outline())
}

/// One closed contour: from `start`, each edge to its `to`; closed when
/// the last `to` is `start`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Contour {
    pub start: Point,
    pub edges: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    Line {
        to: Point,
    },
    /// Through `mid`, from the last point to `to`.
    Arc {
        mid: Point,
        to: Point,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub at: Point,
    #[serde(default)]
    pub rotation_mdeg: i64,
    /// The side the part sits on; written only for the bottom.
    #[serde(default, skip_serializing_if = "PlacementSide::is_top")]
    pub side: PlacementSide,
    /// Promises judged on every check (ryueda 7.C); one merge atom.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub constraints: Vec<Constraint>,
    /// A free name; members move together (`board group`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The designator's and value's places, over the footprint's.
    #[serde(default, skip_serializing_if = "PartFields::is_empty")]
    pub fields: PartFields,
}

/// A placement's constraint: exactly one of `near`, `edge`, `side`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Constraint {
    /// The least distance between this part's pads' copper and a pad's or
    /// part's is at most `within_nm`.
    Near { near: String, within_nm: i64 },
    /// The part's courtyard lies within `within_nm` of a side of the
    /// outline's box, or of the outline anywhere (`any`).
    Edge { edge: EdgeSide, within_nm: i64 },
    /// The part stays on this side.
    Side { side: PlacementSide },
}

impl<'de> Deserialize<'de> for Constraint {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Constraint, D::Error> {
        use serde::de::Error as _;
        let m = serde_json::Map::<String, serde_json::Value>::deserialize(d)?;
        if let Some(k) = m
            .keys()
            .find(|k| !["near", "edge", "side", "within_nm"].contains(&k.as_str()))
        {
            return Err(D::Error::custom(format!("a constraint has no field {k}")));
        }
        let kinds = ["near", "edge", "side"]
            .iter()
            .filter(|k| m.contains_key(**k))
            .count();
        if kinds != 1 {
            return Err(D::Error::custom(
                "a constraint is one of near, edge or side",
            ));
        }
        let within = || -> std::result::Result<i64, D::Error> {
            m.get("within_nm")
                .and_then(serde_json::Value::as_i64)
                .ok_or_else(|| D::Error::custom("near and edge need within_nm"))
        };
        if let Some(n) = m.get("near") {
            let near: String = serde_json::from_value(n.clone()).map_err(D::Error::custom)?;
            Ok(Constraint::Near {
                near,
                within_nm: within()?,
            })
        } else if let Some(e) = m.get("edge") {
            let edge: EdgeSide = serde_json::from_value(e.clone()).map_err(D::Error::custom)?;
            Ok(Constraint::Edge {
                edge,
                within_nm: within()?,
            })
        } else if m.contains_key("within_nm") {
            Err(D::Error::custom("a side constraint has no within_nm"))
        } else {
            let side: PlacementSide =
                serde_json::from_value(m["side"].clone()).map_err(D::Error::custom)?;
            Ok(Constraint::Side { side })
        }
    }
}

/// A side of the outline's box, or the outline anywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EdgeSide {
    Left,
    Right,
    Top,
    Bottom,
    Any,
}

impl EdgeSide {
    pub fn name(self) -> &'static str {
        match self {
            EdgeSide::Left => "left",
            EdgeSide::Right => "right",
            EdgeSide::Top => "top",
            EdgeSide::Bottom => "bottom",
            EdgeSide::Any => "any",
        }
    }
}

/// The designator's and value's places on one part.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartFields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<FieldPlace>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<FieldPlace>,
}

impl PartFields {
    pub fn is_empty(&self) -> bool {
        self.reference.is_none() && self.value.is_none()
    }
}

/// A field's place relative to the part; each key over the footprint's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldPlace {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Point>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotation_mdeg: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_nm: Option<[i64; 2]>,
    /// Over the footprint's `mirrored` (#1814).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<bool>,
}

/// The side of the board a part sits on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlacementSide {
    #[default]
    Top,
    Bottom,
}

impl PlacementSide {
    pub fn is_top(&self) -> bool {
        *self == PlacementSide::Top
    }

    pub fn name(self) -> &'static str {
        match self {
            PlacementSide::Top => "top",
            PlacementSide::Bottom => "bottom",
        }
    }
}

impl Contour {
    /// A rectangle `w` by `h` with its bottom left at the origin,
    /// counterclockwise.
    pub fn rect(w: i64, h: i64) -> Contour {
        Contour {
            start: [0, 0],
            edges: vec![
                Op::Line { to: [w, 0] },
                Op::Line { to: [w, h] },
                Op::Line { to: [0, h] },
                Op::Line { to: [0, 0] },
            ],
        }
    }

    /// Every point it names.
    pub fn points(&self) -> Vec<Point> {
        let mut out = vec![self.start];
        for e in &self.edges {
            match e {
                Op::Line { to } => out.push(*to),
                Op::Arc { mid, to } => {
                    out.push(*mid);
                    out.push(*to);
                }
            }
        }
        out
    }
}

/// `boards/<board>/board.json`.
pub fn board_path(board: &Id) -> String {
    join(&board_dir(board), BOARD_FILE)
}

/// `boards/<board>`.
pub fn board_dir(board: &Id) -> String {
    join(BOARDS, board.as_str())
}

/// The file name of an occurrence's placement: its instance path and
/// component joined by `.` (`s1.u1`), the design's prefix dropped.
pub fn placement_name(occurrence: &str) -> String {
    occurrence.replace('/', ".")
}

/// The occurrence a placement file's stem names (`s1.u1` to `s1/u1`), if
/// every part is an ID.
pub fn occurrence_of(stem: &str) -> Option<String> {
    let parts: Vec<&str> = stem.split('.').collect();
    parts
        .iter()
        .all(|p| Id::parse(p, "occurrence").is_ok())
        .then(|| parts.join("/"))
}

/// `boards/<board>/placements/<occurrence>.json`.
pub fn placement_path(board: &Id, occurrence: &str) -> String {
    join(
        &join(&board_dir(board), PLACEMENTS),
        &format!("{}.json", placement_name(occurrence)),
    )
}

/// `boards/<board>/<folder>/<id>.json`, `folder` one of [`TRACKS`],
/// [`VIAS`], [`HOLES`].
pub fn route_path(board: &Id, folder: &str, id: &Id) -> String {
    join(&join(&board_dir(board), folder), &format!("{id}.json"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc;
    use crate::error::Code;
    use crate::footprint::Unused;
    use serde_json::json;

    /// #1383: a plated hole is format 3; an unplated one writes the
    /// bytes it always did.
    #[test]
    fn a_plated_hole_is_format_3_and_an_unplated_one_keeps_its_bytes() {
        let plain = Hole {
            at: [0, 0],
            drill_nm: 3_200_000,
            plated: false,
            pad_nm: None,
            net: None,
            unused: Unused::Keep,
            tented: false,
            mcad: None,
        };
        let v = serde_json::to_value(&plain).unwrap();
        assert_eq!(crate::conn::format_of(HOLE_KIND, &v), 1);
        assert_eq!(v, json!({"at": [0, 0], "drill_nm": 3_200_000}));
        let p = Hole {
            plated: true,
            pad_nm: Some(6_000_000),
            net: Some("rail:gnd".into()),
            unused: Unused::RemoveKeepEnds,
            ..plain
        };
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(crate::conn::format_of(HOLE_KIND, &v), 3);
        assert_eq!(v["unused"], "remove_keep_ends");
        let text = doc::to_string(&v, HOLE_KIND, 3);
        let back: Hole = doc::read(text.as_bytes(), "h.json", HOLE_KIND, HOLE_NEWEST).unwrap();
        assert_eq!(back, p);
        let e = doc::read::<Hole>(text.as_bytes(), "h.json", HOLE_KIND, NEWEST_ITEM).unwrap_err();
        assert_eq!(e.code, Code::FormatTooNew);
    }

    /// ryueda 25.B: a tented hole is format 4; every other hole keeps its
    /// format and its bytes, and a hole given the flag and then not is the
    /// file it was.
    #[test]
    fn a_tented_hole_is_format_4_and_others_keep_their_bytes() {
        let files = [
            (1, json!({"at": [0, 0], "drill_nm": 3_200_000})),
            (
                2,
                json!({"at": [0, 0], "drill_nm": 3_200_000, "mcad": {"item": "h1"}}),
            ),
            (
                3,
                json!({"at": [0, 0], "drill_nm": 3_200_000, "pad_nm": 6_000_000, "plated": true}),
            ),
            (
                3,
                json!({"at": [0, 0], "drill_nm": 3_200_000, "net": "rail:gnd", "pad_nm": 6_000_000, "plated": true, "unused": "remove"}),
            ),
        ];
        let text = |h: &Hole| {
            let v = serde_json::to_value(h).unwrap();
            doc::to_string(&v, HOLE_KIND, crate::conn::format_of(HOLE_KIND, &v))
        };
        for (format, v) in files {
            let was = doc::to_string(&v, HOLE_KIND, format);
            let read = |t: &str| -> Hole {
                doc::read(t.as_bytes(), "h.json", HOLE_KIND, HOLE_NEWEST).unwrap()
            };
            let h = read(&was);
            assert_eq!(text(&h), was, "kept");
            if !h.plated {
                continue;
            }
            let now = text(&Hole { tented: true, ..h });
            assert!(
                now.contains("\"format\": 4") && now.contains("\"tented\": true"),
                "{now}"
            );
            let e = doc::read::<Hole>(now.as_bytes(), "h.json", HOLE_KIND, 3).unwrap_err();
            assert_eq!(e.code, Code::FormatTooNew);
            let back = read(&now);
            assert!(back.tented);
            assert_eq!(
                text(&Hole {
                    tented: false,
                    ..back
                }),
                was,
                "off again"
            );
            // A plated hole with no ring is format 4 too.
            let bare = text(&Hole {
                pad_nm: None,
                net: None,
                unused: Default::default(),
                ..read(&was)
            });
            assert!(
                bare.contains("\"format\": 4") && !bare.contains("pad_nm"),
                "{bare}"
            );
            assert_eq!(text(&read(&bare)), bare);
        }
    }

    #[test]
    fn a_via_with_a_stack_is_format_3_and_one_without_keeps_its_bytes() {
        let plain = Via {
            backdrill: None,
            net: "a".into(),
            at: [0, 0],
            drill_nm: 300_000,
            diameter_nm: 600_000,
            from: None,
            to: None,
            locked: false,
            layers: BTreeMap::new(),
            unused: Unused::Keep,
        };
        let v = serde_json::to_value(&plain).unwrap();
        assert_eq!(crate::conn::format_of(VIA_KIND, &v), 1);
        assert!(v.get("layers").is_none() && v.get("unused").is_none());
        let mut s = plain.clone();
        s.layers.insert(CopperLayer::Inner(1), 450_000);
        s.unused = Unused::RemoveKeepEnds;
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(crate::conn::format_of(VIA_KIND, &v), 3);
        assert_eq!(v["layers"], serde_json::json!({"in1": 450_000}));
        assert_eq!(v["unused"], "remove_keep_ends");
        let text = doc::to_string(&v, VIA_KIND, 3);
        let back: Via = doc::read(text.as_bytes(), "v.json", VIA_KIND, VIA_NEWEST).unwrap();
        assert_eq!(back, s);
        let e = doc::read::<Via>(text.as_bytes(), "v.json", VIA_KIND, NEWEST).unwrap_err();
        assert_eq!(e.code, Code::FormatTooNew);
    }

    /// ryueda 16.F: a back-drill writes format 4, reads back, and a via
    /// without one keeps its bytes; its span is drilled from the far
    /// surface.
    #[test]
    fn a_backdrill_round_trips_and_writes_format_4_only_when_set() {
        let plain = Via {
            net: "a".into(),
            at: [0, 0],
            drill_nm: 300_000,
            diameter_nm: 600_000,
            from: None,
            to: None,
            locked: false,
            layers: BTreeMap::new(),
            unused: Unused::Keep,
            backdrill: None,
        };
        let v = serde_json::to_value(&plain).unwrap();
        assert_eq!(crate::conn::format_of(VIA_KIND, &v), 1);
        assert!(v.get("backdrill").is_none());
        let mut s = plain.clone();
        s.backdrill = Some(Backdrill {
            from: CopperLayer::Inner(1),
            drill_nm: None,
        });
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(crate::conn::format_of(VIA_KIND, &v), 4);
        assert_eq!(v["backdrill"], serde_json::json!({"from": "in1"}));
        let text = doc::to_string(&v, VIA_KIND, 4);
        let back: Via = doc::read(text.as_bytes(), "v.json", VIA_KIND, VIA_NEWEST).unwrap();
        assert_eq!(back, s);
        let e = doc::read::<Via>(text.as_bytes(), "v.json", VIA_KIND, 3).unwrap_err();
        assert_eq!(e.code, Code::FormatTooNew);
        // in1 is nearer the top: drilled from the bottom up to in2.
        assert_eq!(s.backdrilled(4), Some((2, 3)));
        assert_eq!(s.backdrill_drill_nm(), Some(500_000));
        s.backdrill = Some(Backdrill {
            from: CopperLayer::Inner(2),
            drill_nm: Some(450_000),
        });
        assert_eq!(s.backdrilled(4), Some((0, 1)));
        assert_eq!(s.backdrill_drill_nm(), Some(450_000));
        // To the bottom: everything above it.
        s.backdrill = Some(Backdrill {
            from: CopperLayer::Bottom,
            drill_nm: None,
        });
        assert_eq!(s.backdrilled(4), Some((0, 2)));
        // A blind top-in1 via drilled to in1 from the bottom: nothing of
        // its span; to in2, outside it.
        s.to = Some(CopperLayer::Inner(1));
        s.backdrill = Some(Backdrill {
            from: CopperLayer::Inner(1),
            drill_nm: None,
        });
        assert_eq!(s.backdrilled(4), None);
        s.backdrill = Some(Backdrill {
            from: CopperLayer::Inner(2),
            drill_nm: None,
        });
        assert_eq!(s.backdrilled(4), None);
    }

    #[test]
    fn a_board_reads_and_writes_canonically() {
        let v = json!({
            "kind": BOARD_KIND, "format": 1, "name": "Main", "design": "board",
            "preset": "jlc-2l",
            "outline": {"start": [0, 0], "edges": [
                {"type": "line", "to": [10, 0]},
                {"type": "arc", "mid": [15, 5], "to": [10, 10]},
                {"type": "line", "to": [0, 10]},
                {"type": "line", "to": [0, 0]}]}
        });
        let b: Board =
            doc::from_value(v.clone(), "boards/b/board.json", BOARD_KIND, FORMAT).unwrap();
        assert_eq!(b.outline.edges.len(), 4);
        assert_eq!(doc::to_value(&b, BOARD_KIND, FORMAT), v);
    }

    #[test]
    fn copper_layers_are_named_by_position() {
        for (text, layer, at4) in [
            ("top", CopperLayer::Top, 0),
            ("in1", CopperLayer::Inner(1), 1),
            ("in2", CopperLayer::Inner(2), 2),
            ("bottom", CopperLayer::Bottom, 3),
        ] {
            assert_eq!(CopperLayer::parse(text), Some(layer));
            assert_eq!(CopperLayer::parse(&format!("copper.{text}")), Some(layer));
            assert_eq!(layer.index(4), Some(at4));
            assert_eq!(layer.name(), format!("copper.{text}"));
            assert_eq!(serde_json::to_value(layer).unwrap(), json!(text));
            assert_eq!(
                serde_json::from_value::<CopperLayer>(json!(text)).unwrap(),
                layer
            );
            assert_eq!(CopperLayer::at(at4, 4), layer);
        }
        assert_eq!(CopperLayer::Inner(1).index(2), None);
        assert_eq!(CopperLayer::Inner(3).index(4), None);
        assert_eq!(CopperLayer::Bottom.index(2), Some(1));
        for bad in ["in0", "in", "in01", "in33", "inner", "IN1"] {
            assert_eq!(CopperLayer::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn files_keep_format_1_until_they_hold_something_new() {
        let t = |layer: &str| json!({"net": "a", "layer": layer, "width_nm": 1, "points": [[0, 0], [1, 1]]});
        assert_eq!(crate::conn::format_of(TRACK_KIND, &t("top")), 1);
        assert_eq!(crate::conn::format_of(TRACK_KIND, &t("in1")), 2);
        assert_eq!(
            crate::conn::format_of(VIA_KIND, &json!({"net": "a", "at": [0, 0]})),
            1
        );
        assert_eq!(
            crate::conn::format_of(VIA_KIND, &json!({"net": "a", "at": [0, 0], "to": "in1"})),
            2
        );
        assert_eq!(crate::conn::format_of(BOARD_KIND, &json!({"name": "b"})), 1);
        assert_eq!(
            crate::conn::format_of(BOARD_KIND, &json!({"name": "b", "stackup": {}})),
            2
        );
        assert_eq!(
            crate::conn::format_of(PLACEMENT_KIND, &json!({"at": [0, 0]})),
            1
        );
        assert_eq!(
            crate::conn::format_of(PLACEMENT_KIND, &json!({"at": [0, 0], "side": "bottom"})),
            2
        );
        assert_eq!(crate::conn::format_of(HOLE_KIND, &json!({"at": [0, 0]})), 1);
        assert_eq!(crate::merge::newest(TRACK_KIND), Some(2));
        // What an envelope wrote (ryueda 9.C).
        let mcad = json!({"envelope": "e.json", "blake3": "x", "frame": {"origin_nm": [0, 0, 0], "rotation_q30": [1 << 30, 0, 0, 0]}});
        assert_eq!(
            crate::conn::format_of(
                BOARD_KIND,
                &json!({"name": "b", "stackup": {}, "mcad": mcad})
            ),
            3
        );
        assert_eq!(
            crate::conn::format_of(
                HOLE_KIND,
                &json!({"at": [0, 0], "mcad": {"item": "circle/a"}})
            ),
            2
        );
        assert_eq!(
            crate::conn::format_of(KEEPOUT_KIND, &json!({"keeps": [], "max_height_nm": 1})),
            2
        );
        assert_eq!(
            crate::conn::format_of(KEEPOUT_KIND, &json!({"keeps": []})),
            1
        );
        assert_eq!(crate::merge::newest(BOARD_KIND), Some(7));
        assert_eq!(crate::merge::newest(HOLE_KIND), Some(HOLE_NEWEST));
        assert_eq!(crate::merge::newest(KEEPOUT_KIND), Some(2));
    }

    #[test]
    fn a_placements_side_is_written_only_on_the_bottom() {
        let top = Placement {
            at: [1, 2],
            rotation_mdeg: 0,
            side: PlacementSide::Top,
            ..Placement::default()
        };
        assert_eq!(
            value(&top, PLACEMENT_KIND),
            json!({"kind": PLACEMENT_KIND, "format": 1, "at": [1, 2], "rotation_mdeg": 0})
        );
        let bottom = Placement {
            side: PlacementSide::Bottom,
            ..top.clone()
        };
        let v = value(&bottom, PLACEMENT_KIND);
        assert_eq!(v["side"], "bottom");
        assert_eq!(v["format"], 2);
        let back: Placement = doc::from_value(v, "p.json", PLACEMENT_KIND, NEWEST).unwrap();
        assert_eq!(back, bottom);
        let old: Placement = doc::from_value(
            json!({"kind": PLACEMENT_KIND, "format": 1, "at": [0, 0]}),
            "p.json",
            PLACEMENT_KIND,
            NEWEST,
        )
        .unwrap();
        assert_eq!(old.side, PlacementSide::Top);
    }

    /// #1814: a field override's own mirror is format 3 and round-trips
    /// byte for byte; a newer reader's format 3 is refused below it.
    #[test]
    fn a_fields_mirror_is_format_3_and_round_trips() {
        let v = json!({"kind": PLACEMENT_KIND, "format": 3, "at": [1, 2], "rotation_mdeg": 0,
            "fields": {"reference": {"mirrored": false}, "value": {"hidden": true}}});
        let p: Placement =
            doc::from_value(v.clone(), "p.json", PLACEMENT_KIND, PLACEMENT_NEWEST).unwrap();
        assert_eq!(p.fields.reference.as_ref().unwrap().mirrored, Some(false));
        assert_eq!(value(&p, PLACEMENT_KIND), v);
        let text = doc::to_string(&p, PLACEMENT_KIND, 3);
        let back: Placement =
            doc::read(text.as_bytes(), "p.json", PLACEMENT_KIND, PLACEMENT_NEWEST).unwrap();
        assert_eq!(doc::to_string(&back, PLACEMENT_KIND, 3), text);
        // A reader of format 2 says it's too new, not that a key is unknown.
        let e =
            doc::read::<Placement>(text.as_bytes(), "p.json", PLACEMENT_KIND, NEWEST).unwrap_err();
        assert_eq!(e.code, crate::error::Code::FormatTooNew);
        // Without the flag the same placement is format 2, byte for byte.
        let mut plain = p.clone();
        plain.fields.reference.as_mut().unwrap().mirrored = None;
        let v2 = value(&plain, PLACEMENT_KIND);
        assert_eq!(v2["format"], json!(2));
        let text2 = doc::to_string(&plain, PLACEMENT_KIND, 2);
        let back2: Placement =
            doc::read(text2.as_bytes(), "p.json", PLACEMENT_KIND, NEWEST).unwrap();
        assert_eq!(doc::to_string(&back2, PLACEMENT_KIND, 2), text2);
        let g = json!({"kind": DRAWING_KIND, "format": 2, "layer": "silk.bottom", "type": "text",
            "text": "GND", "at": [0, 0], "rotation_mdeg": 90_000, "size_nm": [1, 1],
            "thickness_nm": 1, "mirrored": false});
        let d: crate::footprint::Graphic =
            doc::from_value(g.clone(), "d.json", DRAWING_KIND, DRAWING_NEWEST).unwrap();
        assert_eq!(value(&d, DRAWING_KIND), g);
        let text = doc::to_string(&d, DRAWING_KIND, 2);
        let e = doc::read::<crate::footprint::Graphic>(text.as_bytes(), "d.json", DRAWING_KIND, 1)
            .unwrap_err();
        assert_eq!(e.code, crate::error::Code::FormatTooNew);
        let mut plain = g.clone();
        plain.as_object_mut().unwrap().remove("mirrored");
        plain["format"] = json!(1);
        let d: crate::footprint::Graphic =
            doc::from_value(plain.clone(), "d.json", DRAWING_KIND, DRAWING_NEWEST).unwrap();
        assert_eq!(
            value(&d, DRAWING_KIND),
            plain,
            "absent, a drawing stays format 1"
        );
        // Lines aligned to an edge (#2191): format 3, which a reader of 2
        // calls too new.
        let mut j = plain.clone();
        j["text"] = json!("07/2025\nRev. 1.0.1");
        j["justify"] = json!("left");
        j["format"] = json!(3);
        let d: crate::footprint::Graphic =
            doc::from_value(j.clone(), "d.json", DRAWING_KIND, DRAWING_NEWEST).unwrap();
        assert_eq!(value(&d, DRAWING_KIND), j);
        let text = doc::to_string(&d, DRAWING_KIND, 3);
        let e = doc::read::<crate::footprint::Graphic>(text.as_bytes(), "d.json", DRAWING_KIND, 2)
            .unwrap_err();
        assert_eq!(e.code, crate::error::Code::FormatTooNew);
        // Its own outline (#2331): format 4, which a reader of 3 calls too
        // new.
        j["outline"] = json!({"text": j["text"], "size_nm": [1, 1], "thickness_nm": 1,
            "justify": "left", "polygons": [[[[0, 0], [9, 0], [0, 9]]]]});
        j["format"] = json!(4);
        let d: crate::footprint::Graphic =
            doc::from_value(j.clone(), "d.json", DRAWING_KIND, DRAWING_NEWEST).unwrap();
        assert_eq!(value(&d, DRAWING_KIND), j);
        assert!(d.shape.outline().is_some());
        let text = doc::to_string(&d, DRAWING_KIND, 4);
        let e = doc::read::<crate::footprint::Graphic>(text.as_bytes(), "d.json", DRAWING_KIND, 3)
            .unwrap_err();
        assert_eq!(e.code, crate::error::Code::FormatTooNew);
    }

    #[test]
    fn constraints_groups_and_fields_are_format_2_and_round_trip() {
        let v = json!({"kind": PLACEMENT_KIND, "format": 2, "at": [1, 2], "rotation_mdeg": 0,
            "constraints": [{"near": "U1/7", "within_nm": 2_000_000},
                            {"edge": "left", "within_nm": 500_000},
                            {"side": "top"}],
            "group": "power stage",
            "fields": {"reference": {"at": [0, 1_500_000], "rotation_mdeg": 90_000}}});
        let p: Placement = doc::from_value(v.clone(), "p.json", PLACEMENT_KIND, NEWEST).unwrap();
        assert_eq!(p.constraints.len(), 3);
        assert_eq!(
            p.constraints[1],
            Constraint::Edge {
                edge: EdgeSide::Left,
                within_nm: 500_000
            }
        );
        assert_eq!(p.group.as_deref(), Some("power stage"));
        assert_eq!(
            p.fields.reference.as_ref().unwrap().at,
            Some([0, 1_500_000])
        );
        assert_eq!(value(&p, PLACEMENT_KIND), v);
        for one in [
            json!({"group": "g"}),
            json!({"fields": {"value": {"hidden": true}}}),
            json!({"constraints": [{"side": "bottom"}]}),
        ] {
            let mut x = json!({"at": [0, 0], "rotation_mdeg": 0});
            x.as_object_mut()
                .unwrap()
                .extend(one.as_object().unwrap().clone());
            assert_eq!(crate::conn::format_of(PLACEMENT_KIND, &x), 2, "{one}");
        }
        // A constraint with two kinds, or an unknown key, is refused.
        for bad in [
            json!([{"near": "U1", "edge": "left", "within_nm": 1}]),
            json!([{"near": "U1", "within": 1}]),
            json!([{"side": "top", "within_nm": 1}]),
        ] {
            let v = json!({"kind": PLACEMENT_KIND, "format": 2, "at": [0, 0], "constraints": bad});
            assert!(doc::from_value::<Placement>(v, "p.json", PLACEMENT_KIND, NEWEST).is_err());
        }
    }

    #[test]
    fn unknown_fields_are_refused() {
        let v = json!({"kind": PLACEMENT_KIND, "format": 1, "at": [0, 0], "flip": true});
        let e = doc::from_value::<Placement>(v, "p.json", PLACEMENT_KIND, FORMAT).unwrap_err();
        assert_eq!(e.code, crate::error::Code::InvalidDocument);
    }

    #[test]
    fn placement_names_round_trip() {
        assert_eq!(placement_name("s1/u1"), "s1.u1");
        assert_eq!(occurrence_of("s1.u1").as_deref(), Some("s1/u1"));
        assert_eq!(occurrence_of("r1").as_deref(), Some("r1"));
        assert_eq!(occurrence_of("S1.u1"), None);
        assert_eq!(occurrence_of("s1..u1"), None);
        let b = Id::parse("b", "board").unwrap();
        assert_eq!(
            placement_path(&b, "s1/u1"),
            "boards/b/placements/s1.u1.json"
        );
        assert_eq!(board_path(&b), "boards/b/board.json");
    }

    #[test]
    fn routes_read_and_write_canonically() {
        let t = json!({"kind": TRACK_KIND, "format": 1, "net": "rail:gnd", "layer": "bottom",
                       "width_nm": 250_000, "points": [[0, 0], [1_000_000, 0], [1_000_000, 2_000_000]]});
        let track: Track =
            doc::from_value(t.clone(), "boards/b/tracks/t1.json", TRACK_KIND, FORMAT).unwrap();
        assert_eq!(track.layer, CopperLayer::Bottom);
        assert_eq!(track.layer.index(2), Some(1));
        assert_eq!(track.layer.name(), "copper.bottom");
        assert_eq!(doc::to_value(&track, TRACK_KIND, FORMAT), t);
        let v = json!({"kind": VIA_KIND, "format": 1, "net": "sda", "at": [5, 6],
                       "drill_nm": 300_000, "diameter_nm": 600_000});
        let via: Via =
            doc::from_value(v.clone(), "boards/b/vias/v1.json", VIA_KIND, FORMAT).unwrap();
        assert_eq!(doc::to_value(&via, VIA_KIND, FORMAT), v);
        let h = json!({"kind": HOLE_KIND, "format": 1, "at": [5, 6], "drill_nm": 3_200_000});
        let hole: Hole =
            doc::from_value(h.clone(), "boards/b/holes/h1.json", HOLE_KIND, FORMAT).unwrap();
        assert_eq!(doc::to_value(&hole, HOLE_KIND, FORMAT), h);
        let bad = json!({"kind": TRACK_KIND, "format": 1, "net": "x", "layer": "in0",
                         "width_nm": 1, "points": [[0, 0], [1, 1]]});
        assert!(doc::from_value::<Track>(bad, "t.json", TRACK_KIND, FORMAT).is_err());
        let b = Id::parse("b", "board").unwrap();
        let t1 = Id::parse("t1", "track").unwrap();
        assert_eq!(route_path(&b, TRACKS, &t1), "boards/b/tracks/t1.json");
    }

    #[test]
    fn a_track_holds_points_or_a_path_and_a_path_is_format_2() {
        let path = json!({"start": [0, 0], "edges": [
            {"type": "line", "to": [1_000_000, 0]},
            {"type": "arc", "mid": [1_292_893, 70_711], "to": [1_707_107, 292_893]}]});
        let t = json!({"kind": TRACK_KIND, "format": 2, "net": "a", "layer": "top",
                       "width_nm": 250_000, "path": path});
        let track: Track = doc::from_value(t.clone(), "t.json", TRACK_KIND, NEWEST).unwrap();
        let edges = track.edges().unwrap();
        assert_eq!(edges.len(), 2);
        assert!(matches!(edges[1], ryu_board::geom::Edge::Arc(_)));
        assert_eq!(
            crate::conn::format_of(TRACK_KIND, &serde_json::to_value(&track).unwrap()),
            2
        );
        // Both, or neither, is a fault of the file.
        let mut both = t.clone();
        both["points"] = json!([[0, 0], [1, 1]]);
        let both: Track = doc::from_value(both, "t.json", TRACK_KIND, NEWEST).unwrap();
        assert!(both.edges().is_err());
        let mut neither = t;
        neither.as_object_mut().unwrap().remove("path");
        let neither: Track = doc::from_value(neither, "t.json", TRACK_KIND, NEWEST).unwrap();
        assert!(neither.edges().is_err());
        // An arc through three points in a line is refused.
        let mut flat = track.clone();
        flat.path = Some(Contour {
            start: [0, 0],
            edges: vec![Op::Arc {
                mid: [1, 0],
                to: [2, 0],
            }],
        });
        assert!(flat.edges().is_err());
        // A straight track stays `points`, format 1 on an outer layer.
        let straight =
            json!({"net": "a", "layer": "top", "width_nm": 1, "points": [[0, 0], [1, 1]]});
        assert_eq!(crate::conn::format_of(TRACK_KIND, &straight), 1);
        let locked = json!({"net": "a", "layer": "top", "width_nm": 1, "points": [[0, 0], [1, 1]], "locked": true});
        assert_eq!(crate::conn::format_of(TRACK_KIND, &locked), 2);
    }

    #[test]
    fn an_envelopes_thickness_writes_board_format_5() {
        let frame = json!({"origin_nm": [0, 0, 0], "rotation_q30": [1 << 30, 0, 0, 0]});
        let thick =
            json!({"envelope": "e.json", "blake3": "x", "thickness_nm": 1_600_000, "frame": frame});
        assert_eq!(
            crate::conn::format_of(BOARD_KIND, &json!({"name": "b", "mcad": thick})),
            5
        );
        let plain = json!({"envelope": "e.json", "blake3": "x", "frame": frame});
        assert_eq!(
            crate::conn::format_of(BOARD_KIND, &json!({"name": "b", "mcad": plain})),
            3
        );
        // An outlined text among its drawings is 7, and only while it is there.
        assert_eq!(
            crate::conn::format_of(BOARD_KIND, &json!({"name": "b", "outlined_texts": true})),
            7
        );
        assert_eq!(BOARD_NEWEST, 7);
    }

    #[test]
    fn a_stackups_build_data_writes_board_format_6() {
        let cu = json!({"kind": "copper", "thickness_nm": 35_000});
        let di = json!({"kind": "dielectric", "thickness_nm": 1_530_000});
        let plain = json!({"layers": [cu, di, cu]});
        assert_eq!(
            crate::conn::format_of(BOARD_KIND, &json!({"name": "b", "stackup": plain})),
            2
        );
        let plane = json!({"kind": "copper", "thickness_nm": 35_000, "role": "plane"});
        let core = json!({"kind": "dielectric", "thickness_nm": 1_530_000, "form": "core"});
        let frame = json!({"origin_nm": [0, 0, 0], "rotation_q30": [1 << 30, 0, 0, 0]});
        let mcad =
            json!({"envelope": "e.json", "blake3": "x", "thickness_nm": 1_600_000, "frame": frame});
        for stackup in [
            json!({"layers": [plane, di, cu]}),
            json!({"layers": [cu, core, cu]}),
            json!({"layers": [cu, di, cu], "finish": "enig"}),
            json!({"layers": [cu, di, cu], "spans": []}),
            json!({"layers": [cu, di, cu], "thickness_tolerance_ppm": 100_000}),
        ] {
            let b = json!({"name": "b", "stackup": stackup, "mcad": mcad});
            assert_eq!(crate::conn::format_of(BOARD_KIND, &b), 6, "{b}");
        }
    }
}
