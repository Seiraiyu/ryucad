//! Footprints: `library/footprints/<id>.json` (kind `ryueda.footprint`).
//! The whole footprint as KiCad has it, in nanometres and millidegrees
//! from its origin, y up: pads, graphics on layers, keepouts, the
//! reference and value fields, and where its 3D models sit. Layers are
//! ryueda's abstract names, mapped to a board's stackup in stage 7.
//! Footprints come from import (plan 0.D); nothing here authors them.

use crate::coord::METRE;
use crate::error::Code;
use crate::fault::Fault;
use crate::id::Id;
use crate::symbol::{Point, cross};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KIND: &str = "ryueda.footprint";
/// The newest format read; a footprint is written in [`format_of`]'s.
pub const FORMAT: u64 = 7;

impl Footprint {
    /// Whether a text or field carries its own `mirrored` (format 7).
    pub fn mirrors(&self) -> bool {
        self.graphics.values().any(|g| {
            matches!(
                g.shape,
                Shape::Text {
                    mirrored: Some(_),
                    ..
                }
            )
        }) || [&self.fields.reference, &self.fields.value]
            .into_iter()
            .flatten()
            .any(|f| f.mirrored.is_some())
    }
}

/// The format a footprint is written in: 7 when a text or field says
/// whether it reads mirrored (ryueda 26.B, #1814), 6 with an assembly correction
/// (ryueda 23.F), 5 when a pad says how it takes
/// paste (ryueda 16.B), 4 when it has jumpered pads
/// (ryueda 22.C), 3 when a pad has a stack or an unused rule (ryueda
/// 22.B), 2 when a model is a ryucad part (ryueda 9.B), else 1, so an
/// older ryueda reads every footprint written without them.
pub fn format_of(f: &Footprint) -> u64 {
    if f.mirrors() {
        return 7;
    }
    if !f.assembly.is_empty() {
        return 6;
    }
    // A pad's paste use (ryueda 16.B), or a standoff (ryueda 16.E,
    // question 2258).
    // A keepout's height too (16.E).
    // A declared net tie (ryueda 16.E) too.
    if f.pads.values().any(|p| p.paste.is_some())
        || f.standoff_nm.is_some()
        || !f.net_ties.is_empty()
        || f.keepouts.values().any(|k| k.max_height_nm.is_some())
    {
        return 5;
    }
    if !f.jumpers.is_empty() {
        return 4;
    }
    if f.pads
        .values()
        .any(|p| p.stack.is_some() || !p.unused.is_keep())
    {
        return 3;
    }
    // A stated height is format 2 as well (ryueda 9.C, question 1656).
    if f.height_nm.is_some() || f.models.iter().any(|m| matches!(m.model, Model::Ryucad(_))) {
        2
    } else {
        1
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Footprint {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default)]
    pub mount: Mount,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<Flag>,
    #[serde(flatten)]
    pub margins: Margins,
    /// By generated ID: pad numbers repeat (several `GND` pads, a thermal
    /// pad's array), so they can't key them.
    #[serde(default)]
    pub pads: BTreeMap<Id, Pad>,
    #[serde(default)]
    pub graphics: BTreeMap<Id, Graphic>,
    #[serde(default)]
    pub keepouts: BTreeMap<Id, Keepout>,
    #[serde(default)]
    pub fields: Fields,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<Placed>,
    /// Its tallest point above the board placed on top (ryueda 9.C):
    /// what height keepouts judge; ryucad's PCBA import measures it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_nm: Option<i64>,
    /// How far its body's underside stands off the board (ryueda 16.E):
    /// a part's height span is `[standoff_nm, height_nm]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standoff_nm: Option<i64>,
    /// Pads joined inside the part (KiCad's jumper pad groups; ryueda
    /// 22.C): each group by pad number, a group of one number every pad
    /// of that number. Connectivity takes a group's pads as joined, so
    /// the board needs no copper between them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jumpers: Vec<Vec<String>>,
    /// Pads a declared net tie joins (KiCad's `net_tie_pad_groups`; ryueda
    /// 16.E): the board judges copper between them as the tie, not a
    /// short, when the part's jumper is bridged. Format 5.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub net_ties: Vec<Vec<String>>,
    /// How each fabricator's assembly service turns the part from the
    /// placement's rotation, by assembly form (ryueda 23.F, #1608):
    /// measured in its viewer, never guessed. Format 6.
    #[serde(default, skip_serializing_if = "Assembly::is_empty")]
    pub assembly: Assembly,
}

/// A part's assembly corrections (ryueda 23.F, #1608): by assembly form's
/// name (`jlc`), the turn that form's service needs added to the
/// placement's rotation, in millidegrees, a multiple of 90° in
/// `[0, 360°)`. A library component's override its footprint's, form by
/// form.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Assembly {
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub rotation_mdeg: BTreeMap<String, i64>,
}

impl Assembly {
    pub fn is_empty(&self) -> bool {
        self.rotation_mdeg.is_empty()
    }

    /// Each correction that isn't one: a form name that isn't an ID's
    /// shape, or a turn that isn't a multiple of 90° in `[0, 360°)`, with
    /// its pointer under `at` (`/assembly`).
    pub fn faults(&self, at: &str) -> Vec<Fault> {
        let mut out = Vec::new();
        for (form, mdeg) in &self.rotation_mdeg {
            let pointer = format!("{at}/rotation_mdeg/{form}");
            if Id::parse(form, "assembly form").is_err() {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        format!("{form:?} isn't an assembly form's name"),
                    )
                    .with("pointer", &pointer)
                    .with("reason", "assembly_form"),
                );
            }
            if !(0..360_000).contains(mdeg) || mdeg % 90_000 != 0 {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        format!(
                            "the {form} correction {mdeg} mdeg isn't 0, 90, 180 or 270 degrees"
                        ),
                    )
                    .with("pointer", &pointer)
                    .with("reason", "assembly_rotation"),
                );
            }
        }
        out
    }
}

/// How the footprint is mounted, as a placement file reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mount {
    Smd,
    Through,
    #[default]
    Unspecified,
}

/// KiCad's footprint attributes besides how it is mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    BoardOnly,
    ExcludeFromPos,
    ExcludeFromBom,
    AllowMissingCourtyard,
    AllowSoldermaskBridges,
    Dnp,
    /// All its pads are test points (ryueda 16.G): KiCad's `TestPoint`
    /// library's footprints. One pad alone is by its own property.
    Testpoint,
}

/// Mask, paste and clearance settings: a footprint's apply to its pads
/// that have none of their own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_margin_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_margin_nm: Option<i64>,
    /// Of the pad's size, in millionths (negative shrinks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste_ratio_ppm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone_connect: Option<ZoneConnect>,
}

/// Whether an angle is within one turn either way, `-360°` to `360°`:
/// what every rotation and angle in a footprint, symbol, placement or
/// board drawing must be (7.F's review, round 3: a pad at i64::MIN
/// overflowed when a board placed it).
pub fn within_a_turn(mdeg: i64) -> bool {
    (-360_000..=360_000).contains(&mdeg)
}

/// A fault for an angle outside one turn, at `pointer`.
pub(crate) fn turn_fault(code: Code, pointer: &str) -> Fault {
    Fault::error(code, "an angle outside one turn (-360 to 360 degrees)").with("pointer", pointer)
}

/// Every length margins hold (7.F's review: each is judged against the
/// range, so no shape built from it overflows).
fn margin_lengths(m: &Margins) -> Vec<i64> {
    [m.mask_margin_nm, m.paste_margin_nm, m.clearance_nm]
        .into_iter()
        .flatten()
        .collect()
}

/// How copper pours meet a pad.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ZoneConnect {
    None,
    Thermal,
    Solid,
    /// Thermal reliefs on through-hole pads, solid on the rest.
    ThermalThrough,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pad {
    /// The pad's number, which library components map pins to; none for a
    /// mechanical pad.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<String>,
    pub kind: PadKind,
    pub shape: PadShape,
    pub at: Point,
    #[serde(default)]
    pub rotation_mdeg: i64,
    /// Width and height before rotation.
    pub size: [i64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drill: Option<Drill>,
    pub layers: Vec<String>,
    #[serde(flatten)]
    pub margins: Margins,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal: Option<Thermal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub property: Option<PadProperty>,
    /// The length of the bond inside the package, for length matching.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub die_length_nm: Option<i64>,
    /// Its copper per layer where it differs from the top's (a through
    /// pad only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<PadStack>,
    /// Its copper on layers where nothing of its net connects.
    #[serde(default, skip_serializing_if = "Unused::is_keep")]
    pub unused: Unused,
    /// Whether it takes paste (ryueda 16.B): `none` has no opening whatever
    /// its layers say; `forbidden` must never have one (DRC's
    /// `drc_paste_forbidden`), as the Tag-Connect's contacts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<PasteUse>,
}

/// How a pad takes paste (ryueda 16.B).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PasteUse {
    None,
    Forbidden,
}

impl Pad {
    /// Its shape and size on copper layer `l`, in the footprint's frame
    /// (unflipped: `Bottom` is the footprint's own bottom).
    pub fn layer_pad(&self, l: crate::board::file::CopperLayer) -> (&PadShape, [i64; 2]) {
        use crate::board::file::CopperLayer;
        let s = self.stack.as_ref();
        let named = s.and_then(|s| s.layers.get(&l));
        let side = match l {
            CopperLayer::Top => None,
            CopperLayer::Bottom => s.and_then(|s| s.bottom.as_ref()),
            CopperLayer::Inner(_) => s.and_then(|s| s.inner.as_ref()),
        };
        match named.or(side) {
            Some(lp) => (&lp.shape, lp.size),
            None => (&self.shape, self.size),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PadKind {
    Smd,
    /// Plated through.
    Through,
    /// An edge connector's finger: copper, no paste.
    Connector,
    /// A non-plated hole.
    Npth,
}

/// What happens to a via's or through pad's copper on a layer where
/// nothing of its net connects (ryueda 22.B, #1402; Altium's unused pad
/// removal, KiCad's `remove_unused_layers` and `keep_end_layers`).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Unused {
    /// Copper on every layer it spans.
    #[default]
    Keep,
    /// None on an unconnected layer.
    Remove,
    /// None on an unconnected layer but its span's first and last.
    RemoveKeepEnds,
}

impl Unused {
    pub fn is_keep(&self) -> bool {
        *self == Unused::Keep
    }

    /// `keep`, `remove`, `remove_keep_ends`.
    pub fn parse(text: &str) -> Option<Unused> {
        match text {
            "keep" => Some(Unused::Keep),
            "remove" => Some(Unused::Remove),
            "remove_keep_ends" => Some(Unused::RemoveKeepEnds),
            _ => None,
        }
    }
}

/// A pad's shape and size on one copper layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerPad {
    pub shape: PadShape,
    pub size: [i64; 2],
}

/// A through pad's copper where it differs from its top (`shape` and
/// `size`): every inner layer, the bottom, or named layers (ryueda 22.B,
/// #1402). A named layer wins over `inner` and `bottom`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PadStack {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner: Option<LayerPad>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<LayerPad>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<crate::board::file::CopperLayer, LayerPad>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PadProperty {
    Bga,
    FiducialGlobal,
    FiducialLocal,
    Testpoint,
    Heatsink,
    Castellated,
    Mechanical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    Circle,
    Rect,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum PadShape {
    Circle,
    Rect,
    Oval,
    /// A rectangle whose sides lean by `delta` (KiCad's rect_delta).
    Trapezoid {
        delta: [i64; 2],
    },
    /// Corners rounded by a radius of `ratio_ppm` millionths of the
    /// smaller side.
    Roundrect {
        ratio_ppm: i64,
    },
    /// `corners` cut by `ratio_ppm` millionths of the smaller side, the
    /// others rounded by `round_ratio_ppm`.
    Chamfered {
        ratio_ppm: i64,
        corners: Vec<Corner>,
        #[serde(default)]
        round_ratio_ppm: i64,
    },
    /// An anchor pad (its size) and primitives drawn in the pad's frame.
    Custom {
        anchor: Anchor,
        primitives: Vec<Shape>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "shape", rename_all = "snake_case", deny_unknown_fields)]
pub enum Drill {
    Round {
        diameter_nm: i64,
        #[serde(default)]
        offset: Point,
    },
    Slot {
        size: [i64; 2],
        #[serde(default)]
        offset: Point,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thermal {
    pub spoke_nm: i64,
    pub gap_nm: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_mdeg: Option<i64>,
}

/// A drawn shape: on a layer as a graphic, or in a custom pad's frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Shape {
    Line {
        start: Point,
        end: Point,
        width_nm: i64,
    },
    Rect {
        start: Point,
        end: Point,
        width_nm: i64,
        #[serde(default)]
        fill: bool,
    },
    /// Through three points, start to end by way of `mid`.
    Arc {
        start: Point,
        mid: Point,
        end: Point,
        width_nm: i64,
    },
    Circle {
        center: Point,
        radius_nm: i64,
        width_nm: i64,
        #[serde(default)]
        fill: bool,
    },
    Polygon {
        points: Vec<Point>,
        width_nm: i64,
        #[serde(default)]
        fill: bool,
    },
    Bezier {
        points: [Point; 4],
        width_nm: i64,
    },
    Text {
        text: String,
        at: Point,
        #[serde(default)]
        rotation_mdeg: i64,
        /// Character width and height.
        size_nm: [i64; 2],
        #[serde(default)]
        thickness_nm: i64,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hidden: bool,
        /// Drawn reflected about its own vertical axis (#1814): absent,
        /// a board drawing on a bottom layer reads mirrored and any other
        /// text doesn't; a part on the bottom mirrors it again.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mirrored: Option<bool>,
        /// Which edge of the block a text of several lines aligns them to
        /// (#2191): a board drawing's only, absent where each is centred.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        justify: Option<Justify>,
        /// What it looks like in the font its designer chose (#2331): a
        /// board drawing's only, from an import.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<Box<Outline>>,
    },
}

/// A text's own outline (#2331), kept from the file it was imported from:
/// its filled polygons, and the words and sizes they were drawn for. A text
/// that no longer says so is drawn in ryueda's own font.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Outline {
    pub text: String,
    pub size_nm: [i64; 2],
    #[serde(default)]
    pub thickness_nm: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub justify: Option<Justify>,
    /// Each a boundary and then its holes, in the text's own frame: as it
    /// reads, about its place, before it is turned or mirrored.
    pub polygons: Vec<Vec<Vec<Point>>>,
}

/// The edge a text's lines align to, as the text reads: a mirrored one's
/// left is where its lines start too.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema, clap::ValueEnum,
)]
#[serde(rename_all = "snake_case")]
pub enum Justify {
    Left,
    Right,
}

impl Shape {
    /// Every point it is drawn through.
    pub fn points(&self) -> Vec<Point> {
        match self {
            Shape::Line { start, end, .. } | Shape::Rect { start, end, .. } => vec![*start, *end],
            Shape::Arc {
                start, mid, end, ..
            } => vec![*start, *mid, *end],
            Shape::Circle { center, .. } => vec![*center],
            Shape::Polygon { points, .. } => points.clone(),
            Shape::Bezier { points, .. } => points.to_vec(),
            Shape::Text { at, .. } => vec![*at],
        }
    }

    /// Every point it is drawn through, to move (ryueda 7.F).
    pub fn points_mut(&mut self) -> Vec<&mut Point> {
        match self {
            Shape::Line { start, end, .. } | Shape::Rect { start, end, .. } => vec![start, end],
            Shape::Arc {
                start, mid, end, ..
            } => vec![start, mid, end],
            Shape::Circle { center, .. } => vec![center],
            Shape::Polygon { points, .. } => points.iter_mut().collect(),
            Shape::Bezier { points, .. } => points.iter_mut().collect(),
            Shape::Text { at, .. } => vec![at],
        }
    }

    /// The edge its lines align to, for a text that says so.
    fn justify(&self) -> Option<Justify> {
        match self {
            Shape::Text { justify, .. } => *justify,
            _ => None,
        }
    }

    /// The outline it is drawn by: its own, while it still has the words,
    /// sizes and alignment the outline was drawn for (#2331).
    pub fn outline(&self) -> Option<&Outline> {
        match self {
            Shape::Text {
                text,
                size_nm,
                thickness_nm,
                justify,
                outline: Some(o),
                ..
            } => ((&o.text, &o.size_nm, &o.thickness_nm, &o.justify)
                == (text, size_nm, thickness_nm, justify))
                .then_some(&**o),
            _ => None,
        }
    }

    /// Whether it holds an outline, drawn by it or not.
    pub fn has_outline(&self) -> bool {
        matches!(
            self,
            Shape::Text {
                outline: Some(_),
                ..
            }
        )
    }

    /// Its sizes: widths, radii, text sizes.
    fn sizes(&self) -> Vec<i64> {
        match self {
            Shape::Line { width_nm, .. }
            | Shape::Rect { width_nm, .. }
            | Shape::Arc { width_nm, .. }
            | Shape::Polygon { width_nm, .. }
            | Shape::Bezier { width_nm, .. } => vec![*width_nm],
            Shape::Circle {
                radius_nm,
                width_nm,
                ..
            } => vec![*radius_nm, *width_nm],
            Shape::Text {
                size_nm,
                thickness_nm,
                ..
            } => vec![size_nm[0], size_nm[1], *thickness_nm],
        }
    }
}

const ONLY_DRAWINGS_JUSTIFY: &str = "only a board drawing's text takes `justify`";
const ONLY_DRAWINGS_OUTLINE: &str = "only a board drawing's text takes `outline`";

/// A shape on a layer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Graphic {
    pub layer: String,
    #[serde(flatten)]
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keepout {
    pub polygon: Vec<Point>,
    pub keeps: Vec<Keep>,
    pub layers: Vec<String>,
    /// An access keepout's height (ryueda 16.E, format 5): other parts
    /// taller than this, on its side, may not reach under it; 0 keeps
    /// every part out (a programming clip's legs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height_nm: Option<i64>,
}

/// What a keepout keeps out.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Keep {
    Copper,
    Vias,
    Tracks,
    Pads,
    Pours,
    /// Parts (their courtyards) on a side the keepout's outer layer names
    /// (ryueda 7.C).
    Placements,
    /// Drills whose span reaches the keepout's layer (ryueda 7.C).
    Holes,
}

/// Where the reference designator and the value are written: their
/// places, not their font (the style's).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fields {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<Field>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Field>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Field {
    pub layer: String,
    pub at: Point,
    #[serde(default)]
    pub rotation_mdeg: i64,
    pub size_nm: [i64; 2],
    #[serde(default)]
    pub thickness_nm: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Drawn reflected about its own vertical axis in the footprint's
    /// frame (#1814); a part on the bottom mirrors it again.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirrored: Option<bool>,
}

/// A 3D model where the footprint puts it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placed {
    pub model: Model,
    #[serde(default)]
    pub offset_nm: [i64; 3],
    #[serde(default)]
    pub rotation_mdeg: [i64; 3],
    /// In millionths along x, y and z.
    #[serde(default = "unit_scale")]
    pub scale_ppm: [i64; 3],
}

fn unit_scale() -> [i64; 3] {
    [1_000_000; 3]
}

/// What a 3D model is: a STEP file, or a ryucad part (ryueda 9.B).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Model {
    Step(StepModel),
    /// A ryucad project's part (ryueda 9.B, design 1037): `project`
    /// relative to this project's root, `rev` as ryucad's instances take
    /// it (`working`, a Git revision, `label:<L>`). Written at format 2.
    Ryucad(RyucadModel),
}

/// A part of a ryucad project in the same repository.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RyucadModel {
    pub project: String,
    pub part: String,
    pub rev: String,
}

/// A STEP file committed under `library/models/`, by its bytes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepModel {
    pub path: String,
    pub blake3: String,
}

/// Whether ryueda knows `layer`: `copper.top`, `copper.bottom`,
/// `copper.inner` (every inner layer), `copper.all`, the top and bottom
/// of `mask`, `paste`, `silk`, `fab`, `courtyard` and `adhesive`, `edge`
/// (the board's outline, cut by the footprint), `margin` (keep clear of
/// the edge), the documentation layers `drawings`, `comments`, `eco.1`
/// and `eco.2`, and `user.1` to `user.45`.
pub fn layer_known(layer: &str) -> bool {
    const SIDED: [&str; 6] = ["mask", "paste", "silk", "fab", "courtyard", "adhesive"];
    const PLAIN: [&str; 6] = ["edge", "margin", "drawings", "comments", "eco.1", "eco.2"];
    if PLAIN.contains(&layer) {
        return true;
    }
    if let Some(n) = layer.strip_prefix("user.") {
        // Written as the number is: `user.01` isn't `user.1`.
        return !n.starts_with('0')
            && n.bytes().all(|b| b.is_ascii_digit())
            && n.parse::<u32>().is_ok_and(|n| (1..=45).contains(&n));
    }
    match layer.split_once('.') {
        Some(("copper", s)) => ["top", "bottom", "inner", "all"].contains(&s),
        Some((l, s)) => SIDED.contains(&l) && ["top", "bottom"].contains(&s),
        None => false,
    }
}

/// Whether segments `a b` and `c d` cross or touch, exactly.
pub(crate) fn segments_meet(a: Point, b: Point, c: Point, d: Point) -> bool {
    let (d1, d2) = (cross(c, d, a).signum(), cross(c, d, b).signum());
    let (d3, d4) = (cross(a, b, c).signum(), cross(a, b, d).signum());
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    let on = |p: Point, q: Point, r: Point| {
        cross(p, q, r) == 0
            && r[0] >= p[0].min(q[0])
            && r[0] <= p[0].max(q[0])
            && r[1] >= p[1].min(q[1])
            && r[1] <= p[1].max(q[1])
    };
    on(c, d, a) || on(c, d, b) || on(a, b, c) || on(a, b, d)
}

/// Whether a closed polygon is simple: at least three points, and no two
/// sides that aren't neighbours meet. Only sides whose boxes meet are
/// tested, found by a sweep in x: an imported pour's contour has tens of
/// thousands of sides, and every load of its board judges it (#2345).
pub fn simple(points: &[Point]) -> bool {
    let n = points.len();
    if n < 3 {
        return false;
    }
    let side = |i: usize| (points[i], points[(i + 1) % n]);
    let span = |i: usize, axis: usize| {
        let (a, b) = side(i);
        (a[axis].min(b[axis]), a[axis].max(b[axis]))
    };
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_unstable_by_key(|&i| span(i, 0).0);
    for (at, &i) in order.iter().enumerate() {
        let (right, (low, high)) = (span(i, 0).1, span(i, 1));
        let (a, b) = side(i);
        for &j in &order[at + 1..] {
            if span(j, 0).0 > right {
                break;
            }
            let (l, h) = span(j, 1);
            if h < low || l > high || (i + 1) % n == j || (j + 1) % n == i {
                continue;
            }
            let (c, d) = side(j);
            if segments_meet(a, b, c, d) {
                return false;
            }
        }
    }
    true
}

/// Why a shape can't be drawn, if it can't.
pub(crate) fn undrawable(s: &Shape) -> Option<&'static str> {
    if s.sizes().iter().any(|v| *v < 0) {
        return Some("a width or size is negative");
    }
    match s {
        Shape::Rect { start, end, .. } if start[0] == end[0] || start[1] == end[1] => {
            Some("a rectangle's corners differ in x and in y")
        }
        Shape::Arc {
            start, mid, end, ..
        } if cross(*start, *mid, *end) == 0 => Some("an arc's three points can't be collinear"),
        Shape::Circle { radius_nm, .. } if *radius_nm <= 0 => Some("a circle's radius is positive"),
        Shape::Polygon { points, .. } if points.len() < 3 => {
            Some("a polygon has at least three points")
        }
        Shape::Text { text, size_nm, .. }
            if text.is_empty() || size_nm[0] <= 0 || size_nm[1] <= 0 =>
        {
            Some("a text has characters and a positive size")
        }
        _ => None,
    }
}

/// Why a pad can't be made, if it can't.
fn unmakeable(p: &Pad) -> Option<String> {
    let [w, h] = p.size;
    if w <= 0 || h <= 0 {
        return Some("its size isn't positive".into());
    }
    match &p.shape {
        PadShape::Roundrect { ratio_ppm } if !(0..=500_000).contains(ratio_ppm) => {
            return Some("a corner ratio is from 0 to half (500000 ppm)".into());
        }
        PadShape::Chamfered {
            ratio_ppm,
            round_ratio_ppm,
            ..
        } if !(0..=500_000).contains(ratio_ppm) || !(0..=500_000).contains(round_ratio_ppm) => {
            return Some("a chamfer or corner ratio is from 0 to half (500000 ppm)".into());
        }
        PadShape::Trapezoid { delta }
            if delta[0].unsigned_abs() >= h.unsigned_abs()
                || delta[1].unsigned_abs() >= w.unsigned_abs() =>
        {
            return Some("a trapezoid's lean is smaller than its sides".into());
        }
        PadShape::Custom { primitives, .. } => {
            for s in primitives {
                if let Some(why) = undrawable(s) {
                    return Some(format!("a primitive: {why}"));
                }
                if s.justify().is_some() {
                    return Some(format!("a primitive: {ONLY_DRAWINGS_JUSTIFY}"));
                }
                if s.has_outline() {
                    return Some(format!("a primitive: {ONLY_DRAWINGS_OUTLINE}"));
                }
                if let Shape::Polygon { points, .. } = s
                    && !simple(points)
                {
                    return Some("a primitive polygon crosses itself".into());
                }
            }
        }
        _ => {}
    }
    let holed = matches!(p.kind, PadKind::Through | PadKind::Npth);
    match (&p.drill, holed) {
        (None, true) => return Some("a through or non-plated pad has a drill".into()),
        (Some(_), false) => return Some("an SMD or connector pad has no drill".into()),
        (Some(d), true) => {
            let (dw, dh, off) = match d {
                Drill::Round {
                    diameter_nm,
                    offset,
                } => (*diameter_nm, *diameter_nm, offset),
                Drill::Slot { size, offset } => (size[0], size[1], offset),
            };
            if dw <= 0 || dh <= 0 {
                return Some("its drill's size isn't positive".into());
            }
            // In the pad's own frame, so its rotation doesn't matter.
            // Wide, so no offset or size overflows (7.F's review).
            let fits =
                |o: i64, d: i64, s: i64| 2 * i128::from(o).abs() + i128::from(d) <= i128::from(s);
            if !(fits(off[0], dw, w) && fits(off[1], dh, h)) {
                return Some("its drill reaches outside the pad".into());
            }
        }
        (None, false) => {}
    }
    if (p.stack.is_some() || !p.unused.is_keep()) && !matches!(p.kind, PadKind::Through) {
        return Some("only a through pad has a stack or an unused rule".into());
    }
    if let Some(st) = &p.stack {
        let mut sizes = st.inner.iter().chain(&st.bottom).chain(st.layers.values());
        if sizes.any(|lp| lp.size[0] <= 0 || lp.size[1] <= 0) {
            return Some("a stack's sizes are positive".into());
        }
    }
    if p.layers.is_empty() {
        return Some("it is on no layer".into());
    }
    None
}

impl Footprint {
    /// What the footprint's checks find, each with its JSON pointer: pads
    /// that can't be made, graphics that can't be drawn, layers ryueda
    /// doesn't know, anything past a metre, and (a warning) no courtyard.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        let far = |v: i64| v.unsigned_abs() > METRE as u64;
        let far_points = |ps: &[Point]| ps.iter().any(|p| far(p[0]) || far(p[1]));
        let layers = |list: &[String], ptr: &str, out: &mut Vec<Fault>| {
            for (i, l) in list.iter().enumerate() {
                if !layer_known(l) {
                    out.push(
                        Fault::error(
                            Code::LibraryLayerUnknown,
                            format!("layer {l:?} isn't one ryueda knows"),
                        )
                        .with("pointer", format!("{ptr}/{i}"))
                        .with("layer", l),
                    );
                }
            }
        };
        for (id, p) in &self.pads {
            let ptr = format!("/pads/{id}");
            let mut points = vec![p.at];
            if let PadShape::Custom { primitives, .. } = &p.shape {
                points.extend(primitives.iter().flat_map(Shape::points));
            }
            // Past a metre, a pad's shape isn't judged further: exact tests
            // on such coordinates could overflow (7.F's review).
            // Every length the pad holds, not only its points and size:
            // its primitives' widths, margins, thermal, drill and bond
            // (a field sized i64::MAX overflowed its text, 7.F's review).
            let mut lengths = vec![p.size[0], p.size[1]];
            if let PadShape::Custom { primitives, .. } = &p.shape {
                lengths.extend(primitives.iter().flat_map(Shape::sizes));
            }
            if let PadShape::Trapezoid { delta } = &p.shape {
                lengths.extend(delta);
            }
            lengths.extend(margin_lengths(&p.margins));
            if let Some(t) = &p.thermal {
                lengths.extend([t.spoke_nm, t.gap_nm]);
            }
            match &p.drill {
                Some(Drill::Round {
                    diameter_nm,
                    offset,
                }) => lengths.extend([*diameter_nm, offset[0], offset[1]]),
                Some(Drill::Slot { size, offset }) => {
                    lengths.extend([size[0], size[1], offset[0], offset[1]])
                }
                None => {}
            }
            lengths.extend(p.die_length_nm);
            let out_of_range = far_points(&points) || lengths.into_iter().any(far);
            if !out_of_range && let Some(why) = unmakeable(p) {
                out.push(
                    Fault::error(Code::LibraryPadInvalid, format!("pad {id}: {why}"))
                        .with("pointer", &ptr),
                );
            }
            layers(&p.layers, &format!("{ptr}/layers"), &mut out);
            if !within_a_turn(p.rotation_mdeg) {
                out.push(turn_fault(
                    Code::LibraryOutOfRange,
                    &format!("{ptr}/rotation_mdeg"),
                ));
            }
            if let PadShape::Custom { primitives, .. } = &p.shape {
                for (k, x) in primitives.iter().enumerate() {
                    if let Shape::Text { rotation_mdeg, .. } = x
                        && !within_a_turn(*rotation_mdeg)
                    {
                        out.push(turn_fault(
                            Code::LibraryOutOfRange,
                            &format!("{ptr}/shape/primitives/{k}/rotation_mdeg"),
                        ));
                    }
                }
            }
            if p.thermal
                .as_ref()
                .and_then(|t| t.angle_mdeg)
                .is_some_and(|a| !within_a_turn(a))
            {
                out.push(turn_fault(
                    Code::LibraryOutOfRange,
                    &format!("{ptr}/thermal/angle_mdeg"),
                ));
            }
            if out_of_range {
                out.push(
                    Fault::error(
                        Code::LibraryOutOfRange,
                        format!("pad {id} reaches past a metre from the origin"),
                    )
                    .with("pointer", &ptr),
                );
            }
        }
        for (id, g) in &self.graphics {
            let ptr = format!("/graphics/{id}");
            let out_of_range =
                far_points(&g.shape.points()) || g.shape.sizes().into_iter().any(far);
            if !out_of_range && let Some(why) = undrawable(&g.shape) {
                out.push(
                    Fault::error(Code::LibraryGraphicInvalid, format!("{id}: {why}"))
                        .with("pointer", &ptr),
                );
            }
            layers(std::slice::from_ref(&g.layer), &ptr, &mut out);
            if g.shape.justify().is_some() {
                out.push(
                    Fault::error(
                        Code::LibraryGraphicInvalid,
                        format!("{id}: {ONLY_DRAWINGS_JUSTIFY}"),
                    )
                    .with("pointer", format!("{ptr}/justify")),
                );
            }
            if g.shape.has_outline() {
                out.push(
                    Fault::error(
                        Code::LibraryGraphicInvalid,
                        format!("{id}: {ONLY_DRAWINGS_OUTLINE}"),
                    )
                    .with("pointer", format!("{ptr}/outline")),
                );
            }
            if let Shape::Text { rotation_mdeg, .. } = &g.shape
                && !within_a_turn(*rotation_mdeg)
            {
                out.push(turn_fault(
                    Code::LibraryOutOfRange,
                    &format!("{ptr}/rotation_mdeg"),
                ));
            }
            if out_of_range {
                out.push(
                    Fault::error(
                        Code::LibraryOutOfRange,
                        format!("{id} reaches past a metre from the origin"),
                    )
                    .with("pointer", &ptr),
                );
            }
        }
        for (id, k) in &self.keepouts {
            let ptr = format!("/keepouts/{id}");
            let out_of_range = far_points(&k.polygon);
            if (!out_of_range && !simple(&k.polygon)) || k.keeps.is_empty() || k.layers.is_empty() {
                out.push(
                    Fault::error(
                        Code::LibraryGraphicInvalid,
                        format!(
                            "keepout {id}: a simple polygon, keeping something out, on a layer"
                        ),
                    )
                    .with("pointer", &ptr),
                );
            }
            layers(&k.layers, &format!("{ptr}/layers"), &mut out);
            if out_of_range {
                out.push(
                    Fault::error(
                        Code::LibraryOutOfRange,
                        format!("keepout {id} reaches past a metre from the origin"),
                    )
                    .with("pointer", &ptr),
                );
            }
        }
        for (name, f) in [
            ("reference", &self.fields.reference),
            ("value", &self.fields.value),
        ] {
            let Some(f) = f else { continue };
            let ptr = format!("/fields/{name}");
            layers(std::slice::from_ref(&f.layer), &ptr, &mut out);
            let out_of_range = far_points(&[f.at])
                || far(f.size_nm[0])
                || far(f.size_nm[1])
                || far(f.thickness_nm);
            if !within_a_turn(f.rotation_mdeg) {
                out.push(turn_fault(
                    Code::LibraryOutOfRange,
                    &format!("{ptr}/rotation_mdeg"),
                ));
            }
            if f.size_nm[0] <= 0 || f.size_nm[1] <= 0 || f.thickness_nm < 0 {
                out.push(
                    Fault::error(
                        Code::LibraryGraphicInvalid,
                        format!("the {name} field's size isn't positive"),
                    )
                    .with("pointer", &ptr),
                );
            }
            if out_of_range {
                out.push(
                    Fault::error(
                        Code::LibraryOutOfRange,
                        format!("the {name} field reaches past a metre from the origin"),
                    )
                    .with("pointer", &ptr),
                );
            }
        }
        for (i, m) in self.models.iter().enumerate() {
            if !m.rotation_mdeg.iter().all(|a| within_a_turn(*a)) {
                out.push(turn_fault(
                    Code::LibraryOutOfRange,
                    &format!("/models/{i}/rotation_mdeg"),
                ));
            }
        }
        if margin_lengths(&self.margins).into_iter().any(far) {
            out.push(
                Fault::error(
                    Code::LibraryOutOfRange,
                    "a footprint margin reaches past a metre",
                )
                .with("pointer", ""),
            );
        }
        let courtyard = self
            .graphics
            .values()
            .any(|g| g.layer.starts_with("courtyard."));
        if !courtyard && !self.flags.contains(&Flag::AllowMissingCourtyard) {
            out.push(
                Fault::warning(
                    Code::LibraryCourtyardMissing,
                    "the footprint has no courtyard",
                )
                .with("pointer", "/graphics"),
            );
        }
        for (g, group) in self.jumpers.iter().enumerate() {
            for (i, n) in group.iter().enumerate() {
                if !self.pads.values().any(|p| p.number.as_deref() == Some(n)) {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("jumper group {g} names pad {n:?}, which the footprint hasn't"),
                        )
                        .with("pointer", format!("/jumpers/{g}/{i}"))
                        .with("reason", "jumper_pad_unknown"),
                    );
                }
            }
        }
        out.extend(self.assembly.faults("/assembly"));
        for (g, group) in self.net_ties.iter().enumerate() {
            for (i, n) in group.iter().enumerate() {
                if !self.pads.values().any(|p| p.number.as_deref() == Some(n)) {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("net tie {g} names pad {n:?}, which the footprint hasn't"),
                        )
                        .with("pointer", format!("/net_ties/{g}/{i}"))
                        .with("reason", "jumper_pad_unknown"),
                    );
                }
            }
        }
        out
    }

    /// The jumper group pad number `n` is in.
    pub fn jumper_of(&self, n: &str) -> Option<usize> {
        self.jumpers.iter().position(|g| g.iter().any(|x| x == n))
    }

    /// The pad numbers, each once, in order. An NPTH hole numbered `""`
    /// has none: it is a hole, with no pin to want (#1573).
    pub fn numbers(&self) -> std::collections::BTreeSet<&str> {
        self.pads
            .values()
            .filter(|p| !(p.kind == PadKind::Npth && p.number.as_deref() == Some("")))
            .filter_map(|p| p.number.as_deref())
            .collect()
    }
}

#[cfg(test)]
pub(crate) mod tests {

    /// ryueda 16.G: `testpoint` reads and writes as the flag.
    #[test]
    fn the_testpoint_flag_reads_and_writes() {
        let f: Flag = serde_json::from_value(serde_json::json!("testpoint")).unwrap();
        assert_eq!(f, Flag::Testpoint);
        assert_eq!(serde_json::to_value(Flag::Testpoint).unwrap(), "testpoint");
    }
    use super::*;
    use crate::doc;
    use serde_json::{Value, json};

    /// An 0402 resistor's footprint, as KiCad draws it (in nanometres).
    #[test]
    fn a_pad_says_it_takes_no_paste_or_must_never_at_format_5() {
        let mut f = r0402();
        assert_eq!(format_of(&f), 1);
        let id = f.pads.keys().next().unwrap().clone();
        f.pads.get_mut(&id).unwrap().paste = Some(PasteUse::Forbidden);
        assert_eq!(format_of(&f), 5);
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(v["pads"][id.as_str()]["paste"], "forbidden");
        let back: Footprint = serde_json::from_value(v).unwrap();
        assert_eq!(back.pads[&id].paste, Some(PasteUse::Forbidden));
        let none: PasteUse = serde_json::from_value(serde_json::json!("none")).unwrap();
        assert_eq!(none, PasteUse::None);
    }

    pub fn r0402() -> Footprint {
        let v = json!({
            "kind": KIND, "format": 1, "name": "R_0402_1005Metric", "mount": "smd",
            "pads": {
                "p1": {"number": "1", "kind": "smd", "shape": {"type": "roundrect", "ratio_ppm": 250_000},
                       "at": [-510_000, 0], "size": [540_000, 640_000], "layers": ["copper.top", "mask.top", "paste.top"]},
                "p2": {"number": "2", "kind": "smd", "shape": {"type": "roundrect", "ratio_ppm": 250_000},
                       "at": [510_000, 0], "size": [540_000, 640_000], "layers": ["copper.top", "mask.top", "paste.top"]}
            },
            "graphics": {
                "g1": {"layer": "courtyard.top", "type": "rect", "start": [-930_000, 470_000], "end": [930_000, -470_000], "width_nm": 50_000},
                "g2": {"layer": "fab.top", "type": "rect", "start": [-500_000, 250_000], "end": [500_000, -250_000], "width_nm": 100_000}
            },
            "fields": {
                "reference": {"layer": "silk.top", "at": [0, 1_170_000], "size_nm": [1_000_000, 1_000_000], "thickness_nm": 150_000},
                "value": {"layer": "fab.top", "at": [0, -1_170_000], "size_nm": [1_000_000, 1_000_000], "thickness_nm": 150_000}
            },
            "models": [{"model": {"step": {"path": "library/models/r_0402_1005metric.step", "blake3": "0".repeat(64)}}}]
        });
        doc::from_value(v, "library/footprints/r_0402_1005metric.json", KIND, FORMAT).unwrap()
    }

    #[test]
    fn jumpers_are_format_4_and_name_pads_the_footprint_has() {
        let mut f = through();
        assert_eq!(format_of(&f), 1);
        let numbers: Vec<String> = f.numbers().into_iter().map(str::to_owned).collect();
        assert!(numbers.len() >= 2, "{numbers:?}");
        f.jumpers = vec![numbers.clone()];
        assert_eq!(format_of(&f), 4);
        assert!(f.check().iter().all(|x| !x.is_error()), "{:?}", f.check());
        assert_eq!(f.jumper_of(&numbers[0]), Some(0));
        assert_eq!(f.jumper_of("nope"), None);
        let text = crate::doc::to_string(&f, KIND, format_of(&f));
        assert!(text.contains("\"jumpers\""), "{text}");
        f.jumpers = vec![vec!["99".into()]];
        let bad = f.check();
        let e = bad
            .iter()
            .find(|x| x.is_error())
            .expect("an unknown pad number is refused");
        assert_eq!(e.error.code, Code::InvalidDocument);
        assert_eq!(e.error.details["pointer"], "/jumpers/0/0");
    }

    /// ryueda 23.F (#1608): an assembly correction is format 6, reads
    /// back as written, and a turn that isn't a quarter, or a form name
    /// that isn't an ID's shape, is an error at its pointer.
    #[test]
    fn an_assembly_correction_round_trips_and_is_checked() {
        let mut f = r0402();
        assert_eq!(format_of(&f), 1);
        f.assembly.rotation_mdeg.insert("jlc".into(), 270_000);
        assert_eq!(format_of(&f), 6);
        let text = doc::to_string(&f, KIND, format_of(&f));
        assert!(text.contains("\"rotation_mdeg\""), "{text}");
        let back: Footprint = doc::read(text.as_bytes(), "f.json", KIND, FORMAT).unwrap();
        assert_eq!(back, f);
        assert!(f.check().iter().all(|x| !x.is_error()));
        for (form, mdeg, reason) in [
            ("jlc", 45_000, "assembly_rotation"),
            ("jlc", 360_000, "assembly_rotation"),
            ("jlc", -90_000, "assembly_rotation"),
            ("JLC CPL", 90_000, "assembly_form"),
        ] {
            let mut g = r0402();
            g.assembly.rotation_mdeg.insert(form.into(), mdeg);
            let faults = g.check();
            let e = faults
                .iter()
                .find(|x| x.is_error())
                .unwrap_or_else(|| panic!("{form} {mdeg} is refused"));
            assert_eq!(e.error.code, Code::InvalidDocument);
            assert_eq!(e.error.details["reason"], reason);
            assert_eq!(
                e.error.details["pointer"],
                format!("/assembly/rotation_mdeg/{form}")
            );
        }
    }

    /// r0402 with its first pad a plated through pad.
    fn through() -> Footprint {
        let mut f = r0402();
        let p = f.pads.values_mut().next().unwrap();
        p.kind = PadKind::Through;
        p.drill = Some(Drill::Round {
            diameter_nm: 300_000,
            offset: [0, 0],
        });
        p.layers = vec!["copper.top".into(), "copper.bottom".into()];
        f
    }

    #[test]
    fn a_pad_stack_is_format_3_and_names_its_layers_copper() {
        let mut f = through();
        assert_eq!(format_of(&f), 1);
        let (id, p) = f
            .pads
            .iter_mut()
            .find(|(_, p)| matches!(p.kind, PadKind::Through))
            .map(|(i, p)| (i.clone(), p))
            .expect("the test footprint has a through pad");
        p.stack = Some(PadStack {
            inner: Some(LayerPad {
                shape: PadShape::Circle,
                size: [900_000, 900_000],
            }),
            bottom: None,
            layers: BTreeMap::new(),
        });
        p.unused = Unused::Remove;
        let p = f.pads[&id].clone();
        assert_eq!(format_of(&f), 3);
        assert_eq!(
            p.layer_pad(crate::board::file::CopperLayer::Inner(2)).1,
            [900_000, 900_000]
        );
        assert_eq!(
            p.layer_pad(crate::board::file::CopperLayer::Bottom).1,
            p.size
        );
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["stack"]["inner"]["size"], json!([900_000, 900_000]));
        assert_eq!(v["unused"], "remove");
        let back: Pad = serde_json::from_value(v).unwrap();
        assert_eq!(back, p);
        assert_eq!(unmakeable(&p), None);
        // A stack on an SMD pad is refused.
        let mut smd = p.clone();
        smd.kind = PadKind::Smd;
        smd.drill = None;
        assert!(unmakeable(&smd).is_some_and(|m| m.contains("stack")));
    }

    #[test]
    fn footprints_read_and_write_canonically() {
        let f = r0402();
        assert!(f.check().is_empty(), "{:?}", f.check());
        let text = doc::to_string(&f, KIND, FORMAT);
        let back: Footprint = doc::read(text.as_bytes(), "f.json", KIND, FORMAT).unwrap();
        assert_eq!(back, f);
        assert_eq!(f.models[0].scale_ppm, [1_000_000; 3]);
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["pads"]["p1"]["rotation_mdeg"], json!(0));
        assert_eq!(v["graphics"]["g1"]["layer"], json!("courtyard.top"));
        assert!(v["pads"]["p1"].get("drill").is_none());
        assert_eq!(f.numbers().into_iter().collect::<Vec<_>>(), ["1", "2"]);
    }

    /// #2191: only a board drawing aligns its lines; a footprint's text or
    /// a custom pad's that says so is refused, not drawn centred.
    #[test]
    fn a_footprints_text_takes_no_justify() {
        let text = Shape::Text {
            text: "A\nBC".into(),
            at: [0, 0],
            rotation_mdeg: 0,
            size_nm: [1_000_000, 1_000_000],
            thickness_nm: 150_000,
            hidden: false,
            mirrored: None,
            justify: Some(Justify::Left),
            outline: None,
        };
        let mut f = r0402();
        f.graphics.insert(
            Id::parse("t1", "graphic").unwrap(),
            Graphic {
                layer: "silk.top".into(),
                shape: text.clone(),
            },
        );
        let faults = f.check();
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert_eq!(faults[0].error.code, Code::LibraryGraphicInvalid);
        assert_eq!(faults[0].error.details["pointer"], "/graphics/t1/justify");
        let mut f = r0402();
        f.pads.values_mut().next().unwrap().shape = PadShape::Custom {
            anchor: Anchor::Circle,
            primitives: vec![text],
        };
        let faults = f.check();
        assert!(
            faults.iter().any(|x| x.error.message.contains("justify")),
            "{faults:?}"
        );
    }

    /// #1814: a text's or a field's own mirror is format 7 and
    /// round-trips; without it a footprint's bytes and format don't move.
    #[test]
    fn a_texts_mirror_is_format_7_and_round_trips() {
        let plain = r0402();
        let before = doc::to_string(&plain, KIND, format_of(&plain));
        assert!(format_of(&plain) < 7);
        for at_field in [false, true] {
            let mut f = plain.clone();
            if at_field {
                f.fields.reference = Some(Field {
                    layer: "silk.top".into(),
                    at: [0, 1_000_000],
                    rotation_mdeg: 0,
                    size_nm: [1_000_000, 1_000_000],
                    thickness_nm: 150_000,
                    hidden: false,
                    mirrored: Some(true),
                });
            } else {
                f.graphics.insert(
                    Id::parse("t1", "graphic").unwrap(),
                    Graphic {
                        layer: "silk.top".into(),
                        shape: Shape::Text {
                            text: "+".into(),
                            at: [0, 0],
                            rotation_mdeg: 0,
                            size_nm: [1_000_000, 1_000_000],
                            thickness_nm: 150_000,
                            hidden: false,
                            mirrored: Some(false),
                            justify: None,
                            outline: None,
                        },
                    },
                );
            }
            assert_eq!(format_of(&f), 7, "field {at_field}");
            let text = doc::to_string(&f, KIND, format_of(&f));
            let back: Footprint = doc::read(text.as_bytes(), "f.json", KIND, FORMAT).unwrap();
            assert_eq!(back, f);
            assert_eq!(doc::to_string(&back, KIND, format_of(&back)), text);
            // A reader of format 6 says it's too new, not that a key is unknown.
            let e = doc::read::<Footprint>(text.as_bytes(), "f.json", KIND, 6).unwrap_err();
            assert_eq!(e.code, crate::error::Code::FormatTooNew);
        }
        let back: Footprint = doc::read(before.as_bytes(), "f.json", KIND, FORMAT).unwrap();
        assert_eq!(doc::to_string(&back, KIND, format_of(&back)), before);
    }

    #[test]
    fn unknown_fields_are_refused_even_beside_a_layer() {
        let mut v = doc::to_value(&r0402(), KIND, FORMAT);
        v["graphics"]["g1"]["colour"] = json!("red");
        assert_eq!(
            doc::from_value::<Footprint>(v, "f.json", KIND, FORMAT)
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
        let mut v = doc::to_value(&r0402(), KIND, FORMAT);
        v["pads"]["p1"]["net"] = json!("GND");
        assert_eq!(
            doc::from_value::<Footprint>(v, "f.json", KIND, FORMAT)
                .unwrap_err()
                .code,
            Code::InvalidDocument
        );
    }

    fn codes(f: &Footprint) -> Vec<(Code, String)> {
        f.check()
            .into_iter()
            .map(|x| {
                (
                    x.error.code,
                    x.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    }

    fn pad(v: Value) -> Pad {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn checks_find_pads_layers_and_courtyards() {
        let mut f = r0402();
        let id = |s: &str| Id::parse(s, "pad").unwrap();
        f.pads.insert(id("p3"), pad(json!({"number": "3", "kind": "through", "shape": {"type": "circle"},
            "at": [0, 0], "size": [1_000_000, 1_000_000], "drill": {"shape": "round", "diameter_nm": 600_000, "offset": [300_000, 0]},
            "layers": ["copper.all", "mask.both"]})));
        f.pads.insert(id("p4"), pad(json!({"kind": "smd", "shape": {"type": "rect"}, "at": [0, 0], "size": [0, 1], "layers": ["copper.top"]})));
        f.pads.insert(id("p5"), pad(json!({"kind": "npth", "shape": {"type": "circle"}, "at": [0, 0], "size": [1, 1], "layers": ["copper.all"]})));
        f.pads.insert(id("p6"), pad(json!({"number": "6", "kind": "smd", "shape": {"type": "custom", "anchor": "circle",
            "primitives": [{"type": "polygon", "points": [[0, 0], [10, 10], [10, 0], [0, 10]], "width_nm": 0, "fill": true}]},
            "at": [0, 0], "size": [5, 5], "layers": ["copper.top"]})));
        f.pads.insert(id("p7"), pad(json!({"number": "7", "kind": "through", "shape": {"type": "oval"},
            "at": [0, 0], "size": [2_000_000, 1_000_000], "drill": {"shape": "slot", "size": [1_200_000, 600_000]},
            "layers": ["copper.all", "mask.top", "mask.bottom"]})));
        f.graphics.retain(|_, g| g.layer != "courtyard.top");
        f.graphics.insert(id("g3"), serde_json::from_value(json!({"layer": "user.46", "type": "line", "start": [0, 0], "end": [1, 1], "width_nm": -1})).unwrap());
        assert_eq!(
            codes(&f),
            vec![
                (Code::LibraryPadInvalid, "/pads/p3".to_owned()),
                (Code::LibraryLayerUnknown, "/pads/p3/layers/1".to_owned()),
                (Code::LibraryPadInvalid, "/pads/p4".to_owned()),
                (Code::LibraryPadInvalid, "/pads/p5".to_owned()),
                (Code::LibraryPadInvalid, "/pads/p6".to_owned()),
                (Code::LibraryGraphicInvalid, "/graphics/g3".to_owned()),
                (Code::LibraryLayerUnknown, "/graphics/g3/0".to_owned()),
                (Code::LibraryCourtyardMissing, "/graphics".to_owned()),
            ]
        );
        assert!(!f.check().last().unwrap().is_error());
        f.flags.push(Flag::AllowMissingCourtyard);
        assert_ne!(codes(&f).last().unwrap().0, Code::LibraryCourtyardMissing);
    }

    #[test]
    fn layers_are_ryuedas() {
        for l in [
            "copper.top",
            "copper.inner",
            "copper.all",
            "mask.bottom",
            "courtyard.top",
            "adhesive.bottom",
            "user.1",
            "user.45",
            "edge",
            "margin",
            "drawings",
            "comments",
            "eco.1",
            "eco.2",
        ] {
            assert!(layer_known(l), "{l}");
        }
        for l in [
            "copper",
            "F.Cu",
            "mask.all",
            "silk.inner",
            "user.0",
            "user.46",
            "user.01",
            "user.x",
            "edge.top",
            "eco.3",
            "Edge.Cuts",
        ] {
            assert!(!layer_known(l), "{l}");
        }
    }

    /// Whether no two sides that aren't neighbours meet, testing each two.
    fn every_two_sides(p: &[Point]) -> bool {
        let n = p.len();
        let apart = |i: usize, j: usize| j != i + 1 && !(i == 0 && j == n - 1);
        (0..n).all(|i| {
            (i + 1..n)
                .filter(|&j| apart(i, j))
                .all(|j| !segments_meet(p[i], p[(i + 1) % n], p[j], p[(j + 1) % n]))
        })
    }

    /// What boxes get wrong most easily, from every corner, both ways round
    /// and with x and y exchanged.
    #[test]
    fn a_polygon_whose_boxes_only_touch_is_judged_by_its_sides() {
        let cases: [(&str, bool, &[Point]); 9] = [
            (
                "a corner on another side",
                false,
                &[[0, 0], [10, 0], [10, 10], [5, 0], [0, 10]],
            ),
            (
                "two corners in one place",
                false,
                &[[0, 0], [4, 0], [2, 2], [4, 4], [0, 4], [2, 2]],
            ),
            (
                "a side along part of another",
                false,
                &[
                    [0, 0],
                    [10, 0],
                    [10, 5],
                    [8, 5],
                    [8, 0],
                    [2, 0],
                    [2, 5],
                    [0, 5],
                ],
            ),
            (
                "sides in line, end on end",
                false,
                &[[0, 0], [3, 0], [5, -2], [6, 0], [3, 0], [3, 5], [0, 5]],
            ),
            (
                "sides in line, apart",
                true,
                &[
                    [0, 0],
                    [3, 0],
                    [3, -2],
                    [6, -2],
                    [6, 0],
                    [9, 0],
                    [9, 5],
                    [0, 5],
                ],
            ),
            (
                "a side of no length",
                false,
                &[[0, 0], [0, 0], [10, 0], [10, 10]],
            ),
            (
                "a side of no length on another",
                false,
                &[[0, 0], [10, 0], [10, 10], [5, 0], [5, 0], [0, 10]],
            ),
            (
                "boxes that share an edge, sides apart",
                true,
                &[[0, 0], [5, 2], [5, 3], [9, 0], [9, 9], [0, 9]],
            ),
            (
                "boxes that share a corner, sides touching",
                false,
                &[[0, 0], [5, 5], [9, 1], [9, 9], [5, 5], [0, 9]],
            ),
        ];
        for (what, want, p) in cases {
            let mut p = p.to_vec();
            for turn in 0..p.len() * 4 {
                p.rotate_left(1);
                if turn % p.len() == 0 {
                    p.reverse();
                }
                if turn % (2 * p.len()) == 0 {
                    p.iter_mut().for_each(|c| c.swap(0, 1));
                }
                assert_eq!(simple(&p), want, "{what}: {p:?}");
                assert_eq!(every_two_sides(&p), want, "{what}: {p:?}");
            }
        }
        // A triangle has only neighbours.
        assert!(simple(&[[0, 0], [0, 0], [10, 0]]));
    }

    /// The sweep finds what testing every two sides does, over small grids
    /// where sides touch, overlap, repeat and shrink to points.
    #[test]
    fn a_polygon_is_simple_as_every_two_sides_say() {
        let mut x = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            i64::try_from(x % n).unwrap()
        };
        let mut said = [0; 2];
        for _ in 0..20_000 {
            let n = 3 + next(5);
            let grid = 3 + next(12).unsigned_abs();
            let p: Vec<Point> = (0..n).map(|_| [next(grid), next(grid)]).collect();
            assert_eq!(simple(&p), every_two_sides(&p), "{p:?}");
            said[usize::from(simple(&p))] += 1;
        }
        assert!(said.iter().all(|n| *n > 1000), "{said:?}");
    }

    #[test]
    fn polygons_are_simple_or_not() {
        assert!(simple(&[[0, 0], [10, 0], [10, 10], [0, 10]]));
        assert!(!simple(&[[0, 0], [10, 10], [10, 0], [0, 10]]));
        assert!(!simple(&[[0, 0], [10, 0]]));
        // A side touching a vertex that isn't its neighbour.
        assert!(!simple(&[[0, 0], [10, 0], [5, 0], [5, 5]]));
    }

    /// Coordinates and sizes at the ends of the range are out of range,
    /// never an overflow in the exact shape tests (7.F's review).
    #[test]
    fn checks_survive_the_ends_of_the_range() {
        let (max, min) = (i64::MAX, i64::MIN);
        let v = json!({
            "kind": KIND, "format": 1, "name": "Far",
            "pads": {
                "p1": {"number": "1", "kind": "through", "shape": {"type": "trapezoid", "delta": [min, min]},
                       "at": [max, min], "size": [max, max], "layers": ["copper.all"],
                       "drill": {"shape": "round", "diameter_nm": max, "offset": [min, max]}},
                "p2": {"number": "2", "kind": "through", "shape": {"type": "trapezoid", "delta": [min, 0]},
                       "at": [0, 0], "size": [1000, 1000], "layers": ["copper.all"],
                       "drill": {"shape": "round", "diameter_nm": max, "offset": [min, 0]}}
            },
            "graphics": {"g1": {"layer": "silk.top", "type": "arc", "start": [min, min], "mid": [max, 0], "end": [0, max], "width_nm": 1}},
            "keepouts": {"k1": {"polygon": [[min, min], [max, min], [max, max], [min, max]], "keeps": ["tracks"], "layers": ["copper.top"]}},
            "fields": {"reference": {"layer": "silk.top", "at": [0, 0], "size_nm": [max, 1_000_000]}}
        });
        let f: Footprint = doc::from_value(v, "library/footprints/far.json", KIND, FORMAT).unwrap();
        let codes: Vec<Code> = f.check().iter().map(|x| x.error.code).collect();
        assert!(codes.contains(&Code::LibraryOutOfRange), "{codes:?}");
        // Every object here is past a metre, its size, margin, drill or
        // lean included (the fuzzer's field sized i64::MAX drew text that
        // overflowed): each is out of range and judged no further.
        let at: Vec<String> = f
            .check()
            .iter()
            .filter(|x| x.error.code == Code::LibraryOutOfRange)
            .filter_map(|x| x.error.details["pointer"].as_str().map(str::to_owned))
            .collect();
        for ptr in [
            "/pads/p1",
            "/pads/p2",
            "/graphics/g1",
            "/keepouts/k1",
            "/fields/reference",
        ] {
            assert!(at.iter().any(|a| a == ptr), "{ptr}: {at:?}");
        }
    }

    /// Rotations outside one turn are out of range (7.F's review, round 3:
    /// a pad at i64::MIN overflowed when a board placed it).
    #[test]
    fn rotations_outside_one_turn_are_out_of_range() {
        let mut f = r0402();
        assert!(f.check().iter().all(|x| !x.is_error()));
        f.pads
            .get_mut(&Id::parse("p1", "pad").unwrap())
            .unwrap()
            .rotation_mdeg = i64::MIN;
        f.fields.reference.as_mut().unwrap().rotation_mdeg = 360_001;
        f.models[0].rotation_mdeg = [0, 0, i64::MAX];
        let at: Vec<String> = f
            .check()
            .iter()
            .filter(|x| x.error.code == Code::LibraryOutOfRange)
            .filter_map(|x| x.error.details["pointer"].as_str().map(str::to_owned))
            .collect();
        for ptr in [
            "/pads/p1/rotation_mdeg",
            "/fields/reference/rotation_mdeg",
            "/models/0/rotation_mdeg",
        ] {
            assert!(at.iter().any(|a| a == ptr), "{ptr}: {at:?}");
        }
        // A whole turn either way is still in range.
        let mut f = r0402();
        f.pads
            .get_mut(&Id::parse("p1", "pad").unwrap())
            .unwrap()
            .rotation_mdeg = -360_000;
        assert!(f.check().iter().all(|x| !x.is_error()));
    }
}
