//! A board's rules (design 924): `boards/<board>/rules.json`, kind
//! `ryueda.board-rules`: defaults, rules per net class, and waivers. Every
//! value is judged against the board's preset's floor; resolution is
//! [`Rules`].

use super::preset::Preset;
use crate::error::Code;
use crate::fault::Fault;
use crate::id::Id;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// The newest format read: 2 holds `pi` (ryueda 12.E), 3 `fanout`
/// (ryueda 17.C) and `scoped`, `severity`, `clearance_by`, `same_net` and
/// `via_in_pad` (ryueda 16.A), each written only by files that have it
/// (`conn::format_of`); 4 holds `vias_match` (ryueda 16.K, #2384).
pub const FORMAT: u64 = 4;

/// A via's size.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViaRule {
    pub drill_nm: i64,
    pub diameter_nm: i64,
}

/// A pour's settings (read by 7.D).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PourRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_width_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_gap_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thermal_spoke_nm: Option<i64>,
}

/// A differential pair's rules (design 1036, ryueda 8.C).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncoupled_max_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skew_max_nm: Option<i64>,
    /// Two vias' centres apart across the pair (default: the via's
    /// diameter plus the gap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_pitch_nm: Option<i64>,
    /// How narrow its gap may run, and for how long in all (ryueda 16.F).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neck: Option<PairNeck>,
    /// The most its halves' delays from the start may differ where both
    /// turn, picoseconds (ryueda 16.F: the dynamic phase; the static one
    /// is `skew_max_nm`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase_max_ps: Option<i64>,
}

/// A pair's neck (ryueda 16.F): its gap there, and the longest it may run
/// at that gap in all.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairNeck {
    pub gap_nm: i64,
    pub length_max_nm: i64,
}

/// A class's length rules (design 1036): per class only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LengthRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nm: Option<i64>,
    /// Every net of the class within this of the class's longest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_nm: Option<i64>,
    /// Its longest pad-to-pad delay at least this, picoseconds (ryueda
    /// 16.F).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_min_ps: Option<i64>,
    /// At most this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_max_ps: Option<i64>,
    /// Every net of the class within this of the class's slowest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay_match_ps: Option<i64>,
    /// Every routed net of the class has the same number of vias (ryueda
    /// 16.K, #2384, format 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vias_match: Option<bool>,
}

impl LengthRule {
    /// Whether it judges delays (ryueda 16.F).
    pub fn has_delay(&self) -> bool {
        self.delay_min_ps.is_some() || self.delay_max_ps.is_some() || self.delay_match_ps.is_some()
    }
}

/// Power integrity's rules (design 1144, ryueda 12.E): the pads holding
/// rails at their voltage (`sources`) and drawing current (`loads`, each
/// `PAD` or `PAD=CURRENT`), every rail taking the ones on its net; the
/// drop a load may see (default 3 %), the temperature rise a track or via
/// may take (default 10 °C), the copper's temperature (default 20 °C) and
/// how long a decoupling loop may be (default 10 mm).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PiRule {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub loads: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_max_ppm: Option<i64>,
    /// Millidegrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rise_max_mc: Option<i64>,
    /// Millidegrees.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_mc: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decoupling_loop_max_nm: Option<i64>,
}

/// Meanders' shape (design 1036; default three and two track widths).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TuneRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amplitude_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_nm: Option<i64>,
}

/// Which way `board fanout` takes a pad's via (ryueda 17.C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FanoutDirection {
    /// Straight out from the part's centre.
    Out,
    /// Straight in towards it.
    In,
    /// The nearest legal site, whichever way.
    Any,
    /// The pad array's escape pattern (the default).
    Pattern,
}

/// Which pads `board fanout` takes (ryueda 17.C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FanoutPads {
    /// Pads on one copper layer (the default).
    Smd,
    /// Every pad, through-hole ones too.
    All,
}

/// Fanout control (ryueda 17.C, #1572's Fanout row): the board's, a
/// class's, or a class's on one outer layer; each field the nearest set's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FanoutRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<FanoutDirection>,
    /// The longest stub from a pad to its via.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub_max_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pads: Option<FanoutPads>,
}

/// A net's fanout rule on one layer, resolved ([`Rules::fanout_on`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FanoutResolved {
    pub direction: FanoutDirection,
    pub stub_max_nm: i64,
    pub pads: FanoutPads,
}

/// A stub's longest when no rule sets one: 2 mm, the via finder's reach.
pub const FANOUT_STUB_NM: i64 = 2_000_000;

/// A pair's width and gap on one layer.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerPair {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_nm: Option<i64>,
}

/// A class's widths on one layer, set by hand: they win over solved ones
/// and are still judged against the target.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LayerRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_width_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<LayerPair>,
    /// Fanout on this layer: the pads on it (ryueda 17.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fanout: Option<FanoutRule>,
}

/// One layer of rules: the board's defaults, or a class's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleSet {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_nm: Option<i64>,
    /// The least width, and the width a track takes when drawn with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_width_nm: Option<i64>,
    /// The size a via takes when drawn with none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<ViaRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole_clearance_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_clearance_nm: Option<i64>,
    /// Board-wide only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub courtyard_clearance_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pour: Option<PourRule>,
    /// Board-wide only (read by 7.C's legaliser).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement_grid_nm: Option<i64>,
    /// A pair's gap, width, uncoupled length, skew and via pitch (8.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<PairRule>,
    /// Per class only (8.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<LengthRule>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tune: Option<TuneRule>,
    /// Widths by layer name (`top`, `in1`, `bottom`): a class's, or the
    /// board's defaults' (ryueda 15.E, #1576), a class's own value first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layers: BTreeMap<String, LayerRule>,
    /// How far off its target a controlled track may be, millionths
    /// (default 100,000: 10 %).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance_tolerance_ppm: Option<i64>,
    /// Power integrity's (ryueda 12.E, format 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pi: Option<PiRule>,
    /// `board fanout`'s (ryueda 17.C, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fanout: Option<FanoutRule>,
    /// Clearance by kinds (`smd_pad/via`; ryueda 16.A, format 3).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub clearance_by: BTreeMap<String, i64>,
    /// Same-net spacing by kinds (ryueda 16.A, format 3).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub same_net: BTreeMap<String, i64>,
    /// Whether a via may sit in a surface pad (ryueda 16.A, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_in_pad: Option<ViaInPad>,
    /// Mask openings' expansion, or none (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<MaskRule>,
    /// How vias are covered (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_mask: Option<ViaMask>,
    /// Paste openings' margin and ratio, or none (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paste: Option<PasteRule>,
    /// The least mask web between two openings (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask_sliver_min_nm: Option<i64>,
    /// Silk's least distance to a mask opening, a tented via's disc, other
    /// owners' silk and the board edge (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_to_mask_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_to_via_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_to_silk_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_to_edge_nm: Option<i64>,
    /// A designator's least height and stroke (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk_text: Option<SilkTextRule>,
    /// The rotations a designator may read at (ryueda 16.B, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub designator_orientation: Option<Orientation>,
    /// How a pour meets a pad or via (ryueda 16.C, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect: Option<ConnectRule>,
    /// Other nets' pads and vias through a whole pour clear it by this
    /// (ryueda 16.C, format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane_clearance_nm: Option<i64>,
    /// A pour narrower than this somewhere is `pour_neck` (ryueda 16.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plane_neck_min_nm: Option<i64>,
    /// What a track crossing a split on its reference layer is (ryueda
    /// 16.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_path: Option<ReturnPath>,
    /// How near a stitching capacitor must be to a split crossing (ryueda
    /// 16.C).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_stitch_max_nm: Option<i64>,
    /// Copper of one net meeting at less than this is `copper_acute_angle`
    /// (ryueda 16.D; millidegrees, default 90°).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acute_angle_min_mdeg: Option<i64>,
    /// A net's merged copper narrower than this is `copper_sliver` (ryueda
    /// 16.D; default the preset's least track width, 0 off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copper_sliver_min_nm: Option<i64>,
    /// The layer spans a via may take, as `[from, to]` (ryueda 16.D; none
    /// set, any).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_pairs: Option<Vec<[String; 2]>>,
    /// Edge clearance by an object's kind, over `edge_clearance_nm`
    /// (ryueda 16.D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge_clearance_by: Option<EdgeBy>,
    /// A track leaving an SMD pad runs straight at least this far before
    /// it bends (ryueda 16.D; default 0.2 mm, 0 off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smd_to_corner_nm: Option<i64>,
    /// How wide a track may be against its SMD pad (ryueda 16.D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smd_neck: Option<SmdNeck>,
    /// Where a track may enter an SMD pad (ryueda 16.D).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smd_entry: Option<SmdEntry>,
    /// An SMD pad lies at most this far along its copper from a via into
    /// its net's plane (ryueda 16.D; default 2 mm on capacitors, 0 off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smd_to_plane_max_nm: Option<i64>,
    /// How narrow a track may neck down, and for how long (ryueda 16.D):
    /// for the router (ryueda 16.F); judged by no check in 16.D.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub neck: Option<NeckRule>,
    /// How far apart two parts' bodies stand (ryueda 16.E): off until set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub component_spacing: Option<ComponentSpacing>,
    /// The rotations a part may take, in millidegrees, or `"any"`
    /// (ryueda 16.E).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientations: Option<Orientations>,
    /// One rotation for every part the rule's scope matches (ryueda 16.E).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polarised_same: Option<bool>,
    /// The sides a part may sit on (ryueda 16.E).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<Vec<super::file::PlacementSide>>,
    /// What a track or via of a net a part has no pad on is, under the
    /// part's courtyard (ryueda 16.E): a warning unless a rule says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under_parts: Option<UnderParts>,
    /// The vias a scope's nets may take, the first the one drawn when
    /// none is asked (ryueda 16.F); `via` is the one-style shorthand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_styles: Option<Vec<ViaStyle>>,
    /// The copper layers a scope's tracks may run on, by position name
    /// (ryueda 16.F): none set, any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layers_allowed: Option<Vec<String>>,
    /// The most vias a net may hold (ryueda 16.F): more is
    /// `route_via_count`, at its vias.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vias_max: Option<u32>,
    /// How a scope's tracks turn (ryueda 16.F): off until set; the
    /// router's default corners too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corners: Option<CornerRule>,
    /// The order a net's pads are routed in (ryueda 16.F): off until set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topology: Option<super::topology::TopologyRule>,
    /// The longest branch a daisy-chain or fly-by net's load may hang
    /// off its chain by (ryueda 16.F): longer is `route_stub`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stub_max_nm: Option<i64>,
    /// The most a net may run on the outer copper layers (ryueda 16.F):
    /// longer is `route_exposed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposed_max_nm: Option<i64>,
    /// How far two nets' tracks may run side by side (ryueda 16.F):
    /// each entry's gap and the longest total within it. A pair rule
    /// (`scope2`) names the two nets; set on a level, it holds a net
    /// against every other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parallel: Option<Vec<ParallelRule>>,
    /// The longest plated barrel a via may leave past the last layer its
    /// net meets it on, toward either surface (ryueda 16.F): longer is
    /// `via_stub`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via_stub_max_nm: Option<i64>,
    /// The least path over an outer layer's surface between two nets'
    /// copper, round the board's cut-outs (ryueda 16.F): shorter is
    /// `drc_creepage`. A pair rule (`scope2`) names the two nets; set on
    /// a level, it holds a net against every other.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creepage_nm: Option<i64>,
    /// The least distance between two nets' copper on different layers,
    /// through the board (ryueda 16.K, #2383, format 4): nearer is
    /// `drc_layer_clearance`. Said as `creepage_nm` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer_clearance_nm: Option<i64>,
    /// The order the router takes nets in, higher first (ryueda 16.F):
    /// stored and shown, judged by no rule; stage 17's router reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing_priority: Option<u32>,
    /// Pads and vias this query names are test points (ryueda 16.G),
    /// besides those their footprints or categories make so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testpoint_pads: Option<crate::query::Query>,
    /// How a test point must be made and placed (ryueda 16.G): breaking
    /// it is `testpoint_style`, one finding a fact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testpoint: Option<TestpointRule>,
    /// The test points a net must hold (ryueda 16.G): without, it is
    /// `testpoint_missing`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testpoint_required: Option<TestpointRequired>,
    /// The most test points a net may hold (ryueda 16.G): more is
    /// `testpoint_extra`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub testpoint_max: Option<u32>,
}

/// What a net's test points must be (ryueda 16.G).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestpointRequired {
    /// None asked (a scope that turns a broader rule off).
    None,
    /// At least one on the net.
    One,
    /// One nearer each end of its longest pad-to-pad path than the other,
    /// by routed distance (Q2442): an unrouted net, at least two.
    EachEnd,
}

/// A test point's style (ryueda 16.G, Altium's testpoint style, Allegro's
/// testpoint constraints): each field a fact judged when set.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestpointRule {
    /// Its pad's smaller side (a via's diameter) at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_min_nm: Option<i64>,
    /// Centre to centre from another test point probed from a side they
    /// share, at least this (the smaller of the two rules').
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spacing_min_nm: Option<i64>,
    /// Its copper from another part's courtyard on a side it is probed
    /// from, at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_part_min_nm: Option<i64>,
    /// Its copper from the board's edge, at least this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_edge_min_nm: Option<i64>,
    /// The sides a fixture probes from: a test point must be probed from
    /// one of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<Vec<super::file::PlacementSide>>,
    /// Whether a test point may sit under another part's courtyard on a
    /// side it is probed from (allowed without).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub under_part: Option<TestpointUnder>,
    /// Its centre on this grid from the board's origin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid_nm: Option<i64>,
}

/// Whether a test point may sit under another part (ryueda 16.G).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TestpointUnder {
    Allow,
    Forbid,
}

/// One entry of a parallel rule (ryueda 16.F): two nets' runs whose
/// edges are within `gap_nm` of each other, summed, may total at most
/// `length_max_nm`; with `layer_adjacent`, runs on adjacent copper
/// layers count too, by their projections.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParallelRule {
    pub gap_nm: i64,
    pub length_max_nm: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub layer_adjacent: bool,
}

/// A corner style (ryueda 16.F).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CornerStyle {
    #[serde(rename = "any")]
    Any,
    #[serde(rename = "45")]
    Deg45,
    #[serde(rename = "90")]
    Deg90,
    #[serde(rename = "arc")]
    Arc,
}

impl CornerStyle {
    pub fn name(self) -> &'static str {
        match self {
            CornerStyle::Any => "any",
            CornerStyle::Deg45 => "45",
            CornerStyle::Deg90 => "90",
            CornerStyle::Arc => "arc",
        }
    }
}

/// How tracks turn (ryueda 16.F): a style, a 45° chamfer's least length
/// and an arc's least radius.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CornerRule {
    pub style: CornerStyle,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setback_min_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_min_nm: Option<i64>,
}

/// One via a rule allows (ryueda 16.F): its drill, its diameter, its span
/// (through when `from` and `to` are absent) and its mask.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ViaStyle {
    pub id: String,
    pub drill_nm: i64,
    pub diameter_nm: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mask: Option<ViaMask>,
}

impl ViaStyle {
    /// Whether a via of this drill, diameter and span (by copper index, of
    /// `n` layers) is this style.
    pub fn holds(&self, drill_nm: i64, diameter_nm: i64, from: usize, to: usize, n: usize) -> bool {
        let at = |l: &Option<String>, dflt: usize| match l {
            None => Some(dflt),
            Some(t) => super::file::CopperLayer::parse_short(t, n).and_then(|c| c.index(n)),
        };
        self.drill_nm == drill_nm
            && self.diameter_nm == diameter_nm
            && at(&self.from, 0) == Some(from)
            && at(&self.to, n.saturating_sub(1)) == Some(to)
    }
}

/// Copper under a part (ryueda 16.E): allowed, a warning or an error.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnderParts {
    Allow,
    Warn,
    Forbid,
}

impl UnderParts {
    /// Its finding's severity, `None` when it is allowed.
    pub fn severity(self) -> Option<crate::fault::Severity> {
        match self {
            UnderParts::Allow => None,
            UnderParts::Warn => Some(crate::fault::Severity::Warning),
            UnderParts::Forbid => Some(crate::fault::Severity::Error),
        }
    }
}

/// The rotations a part may take (ryueda 16.E): a list, or any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Orientations {
    Any(AnyWord),
    List(Vec<i64>),
}

/// The word `"any"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnyWord {
    Any,
}

/// How two parts' bodies face (ryueda 16.E).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Facing {
    Side,
    End,
    SideEnd,
}

/// Altium's Component Clearance, Allegro's DFA matrix (ryueda 16.E): the
/// gap between two bodies by how they face, and the height gap.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComponentSpacing {
    pub side_nm: i64,
    pub end_nm: i64,
    pub side_end_nm: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vertical_nm: Option<i64>,
}

impl Facing {
    pub fn as_str(self) -> &'static str {
        match self {
            Facing::Side => "side",
            Facing::End => "end",
            Facing::SideEnd => "side_end",
        }
    }
}

impl ComponentSpacing {
    /// Its largest figure.
    pub fn reach(&self) -> i64 {
        self.side_nm.max(self.end_nm).max(self.side_end_nm)
    }

    /// The gap two bodies facing `f` need.
    pub fn of(&self, f: Facing) -> i64 {
        match f {
            Facing::Side => self.side_nm,
            Facing::End => self.end_nm,
            Facing::SideEnd => self.side_end_nm,
        }
    }
}

/// Edge clearance by an object's kind (ryueda 16.D), over
/// `edge_clearance_nm`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EdgeBy {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub via: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pour: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hole: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silk: Option<i64>,
}

impl EdgeBy {
    /// The entry for a subject of `kind`, by its name; pads of either
    /// kind are `pad`, arcs are `track`, planes are `pour`.
    pub fn of(&self, kind: crate::query::Kind) -> Option<(i64, &'static str)> {
        use crate::query::Kind as K;
        match kind {
            K::Track | K::Arc => self.track.map(|v| (v, "track")),
            K::Via => self.via.map(|v| (v, "via")),
            K::SmdPad | K::ThPad | K::Pad => self.pad.map(|v| (v, "pad")),
            K::Pour | K::Plane => self.pour.map(|v| (v, "pour")),
            K::Hole => self.hole.map(|v| (v, "hole")),
            K::Silk | K::Text | K::Graphic => self.silk.map(|v| (v, "silk")),
            _ => None,
        }
    }

    pub fn entries(&self) -> [(&'static str, Option<i64>); 6] {
        [
            ("track", self.track),
            ("via", self.via),
            ("pad", self.pad),
            ("pour", self.pour),
            ("hole", self.hole),
            ("silk", self.silk),
        ]
    }
}

/// How wide a track may be against its SMD pad (ryueda 16.D): its width
/// as a share of the pad's narrower side, in parts per million.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmdNeck {
    pub width_max_ppm: i64,
}

/// How narrow a track may neck down and for how long (ryueda 16.D; the
/// router's, 16.F).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NeckRule {
    pub width_min_nm: i64,
    pub length_max_nm: i64,
}

/// Which of an SMD pad's sides a track may enter by (ryueda 16.D): its
/// short `ends`, its long `sides`, or `any`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntrySides {
    Any,
    Ends,
    Sides,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryCorners {
    Allow,
    Forbid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryAngle {
    Any,
    Axis,
}

/// Where a track may enter an SMD pad (ryueda 16.D, Q2186).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmdEntry {
    pub sides: EntrySides,
    pub corners: EntryCorners,
    pub angle: EntryAngle,
}

impl SmdEntry {
    /// Any side, never at a corner, along the edge's normal (Q2186).
    pub const DEFAULT: SmdEntry = SmdEntry {
        sides: EntrySides::Any,
        corners: EntryCorners::Forbid,
        angle: EntryAngle::Axis,
    };
}

/// How a pour meets a pad or via (ryueda 16.C): each field resolves on
/// its own ([`Rules::connect_of`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<super::pour::Connect>,
    /// How many spokes at most, and wanted: 2, 3 or 4.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spokes: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spoke_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_nm: Option<i64>,
    /// The spokes' turn off the pad's axes, whole degrees: 0 or 45.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle: Option<u16>,
}

/// What a track crossing a split on its reference layer is (ryueda 16.C).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnPath {
    Error,
    Warning,
    Off,
}

impl ReturnPath {
    pub fn name(self) -> &'static str {
        match self {
            ReturnPath::Error => "error",
            ReturnPath::Warning => "warning",
            ReturnPath::Off => "off",
        }
    }
}

/// A designator's least height and stroke (ryueda 16.B).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SilkTextRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_min_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke_min_nm: Option<i64>,
}

/// Which way a designator may read, seen from its own side (ryueda 16.B).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    /// Left to right or bottom to top: (−90°, 90°].
    #[default]
    Two,
    /// Those, and exactly 180° and 270° (design 1360: `four` admits the
    /// two upside-down quarter turns). Any other angle in (90°, 270°),
    /// 135° say, still fails: it reads upside down without being one of
    /// the four a fabricator's silk is drawn at.
    Four,
    Any,
}

impl Orientation {
    pub fn name(self) -> &'static str {
        match self {
            Orientation::Two => "two",
            Orientation::Four => "four",
            Orientation::Any => "any",
        }
    }

    /// Whether a reading angle `theta` (millidegrees, any range) passes.
    pub fn reads(self, theta: i64) -> bool {
        let t = theta.rem_euclid(360_000);
        let two = t <= 90_000 || t > 270_000;
        match self {
            Orientation::Two => two,
            Orientation::Four => two || t == 180_000 || t == 270_000,
            Orientation::Any => true,
        }
    }
}

/// A mask rule (ryueda 16.B): each field resolves on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MaskRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expansion_nm: Option<i64>,
    /// `true`: no opening at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none: Option<bool>,
}

/// A paste rule (ryueda 16.B): each field resolves on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PasteRule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_nm: Option<i64>,
    /// Of the pad's smaller side, millionths (negative shrinks).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratio_ppm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub none: Option<bool>,
}

/// How a via is covered (ryueda 16.B).
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ViaMask {
    /// Mask over the via on both sides: as before 16.B.
    #[default]
    Tented,
    /// An opening on each outer side.
    Untented,
    /// Mask pushed into the barrel, no opening.
    Plugged,
    /// Filled and capped, no opening.
    Filled,
}

impl ViaMask {
    pub fn name(self) -> &'static str {
        match self {
            ViaMask::Tented => "tented",
            ViaMask::Untented => "untented",
            ViaMask::Plugged => "plugged",
            ViaMask::Filled => "filled",
        }
    }
}

/// The most a mask expansion or paste margin may say either way: 10 mm.
pub const OPENING_CHANGE_MAX_NM: i64 = 10_000_000;

/// What a via may do in a surface pad (ryueda 16.A).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViaInPad {
    Forbidden,
    Filled,
    Allowed,
}

/// The same-net keys (ryueda 16.A): what a via, a track or another part's
/// pad must keep from one of its own net.
pub const SAME_NET_KEYS: [&str; 6] = [
    "smd_pad/smd_pad",
    "smd_pad/track",
    "smd_pad/via",
    "th_pad/via",
    "track/via",
    "via/via",
];

impl RuleSet {
    pub fn is_empty(&self) -> bool {
        *self == RuleSet::default()
    }
}

/// A rail's power integrity rules, resolved ([`Rules::pi_of`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PiResolved {
    pub sources: Vec<String>,
    pub loads: Vec<String>,
    pub drop_max_ppm: i64,
    pub rise_max_mc: i64,
    pub temperature_mc: i64,
    pub decoupling_loop_max_nm: i64,
}

/// A waived finding (Task 13 reads these).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Waiver {
    pub code: Code,
    pub refs: Vec<String>,
    pub reason: String,
    pub by: String,
    /// The finding's measurement when it was waived, for codes that have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
}

/// A scoped rule (ryueda 16.A): a rule set that applies where its query
/// does; the highest priority wins, field by field. With `scope2` it is
/// a pair rule: it sets what two items, one matching each, need of each
/// other.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scoped {
    pub priority: i64,
    pub scope: crate::query::Query,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope2: Option<crate::query::Query>,
    pub set: RuleSet,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// What a severity override makes of a code's findings (ryueda 16.A).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Error,
    Warning,
    Off,
}

/// `rules.json`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RulesFile {
    #[serde(default, skip_serializing_if = "RuleSet::is_empty")]
    pub defaults: RuleSet,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub classes: BTreeMap<Id, RuleSet>,
    /// Scoped rules by ID (ryueda 16.A).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub scoped: BTreeMap<Id, Scoped>,
    /// Severity overrides per DRC code by name (ryueda 16.A).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub severity: BTreeMap<String, Level>,
    /// Part classes (ryueda 16.E): a class's ID and the query over parts
    /// (`category`, `footprint`, `part`) that puts a part in it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub part_classes: BTreeMap<Id, crate::query::Query>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub waivers: BTreeMap<String, Waiver>,
    /// Match groups by ID (ryueda 16.F): nets and pairs matched to each
    /// other in length or delay, across classes.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub match_groups: BTreeMap<Id, MatchGroup>,
}

/// A match group (ryueda 16.F): nets by pattern (a glob or a `/regex/`)
/// and pairs by either half's net, each member within the tolerance of
/// the group's longest, by length, by delay, or both. A pair's length
/// (or delay) is its longer half's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchGroup {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nets: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pairs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance_nm: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance_ps: Option<i64>,
    /// Every routed net of the group, a pair's halves each one, has the
    /// same number of vias (ryueda 16.K, #2384, format 4).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vias_match: Option<bool>,
}

/// A match group's member: a net, or a pair's halves (P first).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Member {
    Net(String),
    Pair(String, String),
}

/// A match group's members among `nets` (local net IDs) and the pairs
/// `pair_of` holds, and the faults of what it names (`at` its pointer):
/// a pattern no net matches or a pair the design doesn't pair
/// (`board_net_not_found`), a member named twice (`invalid_document`).
pub fn members(
    g: &MatchGroup,
    nets: &BTreeSet<String>,
    pair_of: &BTreeMap<String, (String, crate::conn::Polarity)>,
    at: &str,
) -> (Vec<Member>, Vec<Fault>) {
    let mut out = Vec::new();
    let mut faults = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let twice = |n: &str, pointer: String| {
        Fault::error(
            Code::InvalidDocument,
            format!("match group {at} names net {n} twice"),
        )
        .with("pointer", pointer)
    };
    for (i, pat) in g.nets.iter().enumerate() {
        let pointer = format!("{at}/nets/{i}");
        let hit: Vec<&String> = nets
            .iter()
            .filter(|n| crate::rulelang::pattern::matches(pat, n))
            .collect();
        if hit.is_empty() {
            faults.push(
                Fault::error(
                    Code::BoardNetNotFound,
                    format!("match group {at}'s {pat} matches no net of the design; `ryueda netlist` lists them"),
                )
                .with("pointer", pointer),
            );
            continue;
        }
        for n in hit {
            if !seen.insert(n.clone()) {
                faults.push(twice(n, pointer.clone()));
                continue;
            }
            out.push(Member::Net(n.clone()));
        }
    }
    for (i, name) in g.pairs.iter().enumerate() {
        let pointer = format!("{at}/pairs/{i}");
        let Some((other, pol)) = pair_of.get(name) else {
            faults.push(
                Fault::error(
                    Code::BoardNetNotFound,
                    format!("match group {at} names pair {name}, which the design doesn't pair; give either half's net"),
                )
                .with("pointer", pointer),
            );
            continue;
        };
        let (p, q) = if *pol == crate::conn::Polarity::P {
            (name.clone(), other.clone())
        } else {
            (other.clone(), name.clone())
        };
        let mut dup = false;
        for h in [&p, &q] {
            if !seen.insert(h.clone()) {
                faults.push(twice(h, pointer.clone()));
                dup = true;
            }
        }
        if !dup {
            out.push(Member::Pair(p, q));
        }
    }
    (out, faults)
}

fn below(pointer: String, what: &str, value: i64, floor: i64, preset: &str) -> Fault {
    Fault::error(
        Code::RuleBelowPreset,
        format!("{what} {value} nm is under preset {preset}'s floor of {floor} nm"),
    )
    .with("pointer", pointer)
    .with("floor_nm", floor)
}

/// The least value a preset lets each length rule take, by its key in
/// a rule set (`clearance_nm`): what `judge_set` refuses under, and what
/// `rules show` answers as `floors` for the Rules tile (ryueda 19.D).
pub fn floors(p: &Preset) -> [(&'static str, i64); 7] {
    [
        ("clearance_nm", p.clearance_nm),
        ("track_width_nm", p.track_width_min_nm),
        (
            "hole_clearance_nm",
            p.via_hole_clearance_nm
                .min(p.pth_hole_clearance_nm)
                .min(p.npth_hole_clearance_nm),
        ),
        ("edge_clearance_nm", p.edge_clearance_nm),
        ("courtyard_clearance_nm", 0),
        ("placement_grid_nm", 1),
        ("mask_sliver_min_nm", p.mask_bridge_nm),
    ]
}

/// One rule set's faults, its pointer prefix `at` (`/defaults`,
/// `/classes/power`).
fn judge_set(s: &RuleSet, p: &Preset, at: &str, class: bool, out: &mut Vec<Fault>) {
    let name = &*p.name;
    let mut floor = |field: &str, v: Option<i64>, f: i64| {
        if let Some(v) = v
            && v < f
        {
            out.push(below(format!("{at}/{field}"), field, v, f, name));
        }
    };
    for (field, f) in floors(p) {
        let v = match field {
            "clearance_nm" => s.clearance_nm,
            "track_width_nm" => s.track_width_nm,
            "hole_clearance_nm" => s.hole_clearance_nm,
            "edge_clearance_nm" => s.edge_clearance_nm,
            "courtyard_clearance_nm" => s.courtyard_clearance_nm,
            "mask_sliver_min_nm" => s.mask_sliver_min_nm,
            _ => s.placement_grid_nm,
        };
        floor(field, v, f);
    }
    if let Some(v) = s.via {
        if v.drill_nm < p.drill_min_nm {
            out.push(below(
                format!("{at}/via/drill_nm"),
                "a via's drill",
                v.drill_nm,
                p.drill_min_nm,
                name,
            ));
        } else if v.drill_nm > p.drill_max_nm {
            out.push(
                Fault::error(
                    Code::RuleBelowPreset,
                    format!(
                        "a via's drill {} nm is over preset {name}'s {} nm",
                        v.drill_nm, p.drill_max_nm
                    ),
                )
                .with("pointer", format!("{at}/via/drill_nm"))
                .with("max_nm", p.drill_max_nm),
            );
        }
        if v.diameter_nm < p.via_diameter_min_nm {
            out.push(below(
                format!("{at}/via/diameter_nm"),
                "a via's diameter",
                v.diameter_nm,
                p.via_diameter_min_nm,
                name,
            ));
        } else if v.diameter_nm - v.drill_nm < 2 * p.via_annular_ring_min_nm {
            out.push(below(
                format!("{at}/via/diameter_nm"),
                "a via's ring",
                (v.diameter_nm - v.drill_nm) / 2,
                p.via_annular_ring_min_nm,
                name,
            ));
        }
    }
    if let Some(r) = s.pour {
        let mut pf = |field: &str, v: Option<i64>, f: i64| {
            if let Some(v) = v
                && v < f
            {
                out.push(below(format!("{at}/pour/{field}"), field, v, f, name));
            }
        };
        pf("clearance_nm", r.clearance_nm, p.clearance_nm);
        pf("min_width_nm", r.min_width_nm, p.track_width_min_nm);
        pf("thermal_gap_nm", r.thermal_gap_nm, p.clearance_nm);
        pf("thermal_spoke_nm", r.thermal_spoke_nm, p.track_width_min_nm);
    }
    for (k, v) in &s.clearance_by {
        let ptr = format!("{at}/clearance_by/{k}");
        match k.split_once('/') {
            Some((a, b)) if SPACING_KINDS.contains(&a) && SPACING_KINDS.contains(&b) && a <= b => {
                if *v < p.clearance_nm {
                    out.push(below(ptr, "a clearance", *v, p.clearance_nm, name));
                }
            }
            Some((a, b)) if SPACING_KINDS.contains(&a) && SPACING_KINDS.contains(&b) => out.push(
                Fault::error(
                    Code::InvalidDocument,
                    format!("write {b}/{a}: kinds in order"),
                )
                .with("pointer", ptr),
            ),
            _ => out.push(
                Fault::error(
                    Code::InvalidDocument,
                    format!("{k} isn't two kinds of {}", SPACING_KINDS.join(", ")),
                )
                .with("pointer", ptr),
            ),
        }
    }
    for (k, v) in &s.same_net {
        let ptr = format!("{at}/same_net/{k}");
        if !SAME_NET_KEYS.contains(&k.as_str()) {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    format!("{k} isn't one of {}", SAME_NET_KEYS.join(", ")),
                )
                .with("pointer", ptr),
            );
        } else if *v <= 0 {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    "a same-net spacing is positive".to_owned(),
                )
                .with("pointer", ptr),
            );
        }
    }
    judge_openings(s, at, out);
    judge_silk(s, at, out);
    judge_planes(s, at, out);
    if s.via_in_pad == Some(ViaInPad::Filled)
        && p.via_in_pad != super::preset::ViaInPadOffer::FilledCapped
    {
        out.push(
            Fault::error(
                Code::RuleBelowPreset,
                format!("preset {name} fills no vias in pads: forbid them, or allow them open"),
            )
            .with("pointer", format!("{at}/via_in_pad")),
        );
    }
    judge_8c(s, p, at, class, out);
    if class {
        for (field, set) in [
            ("courtyard_clearance_nm", s.courtyard_clearance_nm.is_some()),
            ("placement_grid_nm", s.placement_grid_nm.is_some()),
        ] {
            if set {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        format!("{field} is board-wide: set it in defaults"),
                    )
                    .with("pointer", format!("{at}/{field}")),
                );
            }
        }
    }
}

/// The faults of 8.C's fields (pairs, lengths, meanders, per-layer
/// widths, the impedance tolerance) in one rule set.
fn judge_8c(s: &RuleSet, p: &Preset, at: &str, class: bool, out: &mut Vec<Fault>) {
    let name = &*p.name;
    let invalid = |pointer: String, msg: &str| {
        Fault::error(Code::InvalidDocument, msg.to_owned()).with("pointer", pointer)
    };
    if let Some(r) = s.pair {
        if let Some(g) = r.gap_nm
            && g < p.clearance_nm
        {
            out.push(below(
                format!("{at}/pair/gap_nm"),
                "a pair's gap",
                g,
                p.clearance_nm,
                name,
            ));
        }
        if let Some(w) = r.width_nm
            && w < p.track_width_min_nm
        {
            out.push(below(
                format!("{at}/pair/width_nm"),
                "a pair's width",
                w,
                p.track_width_min_nm,
                name,
            ));
        }
        for (field, v) in [
            ("uncoupled_max_nm", r.uncoupled_max_nm),
            ("skew_max_nm", r.skew_max_nm),
        ] {
            if let Some(v) = v
                && v < 0
            {
                out.push(below(format!("{at}/pair/{field}"), field, v, 0, name));
            }
        }
        let pitch = p.via_diameter_min_nm + p.clearance_nm;
        if let Some(v) = r.via_pitch_nm
            && v < pitch
        {
            out.push(below(
                format!("{at}/pair/via_pitch_nm"),
                "a pair's via pitch",
                v,
                pitch,
                name,
            ));
        }
    }
    if let Some(l) = s.length {
        if !class {
            out.push(invalid(
                format!("{at}/length"),
                "length rules are a class's: one length for every net means nothing",
            ));
        } else if l.min_nm.is_some_and(|v| v < 0)
            || l.max_nm.is_some_and(|v| v <= 0)
            || l.match_nm.is_some_and(|v| v < 0)
            || matches!((l.min_nm, l.max_nm), (Some(a), Some(b)) if a > b)
        {
            out.push(invalid(
                format!("{at}/length"),
                "a length rule needs 0 <= min <= max, max > 0 and match >= 0",
            ));
        }
    }
    if let Some(t) = s.tune {
        for (field, v) in [
            ("amplitude_nm", t.amplitude_nm),
            ("spacing_nm", t.spacing_nm),
        ] {
            if v.is_some_and(|v| v <= 0) {
                out.push(invalid(
                    format!("{at}/tune/{field}"),
                    "a meander's amplitude and spacing are positive",
                ));
            }
        }
    }
    {
        // ryueda 15.E (#1576): the board's defaults may hold layers too.
        for (layer, r) in &s.layers {
            if !layer_name_ok(layer) {
                out.push(invalid(
                    format!("{at}/layers/{layer}"),
                    "a layer is top, in1 … or bottom",
                ));
                continue;
            }
            if let Some(w) = r.track_width_nm
                && w < p.track_width_min_nm
            {
                out.push(below(
                    format!("{at}/layers/{layer}/track_width_nm"),
                    "a track's width",
                    w,
                    p.track_width_min_nm,
                    name,
                ));
            }
            if let Some(LayerPair {
                gap_nm: Some(g), ..
            }) = r.pair
                && g < p.clearance_nm
            {
                out.push(below(
                    format!("{at}/layers/{layer}/pair/gap_nm"),
                    "a pair's gap",
                    g,
                    p.clearance_nm,
                    name,
                ));
            }
        }
    }
    let stub = |r: &FanoutRule, at: String, out: &mut Vec<Fault>| {
        if r.stub_max_nm.is_some_and(|v| v <= 0) {
            out.push(invalid(at, "a fanout's stub_max is positive"));
        }
    };
    if let Some(r) = &s.fanout {
        stub(r, format!("{at}/fanout/stub_max_nm"), out);
    }
    for (layer, r) in &s.layers {
        if let Some(f) = &r.fanout {
            stub(f, format!("{at}/layers/{layer}/fanout/stub_max_nm"), out);
        }
    }
    if let Some(t) = s.impedance_tolerance_ppm
        && !(1..=1_000_000).contains(&t)
    {
        out.push(invalid(
            format!("{at}/impedance_tolerance_ppm"),
            "a tolerance is 1 to 1,000,000 ppm",
        ));
    }
}

/// Whether a rules file's JSON holds a fanout rule anywhere (format 3,
/// ryueda 17.C): the defaults', a class's, or a class's layer's.
/// Whether a rules file says anything of openings (ryueda 16.B): only then
/// are a board's shapes built through its rules.
pub fn has_openings(f: &RulesFile) -> bool {
    std::iter::once(&f.defaults)
        .chain(f.classes.values())
        .chain(f.scoped.values().map(|r| &r.set))
        .any(sets_openings)
}

fn sets_openings(s: &RuleSet) -> bool {
    s.mask.is_some()
        || s.paste.is_some()
        || s.via_mask.is_some()
        || s.via_styles.iter().flatten().any(|v| v.mask.is_some())
}

/// Whether a scoped rule asks for rooms of what openings are made with
/// (#2216): only then are they worked out before the openings are.
pub fn openings_ask_rooms(f: &RulesFile) -> bool {
    (f.scoped.values()).any(|r| sets_openings(&r.set) && asks_rooms(r))
}

/// Whether a rules file says anything of pour connections or plane
/// clearance (ryueda 16.C): only then does the fill resolve by subject.
pub fn has_planes(f: &RulesFile) -> bool {
    std::iter::once(&f.defaults)
        .chain(f.classes.values())
        .chain(f.scoped.values().map(|r| &r.set))
        .any(|s| s.connect.is_some() || s.plane_clearance_nm.is_some())
}

/// Whether a rules file's JSON holds what format 4 brings (ryueda 16.K):
/// `vias_match` of a match group or a class's length rule (#2384), and
/// `layer_clearance_nm` on any level (#2383).
pub fn needs_4(v: &serde_json::Value) -> bool {
    let any = |k: &str, f: &dyn Fn(&serde_json::Value) -> bool| {
        v[k].as_object().is_some_and(|m| m.values().any(f))
    };
    any("match_groups", &|g| g.get("vias_match").is_some())
        || any("classes", &|c| c["length"].get("vias_match").is_some())
        || v["defaults"].get("layer_clearance_nm").is_some()
        || any("classes", &|c| c.get("layer_clearance_nm").is_some())
        || any("scoped", &|r| r["set"].get("layer_clearance_nm").is_some())
}

/// Whether a scoped rule asks for rooms of what a pour's fill is made with
/// (#2216): only then are they worked out before the pours are filled.
pub fn fill_asks_rooms(f: &RulesFile) -> bool {
    f.scoped.values().any(|r| {
        let s = &r.set;
        (s.clearance_nm.is_some()
            || !s.clearance_by.is_empty()
            || s.plane_clearance_nm.is_some()
            || s.connect.is_some()
            || s.hole_clearance_nm.is_some()
            || s.edge_clearance_nm.is_some()
            || s.edge_clearance_by.is_some())
            && asks_rooms(r)
    })
}

/// Whether a rule's scope, or its second, names a room.
fn asks_rooms(r: &Scoped) -> bool {
    use crate::query::Query;
    let mut asks = false;
    for q in std::iter::once(&r.scope).chain(&r.scope2) {
        q.walk("", &mut |_, t| {
            asks |= matches!(t, Query::Region(_) | Query::Touching(_));
        });
    }
    asks
}

pub fn has_fanout(v: &serde_json::Value) -> bool {
    let set = |s: &serde_json::Value| {
        s.get("fanout").is_some()
            || s["layers"]
                .as_object()
                .is_some_and(|l| l.values().any(|x| x.get("fanout").is_some()))
    };
    set(&v["defaults"])
        || v["classes"]
            .as_object()
            .is_some_and(|c| c.values().any(set))
}

/// Whether `l` names a copper layer by position: `top`, `inN` (N ≥ 1)
/// or `bottom`.
pub fn layer_name_ok(l: &str) -> bool {
    l == "top"
        || l == "bottom"
        || l.strip_prefix("in")
            .and_then(|k| k.parse::<usize>().ok())
            .is_some_and(|k| k >= 1)
}

/// What is wrong with a rules file against its board's preset and its
/// design's classes; each fault without its `path` (the caller adds it).
/// A rule set's mask and paste fields (ryueda 16.B): changes within 10 mm
/// either way, ratios within ±100 %.
fn judge_silk(s: &RuleSet, at: &str, out: &mut Vec<Fault>) {
    if let Some(l) = &s.sides {
        let mut seen = l.clone();
        seen.sort_by_key(|x| x.is_top());
        seen.dedup();
        if l.is_empty() || seen.len() != l.len() {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    "sides lists top, bottom or both, once each".to_owned(),
                )
                .with("pointer", format!("{at}/sides")),
            );
        }
    }
    if let Some(Orientations::List(l)) = &s.orientations {
        for (i, a) in l.iter().enumerate() {
            if !(0..360_000).contains(a) {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        format!("{a} mdeg is no rotation: 0 to under 360000"),
                    )
                    .with("pointer", format!("{at}/orientations/{i}")),
                );
            }
        }
    }
    let mut non_negative = |field: String, v: Option<i64>| {
        if let Some(v) = v
            && v < 0
        {
            out.push(
                Fault::error(Code::InvalidDocument, format!("{v} nm is negative"))
                    .with("pointer", field),
            );
        }
    };
    non_negative(format!("{at}/silk_to_mask_nm"), s.silk_to_mask_nm);
    non_negative(format!("{at}/silk_to_via_nm"), s.silk_to_via_nm);
    non_negative(format!("{at}/silk_to_silk_nm"), s.silk_to_silk_nm);
    non_negative(format!("{at}/silk_to_edge_nm"), s.silk_to_edge_nm);
    if let Some(c) = s.component_spacing {
        let at = format!("{at}/component_spacing");
        non_negative(format!("{at}/side_nm"), Some(c.side_nm));
        non_negative(format!("{at}/end_nm"), Some(c.end_nm));
        non_negative(format!("{at}/side_end_nm"), Some(c.side_end_nm));
        non_negative(format!("{at}/vertical_nm"), c.vertical_nm);
    }
    if let Some(t) = s.silk_text {
        non_negative(format!("{at}/silk_text/height_min_nm"), t.height_min_nm);
        non_negative(format!("{at}/silk_text/stroke_min_nm"), t.stroke_min_nm);
    }
}

/// A rule set's connection and plane fields (ryueda 16.C): spokes 2 to 4,
/// angles 0° or 45°, no negative lengths.
fn judge_planes(s: &RuleSet, at: &str, out: &mut Vec<Fault>) {
    let mut fault = |field: String, why: String| {
        out.push(Fault::error(Code::InvalidDocument, why).with("pointer", field));
    };
    let mut lengths = vec![
        ("plane_clearance_nm".to_owned(), s.plane_clearance_nm),
        ("plane_neck_min_nm".to_owned(), s.plane_neck_min_nm),
        ("return_stitch_max_nm".to_owned(), s.return_stitch_max_nm),
        ("stub_max_nm".to_owned(), s.stub_max_nm),
        ("exposed_max_nm".to_owned(), s.exposed_max_nm),
        ("via_stub_max_nm".to_owned(), s.via_stub_max_nm),
        ("creepage_nm".to_owned(), s.creepage_nm),
        ("layer_clearance_nm".to_owned(), s.layer_clearance_nm),
    ];
    if let Some(t) = &s.testpoint {
        for (k, v) in [
            ("size_min_nm", t.size_min_nm),
            ("spacing_min_nm", t.spacing_min_nm),
            ("to_part_min_nm", t.to_part_min_nm),
            ("to_edge_min_nm", t.to_edge_min_nm),
        ] {
            lengths.push((format!("testpoint/{k}"), v));
        }
        if let Some(g) = t.grid_nm
            && g <= 0
        {
            fault(
                format!("{at}/testpoint/grid_nm"),
                format!("a grid is more than 0 nm, not {g}"),
            );
        }
        if t.sides.as_ref().is_some_and(Vec::is_empty) {
            fault(
                format!("{at}/testpoint/sides"),
                "sides holds top, bottom or both; leave it out for either".to_owned(),
            );
        }
    }
    for (k, p) in s.parallel.iter().flatten().enumerate() {
        lengths.push((format!("parallel/{k}/gap_nm"), Some(p.gap_nm)));
        lengths.push((format!("parallel/{k}/length_max_nm"), Some(p.length_max_nm)));
    }
    if s.parallel.as_ref().is_some_and(Vec::is_empty) {
        fault(
            format!("{at}/parallel"),
            "parallel holds one entry or more; leave it out for none".to_owned(),
        );
    }
    if let Some(c) = s.connect {
        if let Some(n) = c.spokes
            && !(2..=4).contains(&n)
        {
            fault(
                format!("{at}/connect/spokes"),
                format!("a connection has 2, 3 or 4 spokes, not {n}"),
            );
        }
        if let Some(a) = c.angle
            && a != 0
            && a != 45
        {
            fault(
                format!("{at}/connect/angle"),
                format!("spokes turn 0 or 45 degrees, not {a}"),
            );
        }
        lengths.push(("connect/spoke_nm".to_owned(), c.spoke_nm));
        lengths.push(("connect/gap_nm".to_owned(), c.gap_nm));
    }
    for (k, v) in lengths {
        if let Some(v) = v
            && v < 0
        {
            fault(format!("{at}/{k}"), format!("{v} nm is negative"));
        }
    }
}

/// A rule set's copper and SMT pad fields (ryueda 16.D): angles inside
/// (0°, 180°), shares above 0, no negative lengths, layer pairs of two
/// different layers the board has.
fn judge_copper(s: &RuleSet, at: &str, copper: usize, out: &mut Vec<Fault>) {
    let mut fault = |field: String, why: String| {
        out.push(Fault::error(Code::InvalidDocument, why).with("pointer", field));
    };
    if let Some(a) = s.acute_angle_min_mdeg
        && !(1..180_000).contains(&a)
    {
        fault(
            format!("{at}/acute_angle_min_mdeg"),
            format!("a least angle lies between 0 and 180 degrees, not {a} millidegrees"),
        );
    }
    if let Some(n) = s.smd_neck
        && n.width_max_ppm <= 0
    {
        fault(
            format!("{at}/smd_neck/width_max_ppm"),
            format!(
                "a track's share of its pad is above 0, not {}",
                n.width_max_ppm
            ),
        );
    }
    let mut lengths = vec![
        ("copper_sliver_min_nm".to_owned(), s.copper_sliver_min_nm),
        ("smd_to_corner_nm".to_owned(), s.smd_to_corner_nm),
        ("smd_to_plane_max_nm".to_owned(), s.smd_to_plane_max_nm),
    ];
    if let Some(n) = s.neck {
        if n.width_min_nm <= 0 {
            fault(
                format!("{at}/neck/width_min_nm"),
                format!("a neck's least width is above 0, not {} nm", n.width_min_nm),
            );
        }
        lengths.push(("neck/length_max_nm".to_owned(), Some(n.length_max_nm)));
    }
    if let Some(c) = s.corners {
        lengths.push(("corners/setback_min_nm".to_owned(), c.setback_min_nm));
        lengths.push(("corners/radius_min_nm".to_owned(), c.radius_min_nm));
    }
    if let Some(e) = s.edge_clearance_by {
        for (k, v) in e.entries() {
            lengths.push((format!("edge_clearance_by/{k}"), v));
        }
    }
    for (k, v) in lengths {
        if let Some(v) = v
            && v < 0
        {
            fault(format!("{at}/{k}"), format!("{v} nm is negative"));
        }
    }
    if let Some(ls) = &s.layers_allowed {
        if ls.is_empty() {
            fault(
                format!("{at}/layers_allowed"),
                "name at least one layer, or leave layers_allowed out".into(),
            );
        }
        for (i, l) in ls.iter().enumerate() {
            if super::file::CopperLayer::parse_short(l, copper).is_none() {
                fault(
                    format!("{at}/layers_allowed/{i}"),
                    format!("the board has no copper layer {l}"),
                );
            }
        }
    }
    for (i, [a, b]) in s.layer_pairs.iter().flatten().enumerate() {
        for (j, l) in [a, b].into_iter().enumerate() {
            if super::file::CopperLayer::parse_short(l, copper).is_none() {
                fault(
                    format!("{at}/layer_pairs/{i}/{j}"),
                    format!("the board has no copper layer {l}"),
                );
            }
        }
        if a == b {
            fault(
                format!("{at}/layer_pairs/{i}"),
                format!("a layer pair joins two layers, not {a} to itself"),
            );
        }
    }
}

fn judge_openings(s: &RuleSet, at: &str, out: &mut Vec<Fault>) {
    let mut change = |field: String, v: Option<i64>| {
        if let Some(v) = v
            && v.abs() > OPENING_CHANGE_MAX_NM
        {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    format!("{v} nm is more than 10 mm either way"),
                )
                .with("pointer", field),
            );
        }
    };
    if let Some(m) = s.mask {
        change(format!("{at}/mask/expansion_nm"), m.expansion_nm);
    }
    if let Some(pr) = s.paste {
        change(format!("{at}/paste/margin_nm"), pr.margin_nm);
    }
    if let Some(r) = s.paste.and_then(|p| p.ratio_ppm)
        && !(-1_000_000..=1_000_000).contains(&r)
    {
        out.push(
            Fault::error(
                Code::InvalidDocument,
                format!("a paste ratio is between -100% and 100%, not {r} ppm"),
            )
            .with("pointer", format!("{at}/paste/ratio_ppm")),
        );
    }
}

pub fn judge(r: &RulesFile, preset: &Preset, classes: &BTreeSet<Id>, copper: usize) -> Vec<Fault> {
    let mut out = Vec::new();
    judge_set(&r.defaults, preset, "/defaults", false, &mut out);
    judge_copper(&r.defaults, "/defaults", copper, &mut out);
    for (id, s) in &r.classes {
        let at = format!("/classes/{id}");
        if !classes.contains(id) {
            out.push(
                Fault::error(
                    Code::BoardClassNotFound,
                    format!("the design has no net class {id}"),
                )
                .with("pointer", &at)
                .with("class", id),
            );
            continue;
        }
        judge_set(s, preset, &at, true, &mut out);
        judge_copper(s, &at, copper, &mut out);
    }
    for (id, w) in &r.waivers {
        if NOT_WAIVABLE.contains(&w.code) {
            out.push(
                Fault::error(
                    Code::FindingNotWaivable,
                    format!(
                        "waiver {id}: {} can't be waived",
                        serde_json::json!(w.code).as_str().unwrap_or("")
                    ),
                )
                .with("pointer", format!("/waivers/{id}")),
            );
        }
        if id.len() != 16
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || w.reason.trim().is_empty()
        {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    format!("waiver {id} needs a finding's ID (16 hex digits) and a reason"),
                )
                .with("pointer", format!("/waivers/{id}")),
            );
        }
    }
    for (id, g) in &r.match_groups {
        let at = format!("/match_groups/{id}");
        let bad = |what: &str| {
            Fault::error(Code::InvalidDocument, format!("match group {id} {what}"))
                .with("pointer", &at)
        };
        if g.nets.is_empty() && g.pairs.is_empty() {
            out.push(bad("names no nets or pairs"));
        }
        if g.tolerance_nm.is_none() && g.tolerance_ps.is_none() && g.vias_match != Some(true) {
            out.push(bad("needs tolerance_nm, tolerance_ps or vias_match"));
        }
        if g.tolerance_nm.is_some_and(|x| x < 0) || g.tolerance_ps.is_some_and(|x| x < 0) {
            out.push(bad("has a negative tolerance"));
        }
    }
    judge_scoped(r, preset, classes, copper, &mut out);
    out
}

/// Codes whose severity a board can't change (ryueda 16.A): a short, an
/// open and a missing footprint are the circuit, not a preference; nor
/// can it silence that a rule may not apply.
pub const NOT_SEVERABLE: [Code; 5] = [
    // A limit of ryueda's own (#2214): never an error, never hidden.
    Code::RuleScopeUnreliable,
    Code::NetShort,
    Code::NetOpen,
    Code::BoardFootprintUnsupported,
    Code::NetClaimMismatch,
];

/// The codes a board's `severity` can set (#1746): DRC's, but those that
/// can't change. Their names, for refusals.
pub fn severable() -> Vec<String> {
    super::drc::RAISES
        .iter()
        .filter(|c| !NOT_SEVERABLE.contains(c))
        .map(|c| serde_json::json!(c).as_str().unwrap_or_default().to_owned())
        .collect()
}

/// The `smd_to_corner` of a board whose rules say none.
pub const SMD_TO_CORNER_NM: i64 = 200_000;

/// How far a setting honours a scope (#2214).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Honours {
    /// Shown, on a board, to do under the scope what it does everywhere,
    /// and nothing under the scope's `not`.
    Yes,
    /// The rule has no effect.
    Never,
    /// The rule is applied to some of what it names: a pour's fill is made
    /// without it.
    InPart,
    /// Nobody has shown it either way.
    Unshown,
}

/// How far each setting a scoped rule can hold honours a scope by a room
/// (`region`, `touching`), then one by a pour (`in_pour`) (#2214). All
/// but `Yes` warn (`rule_scope_unreliable`). `tests/scoped_rules.rs` holds
/// each `Yes` to a board, and each row to what its setting judges. What
/// isn't `Yes`:
/// - used while masks and pastes are made and pours are filled, before
///   anything is known to be in a pour (#2216): `mask`, `via_mask` and
///   `paste` don't follow `in_pour`, nor does a fill's part of the
///   clearances, `connect` and the edge clearances;
/// - judged for a whole net, which is in no room and no pour;
/// - judged of a part or its silk, which is in no pour;
/// - drawn with and judged by no check, so shown neither way.
pub const ROOM_POUR: &[(&str, Honours, Honours)] = {
    use Honours::*;
    &[
        ("clearance_nm", Yes, InPart),
        ("track_width_nm", Yes, Yes),
        ("via", Unshown, Unshown),
        ("hole_clearance_nm", Yes, Yes),
        ("edge_clearance_nm", Yes, InPart),
        ("pair", Never, Never),
        ("tune", Unshown, Unshown),
        ("impedance_tolerance_ppm", Never, Never),
        ("clearance_by", Yes, InPart),
        ("same_net", Yes, Yes),
        ("via_in_pad", Yes, Yes),
        ("mask", Yes, Never),
        ("via_mask", Yes, Never),
        ("paste", Yes, Never),
        ("mask_sliver_min_nm", Yes, Yes),
        ("silk_to_mask_nm", Yes, Never),
        ("silk_to_via_nm", Yes, Never),
        ("silk_to_silk_nm", Yes, Never),
        ("silk_to_edge_nm", Yes, Never),
        ("silk_text", Yes, Never),
        ("designator_orientation", Yes, Never),
        ("connect", Yes, InPart),
        ("plane_clearance_nm", Yes, InPart),
        ("plane_neck_min_nm", Yes, Yes),
        ("return_path", Yes, Yes),
        ("return_stitch_max_nm", Yes, Yes),
        ("acute_angle_min_mdeg", Yes, Yes),
        ("copper_sliver_min_nm", Yes, Yes),
        ("layer_pairs", Yes, Yes),
        ("edge_clearance_by", Yes, InPart),
        ("smd_to_corner_nm", Yes, Yes),
        ("smd_neck", Yes, Yes),
        ("smd_entry", Yes, Yes),
        ("smd_to_plane_max_nm", Yes, Yes),
        ("neck", Yes, Yes),
        ("component_spacing", Yes, Never),
        ("orientations", Yes, Never),
        ("polarised_same", Yes, Never),
        ("sides", Yes, Never),
        ("under_parts", Yes, Never),
        ("via_styles", Yes, Yes),
        ("layers_allowed", Yes, Yes),
        ("vias_max", Never, Never),
        ("corners", Yes, Yes),
        ("topology", Never, Never),
        ("stub_max_nm", Never, Never),
        ("exposed_max_nm", Never, Never),
        ("parallel", Never, Never),
        ("via_stub_max_nm", Yes, Yes),
        ("creepage_nm", Yes, Yes),
        ("layer_clearance_nm", Yes, Yes),
        ("routing_priority", Unshown, Unshown),
        ("testpoint_pads", Yes, Yes),
        ("testpoint", Yes, Yes),
        ("testpoint_required", Never, Never),
        ("testpoint_max", Never, Never),
    ]
};

/// What the warning says to do instead: `net` and `class` reach copper,
/// mask, via and whole-net settings but no silk or placement one, `part`
/// and `footprint` those (#2211).
const INSTEAD: &str = "scope a copper, mask or via setting by net or class instead, and a silk or placement one by part or footprint, then check that the rule finds what it should (edge_clearance by net or class misses copper on no net: set it for the whole board)";

/// A scoped rule whose scope some of its settings don't honour yet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unreliable {
    pub rule: String,
    /// The settings, as `board rules add` names them, and how far each
    /// honours the scope.
    pub settings: Vec<(String, Honours)>,
    /// The scope's keys they don't honour.
    pub scopes: Vec<&'static str>,
}

impl Unreliable {
    pub fn names(&self) -> Vec<&str> {
        self.settings.iter().map(|(n, _)| n.as_str()).collect()
    }

    pub fn message(&self) -> String {
        let said: Vec<String> = [
            (Honours::Never, "no effect"),
            (Honours::InPart, "a pour's fill is made without it"),
            (Honours::Unshown, "not reliably applied"),
        ]
        .into_iter()
        .filter_map(|(h, what)| {
            let of: Vec<&str> = self
                .settings
                .iter()
                .filter(|(_, x)| *x == h)
                .map(|(n, _)| n.as_str())
                .collect();
            (!of.is_empty()).then(|| format!("{} ({what})", of.join(", ")))
        })
        .collect();
        format!(
            "rule {} is scoped by {}, which ryueda doesn't fully support yet for {}: neither `board drc` nor the fabrication files can be relied on to follow it; {INSTEAD}",
            self.rule,
            self.scopes.join(" and "),
            said.join("; "),
        )
    }
}

/// The scoped rules [`ROOM_POUR`] says may not apply where their scopes
/// say, by ID. A setting the table lacks counts as shown neither way.
pub fn unreliable(r: &RulesFile) -> Vec<Unreliable> {
    use crate::query::Query;
    let mut out = Vec::new();
    for (id, s) in &r.scoped {
        let (mut rooms, mut pour) = (BTreeSet::new(), false);
        for q in std::iter::once(&s.scope).chain(&s.scope2) {
            q.walk("", &mut |_, t| match t {
                Query::Region(_) => _ = rooms.insert("region"),
                Query::Touching(_) => _ = rooms.insert("touching"),
                Query::InPour(_) => pour = true,
                _ => {}
            });
        }
        if rooms.is_empty() && !pour {
            continue;
        }
        let set = serde_json::to_value(&s.set).expect("serialises");
        let (mut settings, mut scopes) = (Vec::new(), BTreeSet::new());
        for name in set.as_object().into_iter().flat_map(|o| o.keys()) {
            let (by_room, by_pour) = ROOM_POUR
                .iter()
                .find(|(k, ..)| k == name)
                .map_or((Honours::Unshown, Honours::Unshown), |(_, a, b)| (*a, *b));
            let mut how = None;
            if pour && by_pour != Honours::Yes {
                scopes.insert("in_pour");
                how = Some(by_pour);
            }
            if !rooms.is_empty() && by_room != Honours::Yes {
                scopes.extend(&rooms);
                how = Some(by_room);
            }
            if let Some(how) = how {
                let key = name
                    .strip_suffix("_nm")
                    .or_else(|| name.strip_suffix("_mdeg"))
                    .unwrap_or(name);
                settings.push((key.to_owned(), how));
            }
        }
        if !settings.is_empty() {
            out.push(Unreliable {
                rule: id.to_string(),
                settings,
                scopes: scopes.into_iter().collect(),
            });
        }
    }
    out
}

/// The fields a scoped set can't hold yet (16.A), and the set without them.
fn unscopable(s: &RuleSet) -> (Vec<&'static str>, RuleSet) {
    let mut v = Vec::new();
    let mut rest = s.clone();
    if rest.length.take().is_some() {
        v.push("length");
    }
    if !std::mem::take(&mut rest.layers).is_empty() {
        v.push("layers");
    }
    if rest.pi.take().is_some() {
        v.push("pi");
    }
    if rest.fanout.take().is_some() {
        v.push("fanout");
    }
    if rest.pour.take().is_some() {
        v.push("pour");
    }
    if rest.courtyard_clearance_nm.take().is_some() {
        v.push("courtyard_clearance_nm");
    }
    if rest.placement_grid_nm.take().is_some() {
        v.push("placement_grid_nm");
    }
    (v, rest)
}

/// What a pair rule (`scope2`) may hold: clearances, and a connection
/// and a plane's clearance, judged item against pour (ryueda 16.C).
const PAIRWISE: [&str; 9] = [
    "parallel",
    "creepage_nm",
    "layer_clearance_nm",
    "component_spacing",
    "clearance_nm",
    "clearance_by",
    "same_net",
    "connect",
    "plane_clearance_nm",
];

/// The fields of a pair rule's set beyond [`PAIRWISE`]: what a pair
/// rule can't hold.
fn not_pairwise(s: &RuleSet) -> Vec<String> {
    let full = serde_json::to_value(s).expect("serialises");
    full.as_object()
        .into_iter()
        .flat_map(|o| o.keys())
        .filter(|k| !PAIRWISE.contains(&k.as_str()))
        .cloned()
        .collect()
}

/// The built-in part class of fine-pitch parts (ryueda 16.E): pitch
/// under 0.8 mm.
pub const FINE_PITCH: &str = "ryueda-fine-pitch";

/// The rules ryueda adds of its own (ryueda 16.E), as `board rules show
/// --builtin` lists them: never written to `rules.json`, and under every
/// rule of the board's (see [`Rules::under_parts_of`]).
pub fn builtin_rule() -> serde_json::Value {
    serde_json::json!({
        "id": FINE_PITCH,
        "builtin": true,
        "label": "ryueda: no copper under fine-pitch parts",
        "priority": -1,
        "scope": {"part_class": FINE_PITCH},
        "set": {"under_parts": "forbid"},
        "class": format!("parts whose pads are under {} mm apart, unless the board defines {FINE_PITCH}", super::under::FINE_PITCH_NM as f64 / 1e6),
    })
}

/// A `part_class` term naming no class of the file's, nor the built-in
/// one (ryueda 16.E).
fn part_class_fault(r: &RulesFile, ptr: &str, t: &crate::query::Query) -> Option<Fault> {
    let crate::query::Query::PartClass(c) = t else {
        return None;
    };
    (c != FINE_PITCH && !r.part_classes.keys().any(|k| k.as_str() == c)).then(|| {
        Fault::error(
            Code::PartClassNotFound,
            format!("the rules have no part class {c}"),
        )
        .with("pointer", ptr)
        .with("part_class", c)
    })
}

/// What is wrong with a query meant to pick parts alone (ryueda 16.E):
/// part classes and rooms take only `category`, `footprint`, `part`,
/// `all`, `any`, `not` and `everything`.
pub(crate) fn part_query_fault(q: &crate::query::Query, at: &str) -> Vec<Fault> {
    use crate::query::Query;
    let mut out = Vec::new();
    q.walk(at, &mut |ptr, t| {
        if let Some(m) = t.own_fault() {
            out.push(Fault::error(Code::InvalidDocument, m).with("pointer", ptr));
        }
        if !matches!(
            t,
            Query::Category(_)
                | Query::Footprint(_)
                | Query::Part(_)
                | Query::All(_)
                | Query::Any(_)
                | Query::Not(_)
                | Query::Everything(_)
        ) {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    "a part class or room picks parts: by category, footprint, part, all, any, not or everything".to_owned(),
                )
                .with("pointer", ptr),
            );
        }
    });
    out
}

/// Via styles' IDs (ryueda 16.F): each is an `id`, once in its list, and
/// one style wherever it is written.
fn via_style_faults(r: &RulesFile, copper: usize) -> Vec<Fault> {
    let mut out = Vec::new();
    let mut first: BTreeMap<&str, (&ViaStyle, String)> = BTreeMap::new();
    let sets = std::iter::once(("/defaults".to_owned(), &r.defaults))
        .chain(
            r.classes
                .iter()
                .map(|(id, s)| (format!("/classes/{id}"), s)),
        )
        .chain(
            r.scoped
                .iter()
                .map(|(id, s)| (format!("/scoped/{id}/set"), &s.set)),
        );
    for (at, set) in sets {
        if set.via.is_some() && set.via_styles.is_some() {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    "give via or via_styles, not both: via is the one-style shorthand",
                )
                .with("pointer", format!("{at}/via_styles")),
            );
        }
        if set.via_styles.as_ref().is_some_and(Vec::is_empty) {
            out.push(
                Fault::error(
                    Code::InvalidDocument,
                    "name at least one via style, or leave via_styles out",
                )
                .with("pointer", format!("{at}/via_styles")),
            );
        }
        let mut own = BTreeSet::new();
        for (i, v) in set.via_styles.iter().flatten().enumerate() {
            let field = |k: &str, m: String| {
                Fault::error(Code::InvalidDocument, m)
                    .with("pointer", format!("{at}/via_styles/{i}/{k}"))
            };
            if v.drill_nm <= 0 || v.diameter_nm <= v.drill_nm {
                out.push(field(
                    "diameter_nm",
                    format!(
                        "via style {}: the drill ({} nm) is positive and less than the diameter ({} nm)",
                        v.id, v.drill_nm, v.diameter_nm
                    ),
                ));
            }
            let index = |l: &Option<String>| {
                l.as_ref().map(|t| {
                    super::file::CopperLayer::parse_short(t, copper).and_then(|c| c.index(copper))
                })
            };
            for (k, l) in [("from", &v.from), ("to", &v.to)] {
                if index(l) == Some(None) {
                    out.push(field(
                        k,
                        format!(
                            "the board has no copper layer {}",
                            l.as_deref().unwrap_or("")
                        ),
                    ));
                }
            }
            if let (Some(Some(a)), Some(Some(b))) = (index(&v.from), index(&v.to))
                && a >= b
            {
                out.push(field("to", format!("via style {}: from is above to", v.id)));
            }
            let ptr = format!("{at}/via_styles/{i}/id");
            let bad =
                |m: String| Fault::error(Code::InvalidDocument, m).with("pointer", ptr.clone());
            if Id::parse(&v.id, "via style").is_err() {
                out.push(bad(format!(
                    "{} isn't an ID: a-z, 0-9, _ and -, starting with a letter or digit",
                    v.id
                )));
                continue;
            }
            if !own.insert(v.id.as_str()) {
                out.push(bad(format!("via style {} is listed twice", v.id)));
                continue;
            }
            match first.get(v.id.as_str()) {
                Some((w, there)) if *w != v => out.push(bad(format!(
                    "via style {} is another style at {there}: an ID names one style",
                    v.id
                ))),
                Some(_) => {}
                None => {
                    first.insert(v.id.as_str(), (v, ptr.clone()));
                }
            }
        }
    }
    out
}

/// The faults of one query at `at` (ryueda 16.A): its own, and names
/// the rules or the board lack (a part class, via style, net class or
/// layer).
pub(super) fn query_faults(
    q: &crate::query::Query,
    at: &str,
    r: &RulesFile,
    styles: &BTreeMap<&str, &ViaStyle>,
    copper: usize,
    classes: &BTreeSet<Id>,
    out: &mut Vec<Fault>,
) {
    use crate::query::Query;
    let invalid = |pointer: String, msg: String| {
        Fault::error(Code::InvalidDocument, msg).with("pointer", pointer)
    };
    q.walk(at, &mut |ptr, t| {
        if let Some(m) = t.own_fault() {
            out.push(invalid(ptr.to_owned(), m));
        }
        if let Some(f) = part_class_fault(r, ptr, t) {
            out.push(f);
        }
        if let Query::ViaStyle(v) = t
            && !styles.contains_key(v.as_str())
        {
            out.push(
                Fault::error(
                    Code::ViaStyleNotFound,
                    format!("no rule defines via style {v}"),
                )
                .with("pointer", ptr)
                .with("via_style", v),
            );
        }
        match t {
            Query::Class(c) if !classes.iter().any(|x| x.as_str() == c) => out.push(
                Fault::error(
                    Code::BoardClassNotFound,
                    format!("the design has no net class {c}"),
                )
                .with("pointer", ptr)
                .with("class", c),
            ),
            Query::Layer(ls) => {
                for l in ls.iter().filter(|l| layer_name_ok(l)) {
                    if super::file::CopperLayer::parse_short(l, copper).is_none() {
                        out.push(
                            Fault::error(
                                Code::BoardLayerNotFound,
                                format!("the board has no layer {l}"),
                            )
                            .with("pointer", ptr)
                            .with("layer", l),
                        );
                    }
                }
            }
            _ => {}
        }
    });
}

/// The faults of the scoped rules and the severities (ryueda 16.A).
fn judge_scoped(
    r: &RulesFile,
    p: &Preset,
    classes: &BTreeSet<Id>,
    copper: usize,
    out: &mut Vec<Fault>,
) {
    let invalid = |pointer: String, msg: String| {
        Fault::error(Code::InvalidDocument, msg).with("pointer", pointer)
    };
    for (id, q) in &r.part_classes {
        out.extend(part_query_fault(q, &format!("/part_classes/{id}")));
    }
    let styles = super::facts::styles(r);
    out.extend(via_style_faults(r, copper));
    // ryueda 16.G: the levels' testpoint_pads queries.
    if let Some(q) = &r.defaults.testpoint_pads {
        query_faults(
            q,
            "/defaults/testpoint_pads",
            r,
            &styles,
            copper,
            classes,
            out,
        );
    }
    for (id, c) in &r.classes {
        if let Some(q) = &c.testpoint_pads {
            query_faults(
                q,
                &format!("/classes/{id}/testpoint_pads"),
                r,
                &styles,
                copper,
                classes,
                out,
            );
        }
    }
    let mut seen: BTreeMap<i64, &Id> = BTreeMap::new();
    for (id, s) in &r.scoped {
        let at = format!("/scoped/{id}");
        if s.priority < 0 {
            out.push(invalid(
                format!("{at}/priority"),
                "a priority is 0 or more".into(),
            ));
        } else if let Some(other) = seen.insert(s.priority, id) {
            out.push(invalid(
                format!("{at}/priority"),
                format!(
                    "rule {id} has rule {other}'s priority {}: priorities are unique",
                    s.priority
                ),
            ));
        }
        for (name, q) in [("scope", Some(&s.scope)), ("scope2", s.scope2.as_ref())] {
            let Some(q) = q else { continue };
            query_faults(q, &format!("{at}/{name}"), r, &styles, copper, classes, out);
        }
        if let Some(q) = &s.set.testpoint_pads {
            query_faults(
                q,
                &format!("{at}/set/testpoint_pads"),
                r,
                &styles,
                copper,
                classes,
                out,
            );
        }
        let (bad, rest) = unscopable(&s.set);
        for f in bad {
            out.push(invalid(
                format!("{at}/set/{f}"),
                format!("{f} can't be scoped yet: set it on a class or the defaults"),
            ));
        }
        if s.scope2.is_some() {
            for f in not_pairwise(&rest) {
                out.push(invalid(
                    format!("{at}/set/{f}"),
                    format!(
                        "a pair rule (scope2) holds {}, not {f}",
                        PAIRWISE.join(", ")
                    ),
                ));
            }
        }
        judge_set(&rest, p, &format!("{at}/set"), true, out);
        judge_copper(&rest, &format!("{at}/set"), copper, out);
    }
    for name in r.severity.keys() {
        let at = format!("/severity/{name}");
        match serde_json::from_value::<Code>(serde_json::json!(name)) {
            Err(_) => out.push(invalid(at, format!("{name} isn't a code"))),
            Ok(c) if NOT_SEVERABLE.contains(&c) => out.push(invalid(
                at,
                format!("{name}'s severity can't change: fix it"),
            )),
            // Board lint's codes (ryueda 16.H) are priced by its own file.
            Ok(c) if super::lint::is_lint(c) => out.push(invalid(
                at,
                format!("{name} is board lint's: `ryueda board lint configure --severity` sets it"),
            )),
            // #1746: a code DRC never raises (an SI or PI analysis's, ERC's)
            // would be written and do nothing.
            Ok(c) if !super::drc::RAISES.contains(&c) => out.push(invalid(
                at,
                format!("{name} isn't a code DRC raises: a board's severity sets DRC's codes only"),
            )),
            Ok(_) => {}
        }
    }
}

/// A resolved value and the layer that set it: `class:<id>`, `board`,
/// `preset:<name>`, or `ryueda` (a built-in default).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Resolved {
    pub value: i64,
    pub source: String,
}

/// What a target asks of a net on one layer (ryueda 8.C): the width (and
/// a pair's gap) and the model, or why there is none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Solved {
    Single {
        width: i64,
        model: &'static str,
    },
    Pair {
        width: Resolved,
        gap: Resolved,
        model: &'static str,
    },
    Unreachable {
        closest_mohm: i64,
        at_nm: i64,
        model: &'static str,
        /// What the solve searched: `width` or `gap` (#1284).
        solved: &'static str,
        /// A pair's other quantity, held while it searched, with its
        /// source; `None` for a single net.
        held: Option<Resolved>,
    },
    NoData {
        entry: usize,
    },
}

/// A set `pair.width` the impedance solve gives way (ryueda 15.E).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overridden {
    /// The pair's P half.
    pub net: String,
    pub layer: usize,
    pub set: i64,
    pub used: i64,
    /// `impedance:<model>`.
    pub source: String,
}

impl Overridden {
    /// The `rule_overridden` warning: what gave way, and how to keep it.
    pub fn warning(&self, layer: &str) -> crate::error::Error {
        crate::error::Error::new(
            crate::error::Code::RuleOverridden,
            format!(
                "pair.width {} nm gives way on {layer} for {}'s pair: the impedance target sets {} nm ({}) at the set pair.gap; to keep the width, unset pair.gap (the gap is then solved instead) or drop the impedance target",
                self.set, self.net, self.used, self.source
            ),
        )
        .with("rule", "pair.width")
        .with("set", self.set)
        .with("used", self.used)
        .with("source", self.source.as_str())
        .with("net", self.net.as_str())
        .with("layer", layer)
    }
}

/// The pair quantity a solve didn't search: `gap` for `width`, and back.
pub fn other_of(solved: &str) -> &'static str {
    if solved == "width" { "gap" } else { "width" }
}

impl Solved {
    /// As `rules show` and `board impedance` print it.
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::json;
        match self {
            Solved::Single { width, model } => {
                json!({"width_nm": width, "source": format!("impedance:{model}")})
            }
            Solved::Pair { width, gap, .. } => json!({"width_nm": width, "gap_nm": gap}),
            Solved::Unreachable {
                closest_mohm,
                at_nm,
                model,
                solved,
                held,
            } => {
                let mut u = json!({"closest_mohm": closest_mohm, "at_nm": at_nm,
                                   "model": model, "solved": solved});
                if let Some(h) = held {
                    u["held"] = json!(other_of(solved));
                    u["held_nm"] = json!(h.value);
                    u["held_source"] = json!(h.source);
                }
                json!({"unreachable": u})
            }
            Solved::NoData { entry } => json!({"no_data": {"entry": entry}}),
        }
    }
}

/// A pair's resolved rules on one layer (ryueda 8.C).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairResolved {
    pub width: Resolved,
    pub gap: Resolved,
    /// Whether DRC judges the gap: a rule sets it or a target solves it.
    pub judged_gap: bool,
    pub uncoupled_max: Option<Resolved>,
    pub skew_max: Option<Resolved>,
    pub via_pitch: Resolved,
    /// Its neck and the neck's source (ryueda 16.F).
    pub neck: Option<(PairNeck, String)>,
    pub phase_max: Option<Resolved>,
}

/// A board's rules resolved against its preset and its design's classes.
#[derive(Clone, Debug)]
pub struct Rules {
    pub preset: std::sync::Arc<Preset>,
    pub file: RulesFile,
    /// Each board net (as the board names it: `sda`, `rail:gnd`) that has a
    /// class, with it.
    pub class_of: BTreeMap<String, Id>,
    /// Each net with a matched pair partner: the partner (as the board
    /// names it) and this half's polarity (ryueda 8.C).
    pub pair_of: BTreeMap<String, (String, crate::conn::Polarity)>,
    /// Each controlled net's impedance target, milliohms: single-ended
    /// for an unpaired net, differential for a pair's half.
    pub target_of: BTreeMap<String, i64>,
    /// How many copper layers the board has (2 until [`Rules::with_stackup`]).
    pub copper: usize,
    /// Those layers by position (`top`, `in1`, `bottom`), for a subject on
    /// several.
    pub layer_names: Vec<String>,
    /// Each copper layer's line, from the stackup: only when some net is
    /// controlled.
    pub lines: Vec<Result<ryu_board::impedance::Geometry, super::stackup::NoData>>,
    /// The copper layers each line is referenced to, above and below
    /// (`stackup::references`), beside `lines`.
    pub refs: Vec<[Option<usize>; 2]>,
    /// Each controlled net's solve on each layer.
    pub solved: BTreeMap<(String, usize), Solved>,
    /// Each placed part's designator and footprint, by occurrence (the
    /// string `layout::Key::Pad.occ` and `PadInfo.occurrence` hold).
    pub parts: BTreeMap<String, PartFacts>,
    /// The scoped rules, highest priority first (ryueda 16.A).
    pub order: Vec<(Id, Scoped)>,
    /// The rooms each item lies in (ryueda 16.E): set by each check from
    /// its shapes ([`super::room::membership`]), never held between edits.
    pub rooms: std::sync::Arc<super::room::Membership>,
    /// The facts 16.F's query terms ask of an item, by its reference: set
    /// by each check from its shapes, and only when some scope asks them.
    pub facts: std::sync::Arc<ItemFacts>,
    /// Which pads drive their nets and which are a resistor's (ryueda
    /// 16.F's topology): set by each check from the netlist, and only
    /// when some level sets a topology.
    pub roles: std::sync::Arc<super::topology::Roles>,
    /// Whether board lint's scopes ask `in_pour`, and `via_style` (ryueda
    /// 16.I): set by each check, beside what the rules' own ask.
    pub lint_asks: (bool, bool),
    /// Board lint's mandatory rules, each with the layer that says so
    /// (ryueda 16.I): set by each check, likewise.
    pub lint_mandatory: Vec<(Code, super::lint::Layer)>,
    /// The user board rules whose findings are DRC errors too, by full ID.
    pub lint_must: Vec<String>,
    /// The gaps an import's own rounding put under their rule, that still
    /// hold (#2501): set by each check from the import's record.
    pub rounded: std::sync::Arc<crate::import::rounded::Held>,
}

/// A least distance two nets' copper keep that isn't a clearance: which
/// key says it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apart {
    /// `creepage_nm`: over an outer layer's surface (ryueda 16.F).
    Surface,
    /// `layer_clearance_nm`: between two layers (ryueda 16.K).
    Layers,
}

impl Apart {
    pub fn of(self, s: &RuleSet) -> Option<i64> {
        match self {
            Apart::Surface => s.creepage_nm,
            Apart::Layers => s.layer_clearance_nm,
        }
    }
}

/// What binds copper to an [`Apart`] distance (ryueda 27.A): its own level's, and the
/// sides it is on of each pair rule that sets one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ApartSides {
    pub level: bool,
    /// By pair rule: whether its `scope` holds it, and its `scope2`.
    pub first: Vec<bool>,
    pub second: Vec<bool>,
}

impl ApartSides {
    /// Whether [`Rules::apart_of`] gives these two a distance.
    pub fn binds(&self, o: &ApartSides) -> bool {
        let across = |a: &[bool], b: &[bool]| a.iter().zip(b).any(|(x, y)| *x && *y);
        self.level || o.level || across(&self.first, &o.second) || across(&self.second, &o.first)
    }

    /// Takes in another's: what binds either.
    pub fn join(&mut self, o: &ApartSides) {
        self.level |= o.level;
        for (a, b) in [(&mut self.first, &o.first), (&mut self.second, &o.second)] {
            a.resize(a.len().max(b.len()), false);
            a.iter_mut().zip(b).for_each(|(x, y)| *x |= y);
        }
    }
}

/// The names of `n` copper layers by position.
pub(crate) fn positions(n: usize) -> Vec<String> {
    (0..n)
        .map(|l| super::file::CopperLayer::at(l, n).short())
        .collect()
}

/// The copper layers an object is judged on, by position.
#[derive(Clone, Copy, Debug)]
pub enum On<'a> {
    /// One: a track's, or the one a pad or via is judged on.
    One(&'a str),
    /// Every layer it passes through: a via's, a through pad's, a hole's.
    Span(&'a [String]),
}

/// What `in_pour` and `via_style` ask of an item (ryueda 16.F), by its
/// reference (`<board>:track/<id>`, `<board>:via/<id>`, a pad's).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ItemFacts {
    /// Whether the rules ask `in_pour` and `via_style` at all.
    pub asks_in_pour: bool,
    pub asks_via_style: bool,
    /// The items lying wholly inside a pour of their own net.
    pub in_pour: BTreeSet<String>,
    /// Each via's styles, by ID.
    pub via_styles: BTreeMap<String, Vec<String>>,
}

impl ItemFacts {
    pub fn is_empty(&self) -> bool {
        !self.asks_in_pour && !self.asks_via_style
    }
}

/// What a rule's query can ask of a part (ryueda 16.A).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PartFacts {
    pub refdes: Option<String>,
    pub footprint: Option<String>,
    /// Its library component's category (`capacitor`), for 16.D's
    /// `category` scopes and `smd_to_plane`'s default.
    pub category: Option<String>,
    /// The part classes it is in, sorted (ryueda 16.E).
    pub classes: Vec<String>,
    /// The least centre distance between two of its pads on one side
    /// (ryueda 16.E), for the built-in fine-pitch class.
    pub pitch_nm: Option<i64>,
}

/// Each occurrence's category by its local reference (ryueda 16.D): its
/// placed library component's, given or from its prefix, as
/// `board select` reads it.
pub fn part_categories(
    p: &crate::project::Project,
    design: &crate::id::Id,
    n: &crate::netlist::Netlist,
) -> BTreeMap<String, String> {
    n.occurrences
        .iter()
        .filter_map(|o| {
            let lc = crate::erc::placed_libcomp(p, &o.of)?.item.as_ref().ok()?;
            Some((
                super::occ::local(design, &o.reference),
                lc.category().0.as_str().to_owned(),
            ))
        })
        .collect()
}

/// The placement grid when the rules give none: 0.1 mm.
pub const PLACEMENT_GRID_NM: i64 = 100_000;

/// What a board's rules read of its design's nets, by local ID: each
/// net's class, its pair (both halves naming each other) and its
/// impedance target in mΩ. [`Rules::new`] is made of these, and
/// `live::rules_key` hashes them, so the rules a check holds are remade
/// whenever any of them moves (ryueda 21.C).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct NetTerms {
    pub class_of: BTreeMap<String, Id>,
    pub pair_of: BTreeMap<String, (String, crate::conn::Polarity)>,
    pub target_of: BTreeMap<String, i64>,
}

impl NetTerms {
    pub(crate) fn of(n: &crate::netlist::Netlist) -> NetTerms {
        let local = |id: &str| super::occ::local(&n.design, id);
        let mut t = NetTerms {
            class_of: n
                .nets
                .iter()
                .filter_map(|x| Some((local(&x.id), x.class.clone()?)))
                .collect(),
            ..NetTerms::default()
        };
        let mut by_id: Option<BTreeMap<&str, &crate::netlist::FlatNet>> = None;
        for x in &n.nets {
            if let Some(p) = &x.pair {
                let ids = by_id
                    .get_or_insert_with(|| n.nets.iter().map(|y| (y.id.as_str(), y)).collect());
                if let Some(o) = ids.get(p.with.as_str())
                    && o.pair
                        .as_ref()
                        .is_some_and(|b| b.with == x.id && b.polarity != p.polarity)
                {
                    t.pair_of.insert(local(&x.id), (local(&o.id), p.polarity));
                }
            }
            if let Some(v) = &x.impedance
                && let Ok(q) = crate::units::Quantity::electrical(v, crate::units::Dim::RESISTANCE)
                && q.si() > 0.0
            {
                t.target_of
                    .insert(local(&x.id), (q.si() * 1000.0 + 0.5) as i64);
            }
        }
        t
    }
}

impl Rules {
    /// A preset's rules alone: no rules.json, no classes.
    pub fn plain(preset: &Preset) -> Rules {
        Rules::from_parts(std::sync::Arc::new(preset.clone()), None, BTreeMap::new())
    }

    pub fn from_parts(
        preset: std::sync::Arc<Preset>,
        file: Option<RulesFile>,
        class_of: BTreeMap<String, Id>,
    ) -> Rules {
        let file = file.unwrap_or_default();
        // Highest priority first; ties (a fault of the file) by ID, so they
        // still resolve the same way every time.
        let mut order: Vec<(Id, Scoped)> = file
            .scoped
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        order.sort_by(|a, b| b.1.priority.cmp(&a.1.priority).then(a.0.cmp(&b.0)));
        Rules {
            preset,
            file,
            order,
            parts: BTreeMap::new(),
            class_of,
            pair_of: BTreeMap::new(),
            target_of: BTreeMap::new(),
            copper: 2,
            layer_names: positions(2),
            lines: Vec::new(),
            refs: Vec::new(),
            solved: BTreeMap::new(),
            rooms: Default::default(),
            facts: Default::default(),
            roles: Default::default(),
            lint_asks: (false, false),
            lint_mandatory: Vec::new(),
            lint_must: Vec::new(),
            rounded: Default::default(),
        }
    }

    /// The rules of a board whose design flattened to `n`.
    pub fn new(
        preset: std::sync::Arc<Preset>,
        file: Option<&RulesFile>,
        n: &crate::netlist::Netlist,
    ) -> Rules {
        let t = NetTerms::of(n);
        let mut r = Rules::from_parts(preset, file.cloned(), t.class_of);
        r.pair_of = t.pair_of;
        r.target_of = t.target_of;
        r
    }

    /// The stackup's lines and every controlled net's solve (ryueda 8.C);
    /// on a board without targets, only its copper count.
    pub fn with_stackup(mut self, s: &super::stackup::Stackup) -> Rules {
        self.lines.clear();
        self.refs.clear();
        self.solved.clear();
        let valid = super::stackup::judge(s).is_empty();
        self.copper = if valid { s.copper() } else { 2 };
        self.layer_names = positions(self.copper);
        if self.target_of.is_empty() || !valid {
            return self;
        }
        self.lines = (0..s.copper())
            .map(|l| super::stackup::line(s, l, self.preset.solder_mask))
            .collect();
        self.refs = (0..s.copper())
            .map(|l| super::stackup::references(s, l))
            .collect();
        let nets: Vec<(String, i64)> = self
            .target_of
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        for (net, target) in nets {
            for l in 0..self.lines.len() {
                let solved = self.solve(&net, target, l);
                self.solved.insert((net.clone(), l), solved);
            }
        }
        self
    }

    fn solve(&self, net: &str, target: i64, l: usize) -> Solved {
        use ryu_board::impedance::{self as z, Solve};
        let g = match &self.lines[l] {
            Ok(g) => *g,
            Err(e) => return Solved::NoData { entry: e.entry },
        };
        // A pair's floors are both halves'.
        let partner = self.pair_of.get(net).map(|(q, _)| q.as_str());
        let floor_w = self
            .track_width_min(Some(net))
            .value
            .max(partner.map_or(0, |q| self.track_width_min(Some(q)).value));
        let floor_g = self
            .clearance(Some(net))
            .value
            .max(partner.map_or(0, |q| self.clearance(Some(q)).value));
        let unreachable = |at: i64,
                           closest_mohm: i64,
                           model: &'static str,
                           solved: &'static str,
                           held: Option<Resolved>| Solved::Unreachable {
            closest_mohm,
            at_nm: at,
            model,
            solved,
            held,
        };
        if !self.pair_of.contains_key(net) {
            let model = g.single(floor_w as f64).0.name();
            return match z::solve_width(&g, target, floor_w) {
                Solve::Found(width) => Solved::Single { width, model },
                Solve::Unreachable { at, closest_mohm } => {
                    unreachable(at, closest_mohm, model, "width", None)
                }
            };
        }
        let model = g.diff(floor_w as f64, floor_g as f64).0.name();
        let src = || format!("impedance:{model}");
        match (
            self.pair_gap_rule(Some(net), l),
            self.pair_width_rule(Some(net), l),
        ) {
            (Some(gap), _) => match z::solve_pair_width(&g, target, gap.value, floor_w) {
                Solve::Found(w) => Solved::Pair {
                    width: Resolved {
                        value: w,
                        source: src(),
                    },
                    gap,
                    model,
                },
                Solve::Unreachable { at, closest_mohm } => {
                    unreachable(at, closest_mohm, model, "width", Some(gap))
                }
            },
            (None, width) => {
                let width = width.unwrap_or_else(|| self.track_width_default(Some(net)));
                match z::solve_pair_gap(&g, target, width.value, floor_g) {
                    Solve::Found(s) => Solved::Pair {
                        width,
                        gap: Resolved {
                            value: s,
                            source: src(),
                        },
                        model,
                    },
                    Solve::Unreachable { at, closest_mohm } => {
                        unreachable(at, closest_mohm, model, "gap", Some(width))
                    }
                }
            }
        }
    }

    /// `map`'s rule for copper layer `l`, naming the layer only when the
    /// map holds any (15.E's review: no String a lookup on a board
    /// without layer rules, the usual case).
    fn on_layer<'a>(
        &self,
        map: &'a BTreeMap<String, LayerRule>,
        l: usize,
    ) -> Option<&'a LayerRule> {
        if map.is_empty() {
            return None;
        }
        map.get(&super::file::CopperLayer::at(l, self.copper.max(2)).short())
    }

    /// A class's layer rule for `net` on layer `l`, with the class.
    fn layer_rule(&self, net: Option<&str>, l: usize) -> Option<(Id, LayerRule)> {
        let (id, s) = self.class_set(net)?;
        self.on_layer(&s.layers, l).map(|r| (id.clone(), *r))
    }

    /// A rule's value without the preset's fallback: `None` when neither
    /// the class nor the board sets it.
    fn set_by_rule(
        &self,
        net: Option<&str>,
        get: impl Fn(&RuleSet) -> Option<i64>,
    ) -> Option<Resolved> {
        let r = self.pick(net, get, 0, i64::MIN);
        (!r.source.starts_with("preset:")).then_some(r)
    }

    /// A per-layer value for `net` on layer `l`: the class's layer
    /// rule's, else, when the class doesn't set the field at all, the
    /// board defaults' layer rule's (ryueda 15.E, #1576). So a class's
    /// own value, on a layer or not, outranks the board's on a layer.
    fn layer_value(
        &self,
        net: Option<&str>,
        l: usize,
        on_layer: impl Fn(&LayerRule) -> Option<i64>,
        in_set: impl Fn(&RuleSet) -> Option<i64>,
    ) -> Option<Resolved> {
        if let Some((id, s)) = self.class_set(net) {
            if let Some(v) = self.on_layer(&s.layers, l).and_then(&on_layer) {
                return Some(Resolved {
                    value: v,
                    source: format!("class:{id}"),
                });
            }
            if in_set(s).is_some() {
                return None;
            }
        }
        let v = self
            .on_layer(&self.file.defaults.layers, l)
            .and_then(&on_layer)?;
        Some(Resolved {
            value: v,
            source: "board".to_owned(),
        })
    }

    /// The pair's gap a rule sets on layer `l`: the class's layer
    /// override, else the class's `pair.gap_nm`, else the board's layer
    /// override, else the board's `pair.gap_nm`.
    fn pair_gap_rule(&self, net: Option<&str>, l: usize) -> Option<Resolved> {
        let gap = |s: &RuleSet| s.pair.and_then(|p| p.gap_nm);
        self.layer_value(net, l, |r| r.pair.and_then(|p| p.gap_nm), gap)
            .or_else(|| self.set_by_rule(net, gap))
    }

    fn pair_width_rule(&self, net: Option<&str>, l: usize) -> Option<Resolved> {
        let width = |s: &RuleSet| s.pair.and_then(|p| p.width_nm);
        self.layer_value(net, l, |r| r.pair.and_then(|p| p.width_nm), width)
            .or_else(|| self.set_by_rule(net, width))
    }

    /// The width a track of `net` takes on layer `l` (ryueda 8.C): the
    /// class's per-layer width, else the solve for a controlled unpaired
    /// net, else the board's per-layer width (ryueda 15.E), else
    /// [`Rules::track_width_default`].
    ///
    /// Never under what a scoped rule asks of the net's tracks there, or
    /// its pair's width where that is one of a pair (ryueda 16.K): what a
    /// command draws, DRC accepts.
    pub fn track_width_on(&self, net: Option<&str>, l: usize) -> Resolved {
        let set = self.track_width_set(net, l);
        let paired = net.is_some_and(|n| self.pair_of.contains_key(n));
        if self.file.scoped.is_empty() && !paired || set.source.starts_with("impedance:") {
            return set;
        }
        let least = self.least_on(net, l);
        if least.value > set.value { least } else { set }
    }

    fn track_width_set(&self, net: Option<&str>, l: usize) -> Resolved {
        // A class's layer width outranks the solve; the board's layer
        // width ranks below it, as the board's plain width does (15.E's
        // review).
        let layer = self.layer_value(net, l, |r| r.track_width_nm, |s| s.track_width_nm);
        if let Some(r) = layer.as_ref().filter(|r| r.source != "board") {
            return r.clone();
        }
        if let Some(n) = net
            && let Some(Solved::Single { width, model }) = self.solved.get(&(n.to_owned(), l))
        {
            return Resolved {
                value: *width,
                source: format!("impedance:{model}"),
            };
        }
        layer.unwrap_or_else(|| self.track_width_default(net))
    }

    /// The set `pair.width` the impedance solve gives way on layer `l`
    /// for `net`'s pair (ryueda 15.E, #1266): with the gap set too, the
    /// width is solved at the gap, and a set width that differs isn't
    /// what's used.
    pub fn width_overridden(&self, net: &str, l: usize) -> Option<Overridden> {
        let Some(Solved::Pair { width, .. }) = self.solved.get(&(net.to_owned(), l)) else {
            return None;
        };
        let set = self.pair_width_rule(Some(net), l)?;
        (width.source.starts_with("impedance:") && width.value != set.value).then(|| Overridden {
            net: net.to_owned(),
            layer: l,
            set: set.value,
            used: width.value,
            source: width.source.clone(),
        })
    }

    /// Every pair's set width the solve gives way, by its P half's name
    /// (one per pair and layer), pairs and layers in order.
    pub fn overridden(&self) -> Vec<Overridden> {
        self.pair_of
            .iter()
            .filter(|(_, (_, pol))| *pol == crate::conn::Polarity::P)
            .flat_map(|(n, _)| (0..self.copper).filter_map(move |l| self.width_overridden(n, l)))
            .collect()
    }

    /// A pair's rules on layer `l`, for either half (ryueda 8.C).
    pub fn pair_on(&self, net: &str, l: usize) -> PairResolved {
        let solved = self.solved.get(&(net.to_owned(), l));
        // Both halves' rules bind the pair: without a pair rule its gap is
        // the clearance the two nets need of each other, and its width the
        // larger of their widths.
        let partner = self.pair_of.get(net).map(|(q, _)| q.as_str());
        let both = |f: &dyn Fn(Option<&str>) -> Resolved| -> Resolved {
            let a = f(Some(net));
            match partner.map(|q| f(Some(q))) {
                Some(b) if b.value > a.value => b,
                _ => a,
            }
        };
        let (width, gap) = match solved {
            Some(Solved::Pair { width, gap, .. }) => (width.clone(), gap.clone()),
            _ => (
                {
                    let set = self
                        .pair_width_rule(Some(net), l)
                        .unwrap_or_else(|| both(&|n| self.track_width_default(n)));
                    // What a command draws, DRC accepts (ryueda 16.K): a
                    // class's or a layer's track width may ask more.
                    let least = both(&|n| self.least_on(n, l));
                    if least.value > set.value { least } else { set }
                },
                self.pair_gap_rule(Some(net), l)
                    .unwrap_or_else(|| both(&|n| self.clearance(n))),
            ),
        };
        let (via, _) = self.via_default(Some(net));
        let via_pitch = self
            .set_by_rule(Some(net), |s| s.pair.and_then(|p| p.via_pitch_nm))
            .unwrap_or(Resolved {
                value: via.diameter_nm + gap.value,
                source: "ryueda".into(),
            });
        let judged_gap = self.pair_gap_rule(Some(net), l).is_some()
            || matches!(solved, Some(Solved::Pair { .. }));
        PairResolved {
            width,
            gap,
            judged_gap,
            uncoupled_max: self.set_by_rule(Some(net), |s| s.pair.and_then(|p| p.uncoupled_max_nm)),
            skew_max: self.set_by_rule(Some(net), |s| s.pair.and_then(|p| p.skew_max_nm)),
            via_pitch,
            neck: self
                .set_by_rule(Some(net), |s| s.pair.and_then(|p| p.neck.map(|x| x.gap_nm)))
                .and_then(|g| {
                    let l = self.set_by_rule(Some(net), |s| {
                        s.pair.and_then(|p| p.neck.map(|x| x.length_max_nm))
                    })?;
                    Some((
                        PairNeck {
                            gap_nm: g.value,
                            length_max_nm: l.value,
                        },
                        g.source,
                    ))
                }),
            phase_max: self.set_by_rule(Some(net), |s| s.pair.and_then(|p| p.phase_max_ps)),
        }
    }

    /// A rail's power integrity rules (ryueda 12.E): each field the
    /// class's, else the board's, else its default; `sources` and `loads`
    /// the class's list when it has one, else the board's.
    pub fn pi_of(&self, net: &str) -> PiResolved {
        let class = self.class_set(Some(net)).and_then(|(_, s)| s.pi.clone());
        let board = self.file.defaults.pi.clone();
        let list = |f: fn(&PiRule) -> &Vec<String>| -> Vec<String> {
            class
                .as_ref()
                .map(f)
                .filter(|l| !l.is_empty())
                .or_else(|| board.as_ref().map(f))
                .cloned()
                .unwrap_or_default()
        };
        let num = |f: fn(&PiRule) -> Option<i64>, d: i64| {
            class
                .as_ref()
                .and_then(f)
                .or_else(|| board.as_ref().and_then(f))
                .unwrap_or(d)
        };
        PiResolved {
            sources: list(|r| &r.sources),
            loads: list(|r| &r.loads),
            drop_max_ppm: num(|r| r.drop_max_ppm, 30_000),
            rise_max_mc: num(|r| r.rise_max_mc, 10_000),
            temperature_mc: num(|r| r.temperature_mc, 20_000),
            decoupling_loop_max_nm: num(|r| r.decoupling_loop_max_nm, 10_000_000),
        }
    }

    /// A net's fanout rule for its pads on layer `l` (ryueda 17.C): each
    /// field the class's layer rule's, else the class's, else the
    /// board's, else its default (the pattern, [`FANOUT_STUB_NM`], SMD
    /// pads).
    pub fn fanout_on(&self, net: Option<&str>, l: usize) -> FanoutResolved {
        let layer = self.layer_rule(net, l).and_then(|(_, r)| r.fanout);
        let class = self.class_set(net).and_then(|(_, s)| s.fanout);
        let board_layer = self
            .on_layer(&self.file.defaults.layers, l)
            .and_then(|r| r.fanout);
        let board = self.file.defaults.fanout;
        let sets = [layer, class, board_layer, board];
        let first = |f: &dyn Fn(&FanoutRule) -> bool| sets.iter().flatten().find(|r| f(r)).copied();
        FanoutResolved {
            direction: first(&|r| r.direction.is_some())
                .and_then(|r| r.direction)
                .unwrap_or(FanoutDirection::Pattern),
            stub_max_nm: first(&|r| r.stub_max_nm.is_some())
                .and_then(|r| r.stub_max_nm)
                .unwrap_or(FANOUT_STUB_NM),
            pads: first(&|r| r.pads.is_some())
                .and_then(|r| r.pads)
                .unwrap_or(FanoutPads::Smd),
        }
    }

    /// How far off its target a controlled track may be, millionths
    /// (default 10 %).
    pub fn impedance_tolerance(&self, net: Option<&str>) -> Resolved {
        self.set_by_rule(net, |s| s.impedance_tolerance_ppm)
            .unwrap_or(Resolved {
                value: 100_000,
                source: "ryueda".into(),
            })
    }

    /// A class's length rule, with its class.
    pub fn length_of(&self, net: &str) -> Option<(Id, LengthRule)> {
        let (id, s) = self.class_set(Some(net))?;
        s.length.map(|l| (id.clone(), l))
    }

    pub fn has_length_rules(&self) -> bool {
        self.file.classes.values().any(|s| s.length.is_some())
    }

    /// Meanders' amplitude and spacing for `net` of width `w`: the rules',
    /// else three widths and two (design 1036), or the width and the net's
    /// clearance where that is more, so a tune by default is never refused
    /// for its spacing.
    pub fn tune_of(&self, net: &str, w: i64) -> (Resolved, Resolved) {
        let a = self
            .set_by_rule(Some(net), |s| s.tune.and_then(|t| t.amplitude_nm))
            .unwrap_or(Resolved {
                value: 3 * w,
                source: "ryueda".into(),
            });
        let s = self
            .set_by_rule(Some(net), |s| s.tune.and_then(|t| t.spacing_nm))
            .unwrap_or(Resolved {
                value: (2 * w).max(w + self.clearance(Some(net)).value),
                source: "ryueda".into(),
            });
        (a, s)
    }

    fn class_set(&self, net: Option<&str>) -> Option<(&Id, &RuleSet)> {
        let id = self.class_of.get(net?)?;
        Some((id, self.file.classes.get(id)?))
    }

    /// The class's value, else the board's, else `fallback` from the preset;
    /// never under `floor`.
    fn pick(
        &self,
        net: Option<&str>,
        get: impl Fn(&RuleSet) -> Option<i64>,
        fallback: i64,
        floor: i64,
    ) -> Resolved {
        self.pick_for(&self.subject_net(net), get, fallback, floor)
    }

    /// The parts' facts, from the board's occurrences (ryueda 16.A).
    pub fn with_parts(
        mut self,
        occs: &[super::occ::Occ],
        categories: &BTreeMap<String, String>,
    ) -> Rules {
        self.parts = occs
            .iter()
            .map(|o| {
                (
                    o.reference.clone(),
                    PartFacts {
                        refdes: o.refdes.clone(),
                        footprint: o.footprint_ref.clone(),
                        category: categories.get(&o.reference).cloned(),
                        classes: Vec::new(),
                        pitch_nm: o.footprint.and_then(super::under::footprint_pitch),
                    },
                )
            })
            .collect();
        self.classify_parts();
        self
    }

    /// Puts each part in the classes whose queries match it (ryueda 16.E).
    pub fn classify_parts(&mut self) {
        let classes: Vec<(String, crate::query::Query)> = self
            .file
            .part_classes
            .iter()
            .map(|(k, q)| (k.to_string(), q.clone()))
            .collect();
        for f in self.parts.values_mut() {
            let s = crate::query::Subject {
                part: f.refdes.as_deref(),
                footprint: f.footprint.as_deref(),
                category: f.category.as_deref(),
                ..Default::default()
            };
            f.classes = classes
                .iter()
                .filter(|(_, q)| q.matches(&s))
                .map(|(k, _)| k.clone())
                .collect();
            // The built-in class, unless the board defines one of its name.
            if f.pitch_nm.is_some_and(|p| p < super::under::FINE_PITCH_NM)
                && !classes.iter().any(|(k, _)| k == FINE_PITCH)
            {
                f.classes.push(FINE_PITCH.to_owned());
                f.classes.sort();
            }
        }
    }

    /// What a net-only lookup knows: the net, its class and its pair.
    pub fn subject_net<'a>(&'a self, net: Option<&'a str>) -> crate::query::Subject<'a> {
        crate::query::Subject {
            net,
            class: net.and_then(|n| self.class_of.get(n)).map(|c| c.as_str()),
            diff_pair: net
                .and_then(|n| self.pair_of.get(n))
                .map(|(q, _)| q.as_str()),
            ..Default::default()
        }
    }

    /// What an object of the board is to a rule's query (ryueda 27.A,
    /// #2214): the one place it is made, so every rule DRC judges per
    /// object knows the same of it. `occ` is the part it is of and
    /// `reference` the object's own, by which its rooms, its pour and its
    /// styles are found.
    pub fn subject_object<'a>(
        &'a self,
        net: Option<&'a str>,
        kind: crate::query::Kind,
        on: On<'a>,
        occ: Option<&str>,
        reference: &str,
    ) -> crate::query::Subject<'a> {
        let mut s = self.subject_net(net);
        s.kind = Some(kind);
        match on {
            On::One(l) => s.layer = Some(l),
            On::Span([l]) => s.layer = Some(l),
            On::Span(ls) => s.layers = Some(ls),
        }
        if let Some(p) = occ.and_then(|o| self.parts.get(o)) {
            s.part = p.refdes.as_deref();
            s.footprint = p.footprint.as_deref();
            s.category = p.category.as_deref();
            s.part_classes = Some(&p.classes);
        }
        self.in_rooms(&mut s, reference);
        s
    }

    /// The layers from one index to another, as a subject is on them.
    pub fn span(&self, from: usize, to: usize) -> On<'_> {
        On::Span(self.layer_names.get(from..=to).unwrap_or(&self.layer_names))
    }

    /// A track on its layer.
    pub fn subject_track<'a>(
        &'a self,
        t: &'a super::shapes::TrackInfo,
        layer: &'a str,
        reference: &str,
    ) -> crate::query::Subject<'a> {
        self.subject_object(
            Some(&t.net),
            crate::query::Kind::Track,
            On::One(layer),
            None,
            reference,
        )
    }

    /// A via on every layer it joins.
    pub fn subject_via<'a>(
        &'a self,
        v: &'a super::shapes::ViaInfo,
        reference: &str,
    ) -> crate::query::Subject<'a> {
        let on = self.span(v.from, v.to);
        self.subject_object(Some(&v.net), crate::query::Kind::Via, on, None, reference)
    }

    /// A drill, which knows what the pad or via it is in does; `net` is
    /// that pad's or via's.
    pub fn subject_hole<'a>(
        &'a self,
        h: &super::shapes::HoleInfo,
        net: Option<&'a str>,
    ) -> crate::query::Subject<'a> {
        let occ = match &h.of {
            super::shapes::HoleOf::Pad { occ, .. } => Some(occ.as_str()),
            _ => None,
        };
        let on = self.span(h.span.0, h.span.1);
        self.subject_object(net, crate::query::Kind::Hole, on, occ, &h.owner)
    }

    /// The parts' facts by their labels (refdes), for silk owners
    /// (`<board>:<label>`) (ryueda 16.B).
    pub fn labels(&self) -> BTreeMap<&str, &PartFacts> {
        self.parts
            .values()
            .filter_map(|f| Some((f.refdes.as_deref()?, f)))
            .collect()
    }

    /// A silk item's subject (ryueda 16.B): its part when the owner is
    /// one (`<board>:<label>`), else the board's (a drawing). `labels` is
    /// [`Rules::labels`].
    pub fn subject_part<'a>(
        &'a self,
        owner: &'a str,
        kind: crate::query::Kind,
        layer: &'a str,
        labels: &BTreeMap<&'a str, &'a PartFacts>,
    ) -> crate::query::Subject<'a> {
        let mut s = self.subject_net(None);
        s.kind = Some(kind);
        s.layer = layer.split('.').nth(1);
        if let Some((_, label)) = owner.split_once(':')
            && !label.starts_with("drawing/")
        {
            s.part = Some(label);
            if let Some(f) = labels.get(label) {
                s.footprint = f.footprint.as_deref();
                s.category = f.category.as_deref();
                s.part_classes = Some(&f.classes);
            }
            self.in_rooms(&mut s, owner);
        }
        s
    }

    /// The highest-priority single-scope rule matching `s` that sets the
    /// field, with its source (ryueda 16.A).
    fn scoped_single<T>(
        &self,
        s: &crate::query::Subject,
        get: &impl Fn(&RuleSet) -> Option<T>,
    ) -> Option<(T, String)> {
        self.order
            .iter()
            .filter(|(_, r)| r.scope2.is_none() && r.scope.matches(s))
            .find_map(|(id, r)| get(&r.set).map(|v| (v, format!("rule:{id}"))))
    }

    /// The spacing two parts' bodies need facing `f` (ryueda 16.E): a pair
    /// rule matching them, else the larger single-scope rule either side
    /// matches, else the board's; `None` when nothing sets it.
    pub fn spacing_need(
        &self,
        a: &crate::query::Subject,
        b: &crate::query::Subject,
        f: Facing,
    ) -> Option<Resolved> {
        let get = |r: &RuleSet| r.component_spacing;
        if let Some((v, source)) = self.scoped_pair(a, b, &get) {
            return Some(Resolved {
                value: v.of(f),
                source,
            });
        }
        let side = [self.scoped_single(a, &get), self.scoped_single(b, &get)]
            .into_iter()
            .flatten()
            .max_by_key(|(v, _)| v.of(f));
        if let Some((v, source)) = side {
            return Some(Resolved {
                value: v.of(f),
                source,
            });
        }
        let d = self.file.defaults.component_spacing?;
        Some(Resolved {
            value: d.of(f),
            source: "board".into(),
        })
    }

    /// The rotations a part may take and the rule that says so (ryueda
    /// 16.E): the highest-priority rule matching it, else the board's;
    /// `None` when nothing lists them, or the list is `"any"`.
    pub fn orientations_of(&self, s: &crate::query::Subject) -> Option<(Vec<i64>, String)> {
        let get = |r: &RuleSet| r.orientations.clone();
        let (o, src) = self
            .scoped_single(s, &get)
            .or_else(|| Some((self.file.defaults.orientations.clone()?, "board".into())))?;
        match o {
            Orientations::Any(_) => None,
            Orientations::List(l) => Some((l, src)),
        }
    }

    /// The sides a part may sit on and the rule that says so (ryueda 16.E).
    pub fn sides_of(
        &self,
        s: &crate::query::Subject,
    ) -> Option<(Vec<super::file::PlacementSide>, String)> {
        let get = |r: &RuleSet| r.sides.clone();
        self.scoped_single(s, &get)
            .or_else(|| Some((self.file.defaults.sides.clone()?, "board".into())))
    }

    /// What copper of a net under a part is, and the rule that says so
    /// (ryueda 16.E): the highest-priority board rule matching the part
    /// and the net, else the net's class, else the board's, else the
    /// built-in `rule:ryueda-fine-pitch` (forbid) for a part in that
    /// class, else a warning. The built-in rule sits under every rule of
    /// the board's, its defaults included, so `"allow"` anywhere turns it
    /// off.
    pub fn under_parts_of(&self, s: &crate::query::Subject) -> (UnderParts, String) {
        let get = |r: &RuleSet| r.under_parts;
        if let Some(v) = self.scoped_single(s, &get) {
            return v;
        }
        if let Some((id, r)) = self.class_set(s.net)
            && let Some(v) = r.under_parts
        {
            return (v, format!("class:{id}"));
        }
        if let Some(v) = self.file.defaults.under_parts {
            return (v, "board".into());
        }
        if s.part_classes
            .is_some_and(|c| c.iter().any(|x| x == FINE_PITCH))
        {
            return (UnderParts::Forbid, format!("rule:{FINE_PITCH}"));
        }
        (UnderParts::Warn, "ryueda".into())
    }

    /// A part's subject with the net of copper under it (ryueda 16.E):
    /// [`Rules::subject_placed`] with the net and its class.
    pub fn subject_under<'a>(
        &'a self,
        owner: &'a str,
        net: &'a str,
        labels: &BTreeMap<&'a str, &'a PartFacts>,
        bottom: bool,
    ) -> crate::query::Subject<'a> {
        let mut s = self.subject_placed(owner, labels, bottom);
        let n = self.subject_net(Some(net));
        s.net = n.net;
        s.class = n.class;
        s.diff_pair = n.diff_pair;
        s
    }

    /// Whether a part's polarised parts share one rotation, and the rule
    /// that groups them (ryueda 16.E).
    pub fn polarised_same_of(&self, s: &crate::query::Subject) -> Option<String> {
        let get = |r: &RuleSet| r.polarised_same;
        let (on, src) = self
            .scoped_single(s, &get)
            .or_else(|| Some((self.file.defaults.polarised_same?, "board".into())))?;
        on.then_some(src)
    }

    /// The largest component spacing any rule sets, 0 when none does
    /// (ryueda 16.E): how far apart two courtyards are judged.
    pub fn spacing_reach(&self) -> i64 {
        self.file
            .defaults
            .component_spacing
            .iter()
            .chain(
                self.order
                    .iter()
                    .filter_map(|(_, r)| r.set.component_spacing.as_ref()),
            )
            .map(ComponentSpacing::reach)
            .max()
            .unwrap_or(0)
    }

    /// A part's subject by its owner (`<board>:<label>`), with no kind or
    /// layer (ryueda 16.E). `labels` is [`Rules::labels`].
    pub fn subject_owner<'a>(
        &'a self,
        owner: &'a str,
        labels: &BTreeMap<&'a str, &'a PartFacts>,
    ) -> crate::query::Subject<'a> {
        let mut s = self.subject_net(None);
        if let Some((_, label)) = owner.split_once(':') {
            s.part = Some(label);
            if let Some(f) = labels.get(label) {
                s.footprint = f.footprint.as_deref();
                s.category = f.category.as_deref();
                s.part_classes = Some(&f.classes);
            }
        }
        self.in_rooms(&mut s, owner);
        s
    }

    /// A placed part (ryueda 27.A): [`Rules::subject_owner`] with the side
    /// it is on and that side's copper layer.
    pub fn subject_placed<'a>(
        &'a self,
        owner: &'a str,
        labels: &BTreeMap<&'a str, &'a PartFacts>,
        bottom: bool,
    ) -> crate::query::Subject<'a> {
        let mut s = self.subject_owner(owner, labels);
        s.layer = Some(if bottom { "bottom" } else { "top" });
        s
    }

    /// Sets a subject's rooms from the check's membership, by the item's
    /// reference (ryueda 16.E), once a check has worked it out.
    pub fn in_rooms<'a>(&'a self, s: &mut crate::query::Subject<'a>, reference: &str) {
        let f = &*self.facts;
        if f.asks_in_pour {
            s.in_pour = Some(f.in_pour.contains(reference));
        }
        if f.asks_via_style
            && match s.kind {
                Some(crate::query::Kind::Via) => true,
                // A via's drill is of its via's styles.
                Some(crate::query::Kind::Hole) => reference.contains(":via/"),
                _ => false,
            }
        {
            s.via_styles = Some(f.via_styles.get(reference).map_or(&[][..], Vec::as_slice));
        }
        if !self.rooms.known {
            return;
        }
        let r = self.rooms.by.get(reference);
        s.regions = Some(r.map_or(&[][..], |r| &r.inside));
        s.regions_touching = Some(r.map_or(&[][..], |r| &r.touching));
    }

    /// The height gap two parts' rule asks, when it sets one (ryueda 16.E).
    pub fn spacing_vertical(
        &self,
        a: &crate::query::Subject,
        b: &crate::query::Subject,
    ) -> Option<i64> {
        let get = |r: &RuleSet| r.component_spacing;
        if let Some((v, _)) = self.scoped_pair(a, b, &get) {
            return v.vertical_nm;
        }
        // As [`Rules::spacing_need`]: the rule either part's own scope
        // matches, the larger gap of the two (#1976 review), else the
        // board's.
        let side: Vec<ComponentSpacing> =
            [self.scoped_single(a, &get), self.scoped_single(b, &get)]
                .into_iter()
                .flatten()
                .map(|(v, _)| v)
                .collect();
        if !side.is_empty() {
            return side.iter().filter_map(|v| v.vertical_nm).max();
        }
        self.file.defaults.component_spacing?.vertical_nm
    }

    /// Whether any scoped rule sets a field.
    pub fn scoped_sets(&self, get: impl Fn(&RuleSet) -> bool) -> bool {
        self.order.iter().any(|(_, r)| get(&r.set))
    }

    /// A scoped rule's value, else the class's, else the board's, else
    /// `fallback` from the preset; never under `floor` (ryueda 16.A).
    fn pick_for(
        &self,
        s: &crate::query::Subject,
        get: impl Fn(&RuleSet) -> Option<i64>,
        fallback: i64,
        floor: i64,
    ) -> Resolved {
        let found = self
            .scoped_single(s, &get)
            .or_else(|| {
                self.class_set(s.net)
                    .and_then(|(id, set)| get(set).map(|v| (v, format!("class:{id}"))))
            })
            .or_else(|| get(&self.file.defaults).map(|v| (v, "board".to_owned())));
        match found {
            Some((v, source)) if v >= floor => Resolved { value: v, source },
            // Under the floor: a fault of the file; DRC applies the floor.
            _ => Resolved {
                value: fallback.max(floor),
                source: format!("preset:{}", self.preset.name),
            },
        }
    }

    /// The clearance of an item a subject describes (ryueda 16.A).
    pub fn clearance_for(&self, s: &crate::query::Subject) -> Resolved {
        let p = &self.preset;
        self.pick_for(s, |x| x.clearance_nm, p.clearance_nm, p.clearance_nm)
    }

    /// [`Rules::track_width_min_for`] for any track of `net` on layer `l`.
    fn least_on(&self, net: Option<&str>, l: usize) -> Resolved {
        let mut s = self.subject_net(net);
        s.kind = Some(crate::query::Kind::Track);
        s.layer = self.layer_names.get(l).map(String::as_str);
        self.track_width_min_for(&s)
    }

    /// What refuses a track of `net` `width` wide wherever it runs (ryueda
    /// 16.K, #2385): the least DRC judges it by on layer `l`, where `width`
    /// is under the least on every layer. `None` where a place or a rule
    /// could still allow it: a scoped rule or a `neck` is set, or the board
    /// doesn't make `drc_track_width` an error.
    pub fn too_narrow_for(&self, net: &str, width: i64, l: usize) -> Option<Resolved> {
        if !self.file.scoped.is_empty()
            || self.sets(|s| s.neck.is_some())
            || self.file.severity.contains_key("drc_track_width")
            || (0..self.layer_names.len()).any(|l| self.least_on(Some(net), l).value <= width)
        {
            return None;
        }
        Some(self.least_on(Some(net), l))
    }

    /// The least width of the track `s` describes: the first set of a
    /// scoped rule's, its class's on the layer, its class's, the board's
    /// on the layer, the board's, the preset's (ryueda 16.K, #2385). For a
    /// paired net each level's pair width comes before its plain one, as
    /// [`Rules::pair_on`] draws it: a level's layer pair width, its pair
    /// width, its layer's plain width, its plain width. A width the
    /// impedance solve draws past ([`Rules::track_width_on`],
    /// [`Rules::width_overridden`]) isn't judged. Never under the preset's.
    pub fn track_width_min_for(&self, s: &crate::query::Subject) -> Resolved {
        let floor = self.preset.track_width_min_nm;
        let pair_width = |r: &RuleSet| r.pair.and_then(|p| p.width_nm);
        let l = s
            .layer
            .and_then(|l| self.layer_names.iter().position(|n| n == l));
        let solved = s
            .net
            .zip(l)
            .and_then(|(n, l)| self.solved.get(&(n.to_owned(), l)));
        // Whether the solve's width is what is drawn, and so which of the
        // set widths it passes over.
        let single = matches!(solved, Some(Solved::Single { .. }));
        let pair = matches!(solved, Some(Solved::Pair { width, .. })
            if width.source.starts_with("impedance:"));
        let paired = !pair && s.net.is_some_and(|n| self.pair_of.contains_key(n));
        let scoped = |r: &RuleSet| {
            paired
                .then(|| pair_width(r))
                .flatten()
                .map(|v| (v, " pair.width"))
                .or(r.track_width_nm.map(|v| (v, "")))
        };
        let level = |r: &RuleSet, board: bool| -> Option<(i64, String)> {
            let on = l.and_then(|l| self.on_layer(&r.layers, l));
            let name = s.layer.unwrap_or("");
            if paired {
                if let Some(v) = on.and_then(|o| o.pair).and_then(|p| p.width_nm) {
                    return Some((v, format!(" layers.{name}.pair.width")));
                }
                if let Some(v) = pair_width(r) {
                    return Some((v, " pair.width".to_owned()));
                }
            }
            if !(pair || single && board)
                && let Some(v) = on.and_then(|o| o.track_width_nm)
            {
                return Some((v, format!(" layers.{name}.track_width")));
            }
            r.track_width_nm.map(|v| (v, String::new()))
        };
        let found = self
            .scoped_single(s, &scoped)
            .map(|((v, what), source)| (v, format!("{source}{what}")))
            .or_else(|| {
                let (id, set) = self.class_set(s.net)?;
                level(set, false).map(|(v, what)| (v, format!("class:{id}{what}")))
            })
            .or_else(|| {
                level(&self.file.defaults, true).map(|(v, what)| (v, format!("board{what}")))
            });
        match found {
            Some((value, source)) if value >= floor => Resolved { value, source },
            // Under the floor: a fault of the file; DRC applies the floor.
            _ => Resolved {
                value: floor,
                source: format!("preset:{}", self.preset.name),
            },
        }
    }

    /// An item's edge clearance: the first level (scoped rule, class,
    /// board) whose `edge_clearance_by` sets its kind's entry (ryueda
    /// 16.D), else the plain `edge_clearance_nm`'s answer.
    pub fn edge_clearance_for(&self, s: &crate::query::Subject) -> Resolved {
        if let Some(kind) = s.kind
            && let Some(((value, name), source)) =
                self.level_of(s, |x| x.edge_clearance_by.and_then(|e| e.of(kind)))
        {
            return Resolved {
                value,
                source: format!("{source} edge_clearance_by.{name}"),
            };
        }
        let p = &self.preset;
        self.pick_for(
            s,
            |x| x.edge_clearance_nm,
            p.edge_clearance_nm,
            p.edge_clearance_nm,
        )
    }

    pub fn clearance(&self, net: Option<&str>) -> Resolved {
        let p = &self.preset;
        self.pick(net, |s| s.clearance_nm, p.clearance_nm, p.clearance_nm)
    }

    /// The least width DRC applies to a track of `net`.
    pub fn track_width_min(&self, net: Option<&str>) -> Resolved {
        let p = &self.preset;
        self.pick(
            net,
            |s| s.track_width_nm,
            p.track_width_min_nm,
            p.track_width_min_nm,
        )
    }

    /// The width a track of `net` takes when drawn with none.
    pub fn track_width_default(&self, net: Option<&str>) -> Resolved {
        let p = &self.preset;
        self.pick(
            net,
            |s| s.track_width_nm,
            p.default_track_width_nm,
            p.track_width_min_nm,
        )
    }

    /// The size a via of `net` takes when drawn with none.
    pub fn via_default(&self, net: Option<&str>) -> (ViaRule, String) {
        // A level's styles (ryueda 16.F): its first is the default.
        let style = |s: &RuleSet| {
            s.via_styles
                .as_ref()
                .and_then(|v| v.first())
                .map(|v| ViaRule {
                    drill_nm: v.drill_nm,
                    diameter_nm: v.diameter_nm,
                })
        };
        let either = |s: &RuleSet| style(s).or(s.via);
        let found = self
            .scoped_single(&self.subject_net(net), &either)
            .or_else(|| {
                self.class_set(net)
                    .and_then(|(id, s)| either(s).map(|v| (v, format!("class:{id}"))))
            })
            .or_else(|| either(&self.file.defaults).map(|v| (v, "board".to_owned())));
        found.unwrap_or_else(|| {
            (
                ViaRule {
                    drill_nm: self.preset.default_via_drill_nm,
                    diameter_nm: self.preset.default_via_diameter_nm,
                },
                format!("preset:{}", self.preset.name),
            )
        })
    }

    /// A net's hole clearance rule, if the rules set one (the preset's
    /// per-kind values apply under it).
    pub fn hole_clearance(&self, net: Option<&str>) -> Option<Resolved> {
        let r = self.pick(net, |s| s.hole_clearance_nm, 0, 0);
        (!r.source.starts_with("preset:")).then_some(r)
    }

    /// What an object asks of holes, as [`Rules::hole_clearance`] for a net
    /// alone (ryueda 27.A). A hole of no net asks only what a scoped rule
    /// says of it: the board's value is its neighbour's to ask, whose class
    /// may say less.
    pub fn hole_clearance_for(&self, s: &crate::query::Subject) -> Option<Resolved> {
        if s.net.is_none() {
            return self
                .scoped_single(s, &|x: &RuleSet| x.hole_clearance_nm)
                .map(|(value, source)| Resolved { value, source });
        }
        let r = self.pick_for(s, |x| x.hole_clearance_nm, 0, 0);
        (!r.source.starts_with("preset:")).then_some(r)
    }

    /// The widest hole clearance any level sets.
    pub fn widest_hole_clearance(&self) -> i64 {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .filter_map(|x| x.hole_clearance_nm)
            .max()
            .unwrap_or(0)
    }

    pub fn edge_clearance(&self, net: Option<&str>) -> Resolved {
        let p = &self.preset;
        self.pick(
            net,
            |s| s.edge_clearance_nm,
            p.edge_clearance_nm,
            p.edge_clearance_nm,
        )
    }

    pub fn courtyard_clearance(&self) -> Resolved {
        match self.file.defaults.courtyard_clearance_nm {
            Some(v) if v >= 0 => Resolved {
                value: v,
                source: "board".into(),
            },
            _ => Resolved {
                value: 0,
                source: "ryueda".into(),
            },
        }
    }

    pub fn placement_grid(&self) -> Resolved {
        match self.file.defaults.placement_grid_nm {
            Some(v) if v > 0 => Resolved {
                value: v,
                source: "board".into(),
            },
            _ => Resolved {
                value: PLACEMENT_GRID_NM,
                source: "ryueda".into(),
            },
        }
    }

    /// The clearance two islands need: the largest over both's nets (an
    /// island with no net takes the board's).
    pub fn pair_clearance(&self, a: &[&str], b: &[&str]) -> Resolved {
        let side = |nets: &[&str]| -> Resolved {
            if nets.is_empty() {
                return self.clearance(None);
            }
            nets.iter()
                .map(|n| self.clearance(Some(n)))
                .max_by_key(|r| r.value)
                .unwrap()
        };
        let (x, y) = (side(a), side(b));
        if y.value > x.value { y } else { x }
    }

    /// The largest clearance any pair can need: what the engine is asked.
    pub fn widest_clearance(&self) -> i64 {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .flat_map(|s| {
                s.clearance_nm
                    .into_iter()
                    .chain(s.clearance_by.values().copied())
                    // ryueda 16.C: the engine is asked the widest.
                    .chain(s.plane_clearance_nm)
            })
            .chain(std::iter::once(self.preset.clearance_nm))
            .max()
            .unwrap_or(self.preset.clearance_nm)
            .max(self.preset.clearance_nm)
    }

    /// These rules as [`of`] makes them, less what a check set on them
    /// from its own shapes (rooms, facts, roles): what an edit's shapes
    /// are assembled under while `live::rules_key` holds (ryueda 25.A).
    pub(crate) fn resolved(&self) -> Rules {
        Rules {
            rooms: Default::default(),
            facts: Default::default(),
            roles: Default::default(),
            lint_asks: (false, false),
            lint_mandatory: Vec::new(),
            lint_must: Vec::new(),
            rounded: Default::default(),
            ..self.clone()
        }
    }

    /// The largest value `get` reads of any rule set (the board's, a
    /// class's, a scoped rule's), if any sets one (ryueda 25.A: what a
    /// kept pour's reach is bounded by).
    pub fn widest_of(&self, get: impl Fn(&RuleSet) -> Option<i64>) -> Option<i64> {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .filter_map(get)
            .max()
    }

    /// Whether any clearance is the board's own (else DRC runs exactly as
    /// stage 5's).
    pub fn has_clearance_rules(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| s.clearance_nm.is_some())
    }

    pub fn has_width_rules(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| {
                let pair = |p: Option<PairRule>| p.is_some_and(|p| p.width_nm.is_some());
                s.track_width_nm.is_some()
                    || pair(s.pair)
                    || (s.layers.values()).any(|l| {
                        l.track_width_nm.is_some() || l.pair.is_some_and(|p| p.width_nm.is_some())
                    })
            })
    }

    pub fn has_hole_rules(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| s.hole_clearance_nm.is_some())
    }

    pub fn has_edge_rules(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| s.edge_clearance_nm.is_some())
    }

    /// Whether any level sets `edge_clearance_by` (ryueda 16.D): then
    /// every item's edge clearance is resolved by its kind.
    pub fn has_edge_by(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| s.edge_clearance_by.is_some())
    }

    fn set_json(&self, net: Option<&str>) -> serde_json::Value {
        let (via, via_source) = self.via_default(net);
        let mut v = serde_json::json!({
            "clearance_nm": self.clearance(net),
            "track_width_nm": self.track_width_min(net),
            "track_width_default_nm": self.track_width_default(net),
            "via": {"drill_nm": via.drill_nm, "diameter_nm": via.diameter_nm, "source": via_source},
            "edge_clearance_nm": self.edge_clearance(net),
        });
        if let Some(h) = self.hole_clearance(net) {
            v["hole_clearance_nm"] = serde_json::json!(h);
        }
        // 8.C's fields, only where the set has them.
        let set = match net {
            Some(n) => self.class_set(Some(n)).map(|(_, s)| s),
            None => Some(&self.file.defaults),
        };
        if let Some(s) = set {
            if let Some(x) = s.pair {
                v["pair"] = serde_json::json!(x);
            }
            if let Some(x) = s.length {
                v["length"] = serde_json::json!(x);
            }
            if let Some(x) = s.tune {
                v["tune"] = serde_json::json!(x);
            }
            if !s.layers.is_empty() {
                v["layers"] = serde_json::json!(s.layers);
            }
            if let Some(x) = s.impedance_tolerance_ppm {
                v["impedance_tolerance_ppm"] = serde_json::json!(x);
            }
            if let Some(x) = s.fanout {
                v["fanout"] = serde_json::json!(x);
            }
        }
        v
    }

    /// The resolved rules: board-wide, per class, and each net's class.
    pub fn to_json(&self) -> serde_json::Value {
        let mut board = self.set_json(None);
        board["courtyard_clearance_nm"] = serde_json::json!(self.courtyard_clearance());
        board["placement_grid_nm"] = serde_json::json!(self.placement_grid());
        if let Some(p) = self.file.defaults.pour {
            board["pour"] = serde_json::json!(p);
        }
        let classes: serde_json::Map<String, serde_json::Value> = self
            .file
            .classes
            .keys()
            .map(|id| {
                // Any net of the class resolves as the class.
                let net = self
                    .class_of
                    .iter()
                    .find(|(_, c)| *c == id)
                    .map(|(n, _)| n.as_str());
                (
                    id.to_string(),
                    match net {
                        Some(n) => self.set_json(Some(n)),
                        None => serde_json::json!({"nets": 0}),
                    },
                )
            })
            .collect();
        let mut v = serde_json::json!({
            "preset": self.preset.name,
            "board": board,
            "classes": classes,
            "nets": self.class_of,
        });
        // 16.A's scoped rules, highest first, only when there are any.
        if !self.order.is_empty() {
            v["scoped"] = serde_json::json!(
                self.order
                    .iter()
                    .map(|(id, r)| serde_json::json!({"id": id, "priority": r.priority, "pair": r.scope2.is_some()}))
                    .collect::<Vec<_>>()
            );
        }
        // 8.C's, only when there are any, so no earlier answer moves.
        if !self.pair_of.is_empty() {
            v["pairs"] = serde_json::json!(
                self.pair_of
                    .iter()
                    .map(|(n, (q, pol))| (
                        n.clone(),
                        serde_json::json!({"with": q, "polarity": pol})
                    ))
                    .collect::<serde_json::Map<String, serde_json::Value>>()
            );
        }
        if !self.target_of.is_empty() {
            v["targets_mohm"] = serde_json::json!(self.target_of);
            let mut solved = serde_json::Map::new();
            for ((net, l), x) in &self.solved {
                let name = super::file::CopperLayer::at(*l, self.copper).short();
                let x = x.to_json();
                solved
                    .entry(net.clone())
                    .or_insert_with(|| serde_json::json!({}))[name] = x;
            }
            v["solved"] = serde_json::Value::Object(solved);
        }
        v
    }
}

/// The spacing kinds (ryueda 16.A), as `clearance_by` and `same_net`
/// name them.
pub const SPACING_KINDS: [&str; 6] = ["graphic", "pour", "smd_pad", "th_pad", "track", "via"];

/// A pair of kinds' key, the lesser first (`smd_pad/via`), when both
/// are spacing kinds.
pub fn kinds_key(a: Option<crate::query::Kind>, b: Option<crate::query::Kind>) -> Option<String> {
    use crate::query::Kind;
    // ryueda 16.C: a plane is a pour to the matrix.
    let pour = |k: Kind| if k == Kind::Plane { Kind::Pour } else { k };
    let (a, b) = (pour(a?).as_str(), pour(b?).as_str());
    if !SPACING_KINDS.contains(&a) || !SPACING_KINDS.contains(&b) {
        return None;
    }
    Some(if a <= b {
        format!("{a}/{b}")
    } else {
        format!("{b}/{a}")
    })
}

impl Rules {
    /// Whether DRC judges pairs by subject: scoped rules or a matrix
    /// (ryueda 16.A); without them, as before.
    pub fn by_subject(&self) -> bool {
        !self.order.is_empty()
            || std::iter::once(&self.file.defaults)
                .chain(self.file.classes.values())
                .any(|s| !s.clearance_by.is_empty())
    }

    /// The highest-priority pair rule matching `a` and `b` either way
    /// round that sets the field.
    fn scoped_pair<T>(
        &self,
        a: &crate::query::Subject,
        b: &crate::query::Subject,
        get: &impl Fn(&RuleSet) -> Option<T>,
    ) -> Option<(T, String)> {
        self.order.iter().find_map(|(id, r)| {
            let s2 = r.scope2.as_ref()?;
            let hit =
                (r.scope.matches(a) && s2.matches(b)) || (r.scope.matches(b) && s2.matches(a));
            hit.then(|| get(&r.set))
                .flatten()
                .map(|v| (v, format!("rule:{id}")))
        })
    }

    /// What two different nets' items need of each other (ryueda 16.A):
    /// a pair rule's value exactly (its matrix entry for the pair's kinds
    /// first, else its clearance), never under the preset; else the
    /// larger of each side's clearance and matrix entry.
    pub fn pair_need(&self, a: &crate::query::Subject, b: &crate::query::Subject) -> Resolved {
        self.pair_need_kind(a, b).0
    }

    /// [`Rules::pair_need`] and the kind of rule it came from (ryueda
    /// 16.C): `plane_clearance` where a whole pour and another net's pad
    /// or via need more than the clearance, else `clearance`.
    pub fn pair_need_kind(
        &self,
        a: &crate::query::Subject,
        b: &crate::query::Subject,
    ) -> (Resolved, &'static str) {
        use crate::query::Kind;
        let need = self.clearance_need(a, b);
        let item =
            |k: Option<Kind>| matches!(k, Some(Kind::Via | Kind::SmdPad | Kind::ThPad | Kind::Pad));
        let pair = match (a.kind, b.kind) {
            (Some(Kind::Plane), k) if item(k) => Some((a, b)),
            (k, Some(Kind::Plane)) if item(k) => Some((b, a)),
            _ => None,
        };
        if let Some((plane, it)) = pair
            && let Some(pc) = self.plane_clearance_of(plane, it)
            && pc.value > need.value
        {
            return (pc, "plane_clearance");
        }
        (need, "clearance")
    }

    /// A whole pour's plane clearance against another net's pad or via
    /// (ryueda 16.C): the larger of the plane's level and the item's
    /// (scoped rule, class, board); `None` where none sets one.
    pub fn plane_clearance_of(
        &self,
        plane: &crate::query::Subject,
        item: &crate::query::Subject,
    ) -> Option<Resolved> {
        let get = |s: &RuleSet| s.plane_clearance_nm;
        let pair = self
            .scoped_pair(plane, item, &get)
            .map(|(value, source)| Resolved { value, source });
        if pair.is_some() {
            return pair;
        }
        let x = self
            .level_of(plane, get)
            .map(|(value, source)| Resolved { value, source });
        let y = self
            .level_of(item, get)
            .map(|(value, source)| Resolved { value, source });
        match (x, y) {
            (Some(x), Some(y)) => Some(if y.value > x.value { y } else { x }),
            (x, y) => x.or(y),
        }
    }

    /// A pour's least neck (ryueda 16.C): its level's (scoped rule,
    /// class, board), or `None` when nothing sets one or it is 0 (off).
    pub fn plane_neck_min_of(&self, pour: &crate::query::Subject) -> Option<Resolved> {
        self.level_of(pour, |s| s.plane_neck_min_nm)
            .filter(|(v, _)| *v > 0)
            .map(|(value, source)| Resolved { value, source })
    }

    /// A split's severity for a track (ryueda 16.C): the level
    /// that sets `return_path` (scoped rule, class, board) with its
    /// source; else an error on a net with an impedance target and a
    /// warning otherwise, from ryueda. `None` is off.
    pub fn return_path_of(
        &self,
        s: &crate::query::Subject,
    ) -> Option<(crate::fault::Severity, String)> {
        let (rp, source) = self.level_of(s, |x| x.return_path).unwrap_or_else(|| {
            let rp = if s.net.is_some_and(|n| self.target_of.contains_key(n)) {
                ReturnPath::Error
            } else {
                ReturnPath::Warning
            };
            (rp, "ryueda".to_owned())
        });
        match rp {
            ReturnPath::Error => Some((crate::fault::Severity::Error, source)),
            ReturnPath::Warning => Some((crate::fault::Severity::Warning, source)),
            ReturnPath::Off => None,
        }
    }

    /// How far from a split's crossing a stitching capacitor answers it,
    /// for a track (ryueda 16.C, Q2102): the level that sets it,
    /// as for `return_path` (scoped rule, class, board), else 2 mm.
    pub fn return_stitch_max_of(&self, s: &crate::query::Subject) -> i64 {
        self.level_of(s, |x| x.return_stitch_max_nm)
            .map_or(2_000_000, |x| x.0)
    }

    /// The widest `return_stitch_max` a scoped rule sets; 0 for none.
    pub fn scoped_return_stitch_max(&self) -> i64 {
        self.order
            .iter()
            .filter_map(|(_, r)| r.set.return_stitch_max_nm)
            .max()
            .unwrap_or(0)
    }

    /// The least angle copper of one net may meet at (ryueda 16.D): the
    /// level's, else 90° from ryueda.
    pub fn acute_angle_min_of(&self, s: &crate::query::Subject) -> Resolved {
        self.level_of(s, |x| x.acute_angle_min_mdeg).map_or(
            Resolved {
                value: 90_000,
                source: "ryueda".into(),
            },
            |(value, source)| Resolved { value, source },
        )
    }

    /// The least width of a net's merged copper (ryueda 16.D, Q2184): the
    /// level's, else the preset's least track width. 0 is off.
    pub fn copper_sliver_min_of(&self, s: &crate::query::Subject) -> Resolved {
        self.level_of(s, |x| x.copper_sliver_min_nm).map_or(
            Resolved {
                value: self.preset.track_width_min_nm,
                source: format!("preset:{}", self.preset.name),
            },
            |(value, source)| Resolved { value, source },
        )
    }

    /// The largest least [`Rules::copper_sliver_min_of`] can give any
    /// subject: the preset's, the board's, every class's and every scoped
    /// rule's. Copper at least this wide (less the slack) is never a
    /// sliver, whatever its net or layer (ryueda 16.D's bars).
    pub fn copper_sliver_min_max(&self) -> i64 {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .filter_map(|x| x.copper_sliver_min_nm)
            .fold(self.preset.track_width_min_nm, i64::max)
    }

    /// A track's least straight run out of an SMD pad (ryueda 16.D,
    /// Q2185): the level's, else 0.2 mm from ryueda; `None` is off (0).
    pub fn smd_to_corner_of(&self, s: &crate::query::Subject) -> Option<Resolved> {
        let (value, source) = self
            .level_of(s, |x| x.smd_to_corner_nm)
            .unwrap_or((SMD_TO_CORNER_NM, "ryueda".into()));
        (value > 0).then_some(Resolved { value, source })
    }

    /// A track's largest share of its SMD pad's narrower side, in ppm
    /// (ryueda 16.D): the level's, else 100 % from ryueda.
    pub fn smd_neck_of(&self, s: &crate::query::Subject) -> Option<Resolved> {
        let (value, source) = self
            .level_of(s, |x| x.smd_neck.map(|n| n.width_max_ppm))
            .unwrap_or((1_000_000, "ryueda".into()));
        Some(Resolved { value, source })
    }

    /// Where a track may enter an SMD pad (ryueda 16.D, Q2186): the
    /// level's, else [`SmdEntry::DEFAULT`] from ryueda.
    pub fn smd_entry_of(&self, s: &crate::query::Subject) -> Option<(SmdEntry, String)> {
        Some(
            self.level_of(s, |x| x.smd_entry)
                .unwrap_or((SmdEntry::DEFAULT, "ryueda".into())),
        )
    }

    /// How far along its copper an SMD pad may lie from a via into its
    /// net's plane (ryueda 16.D, Q2187): the level's, else 2 mm from
    /// ryueda for a capacitor's pad only; `None` is off (0).
    pub fn smd_to_plane_of(&self, s: &crate::query::Subject) -> Option<Resolved> {
        let (value, source) = self.level_of(s, |x| x.smd_to_plane_max_nm).or_else(|| {
            (s.category == Some("capacitor")).then(|| (2_000_000, "ryueda".to_owned()))
        })?;
        (value > 0).then_some(Resolved { value, source })
    }

    /// The layer spans a via may take (ryueda 16.D): the level's; `None`
    /// is any.
    pub fn layer_pairs_of(&self, s: &crate::query::Subject) -> Option<(Vec<[String; 2]>, String)> {
        self.level_of(s, |x| x.layer_pairs.clone())
    }

    /// The layers a subject's tracks may run on (ryueda 16.F): the
    /// level's; `None` is any.
    pub fn layers_allowed_of(&self, s: &crate::query::Subject) -> Option<(Vec<String>, String)> {
        self.level_of(s, |x| x.layers_allowed.clone())
    }

    /// `s`'s net's topology (ryueda 16.F), and the level's source.
    pub fn topology_of(
        &self,
        s: &crate::query::Subject,
    ) -> Option<(super::topology::TopologyRule, String)> {
        self.level_of(s, |x| x.topology.clone())
    }

    /// `s`'s net's longest stub off its chain (ryueda 16.F), and the
    /// level's source.
    pub fn stub_max_of(&self, s: &crate::query::Subject) -> Option<(i64, String)> {
        self.level_of(s, |x| x.stub_max_nm)
    }

    /// The parallel rule two nets are held to (ryueda 16.F): a pair
    /// rule naming both first, else either net's level (the first's
    /// first), and its source.
    pub fn parallel_of(&self, a: &str, b: &str) -> Option<(Vec<ParallelRule>, String)> {
        let (sa, sb) = (self.subject_net(Some(a)), self.subject_net(Some(b)));
        let get = |x: &RuleSet| x.parallel.clone();
        self.scoped_pair(&sa, &sb, &get)
            .or_else(|| self.level_of(&sa, get))
            .or_else(|| self.level_of(&sb, get))
    }

    /// The least of a distance between two nets' copper ([`Apart`]): a pair
    /// rule naming both first, else either's level (the first's first),
    /// and its source.
    pub fn apart_of(
        &self,
        w: Apart,
        a: &crate::query::Subject,
        b: &crate::query::Subject,
    ) -> Option<(i64, String)> {
        let get = |x: &RuleSet| w.of(x);
        self.scoped_pair(a, b, &get)
            .or_else(|| self.level_of(a, get))
            .or_else(|| self.level_of(b, get))
    }

    /// The scopes of the rules that set such a distance, `scope2` too.
    fn apart_scopes(&self, w: Apart) -> impl Iterator<Item = &crate::query::Query> {
        self.order
            .iter()
            .filter(move |(_, r)| w.of(&r.set).is_some())
            .flat_map(|(_, r)| std::iter::once(&r.scope).chain(r.scope2.as_ref()))
    }

    /// Whether such a distance rule asks more of copper than its net: its
    /// kind, its layer, its part or its room (ryueda 27.A). Then one net's
    /// copper may be under several.
    pub fn apart_by_object(&self, w: Apart) -> bool {
        self.apart_scopes(w).any(|q| !q.of_nets())
    }

    /// Which of those scopes hold an object: copper of a net that answers
    /// alike is held alike.
    pub fn apart_answers(&self, w: Apart, s: &crate::query::Subject) -> Vec<bool> {
        self.apart_scopes(w).map(|q| q.matches(s)).collect()
    }

    /// Whether any such distance can bind copper to another net's (ryueda 16.F):
    /// its level sets one, or a pair rule setting one has a side matching
    /// it. [`Rules::apart_of`] gives nothing for two neither of which
    /// this holds for, so DRC needn't merge their copper.
    pub fn apart_reaches(&self, w: Apart, s: &crate::query::Subject) -> bool {
        self.level_of(s, |x| w.of(x)).is_some()
            || self.order.iter().any(|(_, r)| {
                w.of(&r.set).is_some()
                    && r.scope2
                        .as_ref()
                        .is_some_and(|s2| r.scope.matches(s) || s2.matches(s))
            })
    }

    /// Whether such a distance could bind copper of these kinds on a layer,
    /// whatever its nets, parts and rooms: a query nothing else is known
    /// for answers `false` only where it is for every such object.
    pub fn apart_possible(
        &self,
        w: Apart,
        kinds: &BTreeSet<crate::query::Kind>,
        layer: &str,
    ) -> bool {
        use crate::query::{Kind, Query, Subject};
        let may = |q: &Query| {
            kinds.iter().any(|&k| {
                // A drill's styles are its via's: not judged by its kind.
                k == Kind::Hole
                    || q.eval(&Subject {
                        kind: Some(k),
                        layer: Some(layer),
                        ..Subject::default()
                    }) != Some(false)
            })
        };
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .any(|s| w.of(s).is_some())
            || (self.order.iter())
                .filter(|(_, r)| w.of(&r.set).is_some())
                .any(|(_, r)| may(&r.scope) && r.scope2.as_ref().is_none_or(may))
    }

    /// What of an object binds it to such a distance (ryueda 27.A).
    pub fn apart_sides(&self, w: Apart, s: &crate::query::Subject) -> ApartSides {
        let (first, second) = self
            .order
            .iter()
            .filter(|(_, r)| w.of(&r.set).is_some())
            .filter_map(|(_, r)| Some((r.scope.matches(s), r.scope2.as_ref()?.matches(s))))
            .unzip();
        ApartSides {
            level: self.level_of(s, |x| w.of(x)).is_some(),
            first,
            second,
        }
    }

    /// The longest any rule asks (ryueda 16.F).
    pub fn widest_apart(&self, w: Apart) -> Option<i64> {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .filter_map(|s| w.of(s))
            .max()
    }

    /// The longest stub `s`'s vias may leave (ryueda 16.F), and its
    /// source.
    pub fn via_stub_max_of(&self, s: &crate::query::Subject) -> Option<(i64, String)> {
        self.level_of(s, |x| x.via_stub_max_nm)
    }

    /// The widest gap any parallel rule judges (ryueda 16.F).
    pub fn widest_parallel_gap(&self) -> Option<i64> {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .flat_map(|s| s.parallel.iter().flatten().map(|p| p.gap_nm))
            .max()
    }

    /// The most `s`'s net may run on the outer layers (ryueda 16.F),
    /// and the level's source.
    pub fn exposed_max_of(&self, s: &crate::query::Subject) -> Option<(i64, String)> {
        self.level_of(s, |x| x.exposed_max_nm)
    }

    /// How `s`'s tracks turn (ryueda 16.F), and the level's source.
    pub fn corners_of(&self, s: &crate::query::Subject) -> Option<(CornerRule, String)> {
        self.level_of(s, |x| x.corners)
    }

    /// The most vias `s`'s net may hold (ryueda 16.F), and its source.
    pub fn vias_max_of(&self, s: &crate::query::Subject) -> Option<(u32, String)> {
        self.level_of(s, |x| x.vias_max)
    }

    /// The via styles `s` may use (ryueda 16.F), and the level's source.
    pub fn via_styles_of(&self, s: &crate::query::Subject) -> Option<(Vec<ViaStyle>, String)> {
        self.level_of(s, |x| x.via_styles.clone())
    }

    /// The copper layers (of `n`) `s` may be routed on, by index, with
    /// the level's names and its source; `None` when no level limits it.
    pub fn layer_mask_of(
        &self,
        s: &crate::query::Subject,
        n: usize,
    ) -> Option<(Vec<bool>, Vec<String>, String)> {
        let (names, source) = self.layers_allowed_of(s)?;
        let mut mask = vec![false; n];
        for l in &names {
            if let Some(i) = super::file::CopperLayer::parse_short(l, n).and_then(|c| c.index(n)) {
                mask[i] = true;
            }
        }
        Some((mask, names, source))
    }

    /// How narrow a track may neck down (ryueda 16.D): the level's only,
    /// for the router (16.F).
    pub fn neck_of(&self, s: &crate::query::Subject) -> Option<(NeckRule, String)> {
        self.level_of(s, |x| x.neck)
    }

    /// Whether any level (the board's, a class's or a scoped rule's)
    /// sets what `f` asks (ryueda 16.F): a rule kind off until set returns
    /// at once when none does.
    pub fn sets(&self, f: impl Fn(&RuleSet) -> bool) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(f)
    }

    /// The level that names `s` a test point by its `testpoint_pads`
    /// query (ryueda 16.G): the scoped rules matching `s`, highest first,
    /// then its net's class, then the board's; `None` when none does. A
    /// probe reaches only the outer layers, so those are the layers it is
    /// on here, and a via is on one only for a rule that names vias
    /// ([`crate::query::Query::eval_probed`], ryueda 27.A).
    pub fn testpoint_by_rule(&self, s: &crate::query::Subject) -> Option<String> {
        let outer: Vec<String> = (s.layers.into_iter().flatten())
            .filter(|l| matches!(l.as_str(), "top" | "bottom"))
            .cloned()
            .collect();
        let s = &crate::query::Subject {
            layers: s.layers.map(|_| &outer[..]),
            ..*s
        };
        let names = |q: &crate::query::Query, asked| q.eval_probed(s, asked) == Some(true);
        for (id, r) in &self.order {
            if r.scope2.is_none()
                && let Some(q) = &r.set.testpoint_pads
                && names(&r.scope, q.names_vias())
                && names(q, r.scope.names_vias())
            {
                return Some(format!("rule:{id}"));
            }
        }
        let by = |set: &RuleSet| (set.testpoint_pads.as_ref()).is_some_and(|q| names(q, false));
        if let Some((id, set)) = self.class_set(s.net)
            && by(set)
        {
            return Some(format!("class:{id}"));
        }
        by(&self.file.defaults).then(|| "board".to_owned())
    }

    /// A pad's subject (ryueda 16.G): its net, kind (`smd_pad` or
    /// `th_pad`), layers, part facts and rooms.
    pub fn subject_pad<'a>(&'a self, pd: &'a super::shapes::PadInfo) -> crate::query::Subject<'a> {
        let (kind, on) = if pd.top && pd.bottom {
            (crate::query::Kind::ThPad, On::Span(&self.layer_names))
        } else {
            let side = if pd.top { "top" } else { "bottom" };
            (crate::query::Kind::SmdPad, On::One(side))
        };
        self.subject_object(
            pd.net.as_deref(),
            kind,
            on,
            Some(&pd.occurrence),
            &pd.reference,
        )
    }

    /// Why a pad is a test point (ryueda 16.G): its footprint's flag
    /// (`footprint`), its own property (`pad`), its part's category
    /// (`category`), or a level's `testpoint_pads`; `None` when it isn't.
    pub fn testpoint_of_pad(&self, pd: &super::shapes::PadInfo) -> Option<String> {
        if pd.hole.is_some() {
            return None;
        }
        if let Some(by) = pd.testpoint {
            return Some(by.to_owned());
        }
        let s = self.subject_pad(pd);
        if s.category == Some("test_point") {
            return Some("category".to_owned());
        }
        if !self.sets(|x| x.testpoint_pads.is_some()) {
            return None;
        }
        self.testpoint_by_rule(&s)
    }

    /// Why a via is a test point (ryueda 16.G): a level's `testpoint_pads`
    /// naming it; `None` when none does. `reference` is `<board>:via/<id>`.
    pub fn testpoint_of_via(&self, v: &super::shapes::ViaInfo, reference: &str) -> Option<String> {
        if !self.sets(|x| x.testpoint_pads.is_some()) {
            return None;
        }
        self.testpoint_by_rule(&self.subject_via(v, reference))
    }

    /// The testpoint style `s` is held to (ryueda 16.G), and the level's
    /// source.
    pub fn testpoint_of(&self, s: &crate::query::Subject) -> Option<(TestpointRule, String)> {
        self.level_of(s, |x| x.testpoint.clone())
    }

    /// What `s`'s net's test points must be (ryueda 16.G), and the level.
    pub fn testpoint_required_of(
        &self,
        s: &crate::query::Subject,
    ) -> Option<(TestpointRequired, String)> {
        self.level_of(s, |x| x.testpoint_required)
    }

    /// The most test points `s`'s net may hold (ryueda 16.G), and the level.
    pub fn testpoint_max_of(&self, s: &crate::query::Subject) -> Option<(u32, String)> {
        self.level_of(s, |x| x.testpoint_max)
    }

    /// Whether any level sets a least neck (ryueda 16.C).
    pub fn has_necks(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| s.plane_neck_min_nm.is_some_and(|v| v > 0))
    }

    /// Whether the rules say anything of connections or plane clearance
    /// (ryueda 16.C): then the fill and DRC resolve by subject.
    pub fn has_planes(&self) -> bool {
        has_planes(&self.file)
    }

    fn clearance_need(&self, a: &crate::query::Subject, b: &crate::query::Subject) -> Resolved {
        let floor = self.preset.clearance_nm;
        let key = kinds_key(a.kind, b.kind);
        let by = |s: &RuleSet| key.as_ref().and_then(|k| s.clearance_by.get(k).copied());
        if let Some((v, source)) = self.scoped_pair(a, b, &|s| by(s).or(s.clearance_nm)) {
            return Resolved {
                value: v.max(floor),
                source,
            };
        }
        let side = |s: &crate::query::Subject| -> Resolved {
            let c = self.clearance_for(s);
            match self.pick_for(s, by, 0, 0) {
                m if !m.source.starts_with("preset:") && m.value > c.value => m,
                _ => c,
            }
        };
        let (x, y) = (side(a), side(b));
        if y.value > x.value { y } else { x }
    }

    /// What two items of one net need of each other (ryueda 16.A): a pair
    /// rule's, else the larger of each side's, else ryueda's default for a
    /// via and an SMD pad (the preset's mask expansion and bridge); `None`
    /// where nothing asks.
    pub fn same_net_need(
        &self,
        a: &crate::query::Subject,
        b: &crate::query::Subject,
    ) -> Option<Resolved> {
        let key = kinds_key(a.kind, b.kind).filter(|k| SAME_NET_KEYS.contains(&k.as_str()))?;
        let get = |s: &RuleSet| s.same_net.get(&key).copied();
        if let Some((v, source)) = self.scoped_pair(a, b, &get) {
            return Some(Resolved { value: v, source });
        }
        let side = |s: &crate::query::Subject| {
            let r = self.pick_for(s, get, 0, 0);
            (!r.source.starts_with("preset:")).then_some(r)
        };
        match (side(a), side(b)) {
            (Some(x), Some(y)) => Some(if y.value > x.value { y } else { x }),
            (Some(x), None) | (None, Some(x)) => Some(x),
            (None, None) if key == "smd_pad/via" => Some(Resolved {
                value: self.preset.mask_expansion_nm.max(0) + self.preset.mask_bridge_nm,
                source: format!("preset:{}", self.preset.name),
            })
            .filter(|r| r.value > 0),
            (None, None) => None,
        }
    }

    /// The value of the highest rule level that sets a field: a scoped
    /// rule's, the class's, else the board's (ryueda 16.B).
    fn level_of<T>(
        &self,
        s: &crate::query::Subject,
        get: impl Fn(&RuleSet) -> Option<T>,
    ) -> Option<(T, String)> {
        self.scoped_single(s, &get)
            .or_else(|| {
                self.class_set(s.net)
                    .and_then(|(id, set)| get(set).map(|v| (v, format!("class:{id}"))))
            })
            .or_else(|| get(&self.file.defaults).map(|v| (v, "board".to_owned())))
    }

    /// Silk's least distance to an opening: the rules', else the preset's
    /// (none: 0, touching only) (ryueda 16.B).
    pub fn silk_to_mask_of(&self, owner: &crate::query::Subject) -> Resolved {
        let p = self.preset.silk_to_mask_nm.unwrap_or(0);
        self.pick_for(owner, |s| s.silk_to_mask_nm, p, 0)
    }

    pub fn silk_to_via_of(&self, owner: &crate::query::Subject) -> Resolved {
        self.pick_for(owner, |s| s.silk_to_via_nm, 0, 0)
    }

    pub fn silk_to_silk_of(&self, owner: &crate::query::Subject) -> Resolved {
        self.pick_for(owner, |s| s.silk_to_silk_nm, 0, 0)
    }

    pub fn silk_to_edge_of(&self, owner: &crate::query::Subject) -> Resolved {
        // An `edge_clearance_by.silk` entry, where a level sets one (ryueda
        // 16.D), else the silk rule's.
        if let Some(((value, name), source)) = self.level_of(owner, |x| {
            x.edge_clearance_by
                .and_then(|e| e.of(crate::query::Kind::Silk))
        }) {
            return Resolved {
                value,
                source: format!("{source} edge_clearance_by.{name}"),
            };
        }
        self.pick_for(owner, |s| s.silk_to_edge_nm, 0, 0)
    }

    /// A designator's least height and stroke, each from the highest
    /// level that sets it, else the preset's (none: not judged).
    pub fn silk_text_of(
        &self,
        owner: &crate::query::Subject,
    ) -> (Option<Resolved>, Option<Resolved>) {
        let p = &self.preset;
        let preset = |v: Option<i64>| {
            v.map(|value| Resolved {
                value,
                source: format!("preset:{}", p.name),
            })
        };
        let h = self
            .level_of(owner, |s| s.silk_text.and_then(|t| t.height_min_nm))
            .map(|(value, source)| Resolved { value, source })
            .or_else(|| preset(p.silk_text_height_min_nm));
        let w = self
            .level_of(owner, |s| s.silk_text.and_then(|t| t.stroke_min_nm))
            .map(|(value, source)| Resolved { value, source })
            .or_else(|| preset(p.silk_stroke_min_nm));
        (h, w)
    }

    /// The rotations a designator may read at, and what said so.
    pub fn orientation_of(&self, owner: &crate::query::Subject) -> (Orientation, String) {
        self.level_of(owner, |s| s.designator_orientation)
            .unwrap_or((Orientation::Two, "ryueda".to_owned()))
    }

    /// The widest silk distance any rule asks: the index's reach.
    pub fn widest_silk(&self) -> i64 {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .flat_map(|s| {
                [
                    s.silk_to_mask_nm,
                    s.silk_to_via_nm,
                    s.silk_to_silk_nm,
                    s.silk_to_edge_nm,
                ]
            })
            .flatten()
            .chain(self.preset.silk_to_mask_nm)
            .max()
            .unwrap_or(0)
    }

    /// A pad's mask expansion from the rules alone; `None` when no level
    /// sets one (then the pad's, its footprint's or the preset's rules).
    pub fn mask_expansion_of(&self, pad: &crate::query::Subject) -> Option<Resolved> {
        self.level_of(pad, |s| s.mask.and_then(|m| m.expansion_nm))
            .map(|(value, source)| Resolved { value, source })
    }

    /// Whether the rules take a pad's mask opening away.
    pub fn mask_none_of(&self, pad: &crate::query::Subject) -> bool {
        self.level_of(pad, |s| s.mask.and_then(|m| m.none))
            .is_some_and(|(v, _)| v)
    }

    pub fn paste_margin_of(&self, pad: &crate::query::Subject) -> Option<Resolved> {
        self.level_of(pad, |s| s.paste.and_then(|m| m.margin_nm))
            .map(|(value, source)| Resolved { value, source })
    }

    pub fn paste_ratio_of(&self, pad: &crate::query::Subject) -> Option<Resolved> {
        self.level_of(pad, |s| s.paste.and_then(|m| m.ratio_ppm))
            .map(|(value, source)| Resolved { value, source })
    }

    pub fn paste_none_of(&self, pad: &crate::query::Subject) -> bool {
        self.level_of(pad, |s| s.paste.and_then(|m| m.none))
            .is_some_and(|(v, _)| v)
    }

    /// How `item` (a pad or via of the pour's net, on its layer) meets the
    /// pour `this`, whose subject is `pour` (ryueda 16.C), field by field:
    /// the item's own (`zone`; `thermal`, its gap and spoke), a pair rule
    /// on the two, a rule on the item, a rule on the pour, the pour's
    /// file, the net's class, the board, ryueda. With nothing said: a pad
    /// thermal, a via solid, four spokes tried and two wanted, 7.D's gap
    /// and spoke.
    pub fn connect_of(
        &self,
        item: &crate::query::Subject,
        pour: &crate::query::Subject,
        this: &super::pour::Pour,
        zone: Option<crate::footprint::ZoneConnect>,
        thermal: Option<(i64, i64)>,
    ) -> ConnectOf {
        use super::pour::Connect;
        use crate::footprint::ZoneConnect;
        use crate::query::Kind;
        let via = item.kind == Some(Kind::Via);
        let through = item.kind == Some(Kind::ThPad);
        // Scoped: the pair rule, then the item's, then the pour's.
        fn scoped<T>(
            r: &Rules,
            item: &crate::query::Subject,
            pour: &crate::query::Subject,
            get: impl Fn(&ConnectRule) -> Option<T>,
        ) -> Option<(T, String)> {
            let g = |s: &RuleSet| s.connect.as_ref().and_then(&get);
            r.scoped_pair(item, pour, &g)
                .or_else(|| r.scoped_single(item, &g))
                .or_else(|| r.scoped_single(pour, &g))
        }
        // The class's `connect`, then the board's.
        let below = |get: &dyn Fn(&ConnectRule) -> Option<i64>| -> Option<(i64, String)> {
            self.class_set(item.net)
                .and_then(|(id, s)| {
                    s.connect
                        .as_ref()
                        .and_then(get)
                        .map(|v| (v, format!("class:{id}")))
                })
                .or_else(|| {
                    self.file
                        .defaults
                        .connect
                        .as_ref()
                        .and_then(get)
                        .map(|v| (v, "board".to_owned()))
                })
        };
        let code = |c: Connect| match c {
            Connect::Thermal => 0,
            Connect::Solid => 1,
            Connect::None => 2,
        };
        let of_code = |v: i64| match v {
            1 => Connect::Solid,
            2 => Connect::None,
            _ => Connect::Thermal,
        };
        let own = match zone {
            Some(ZoneConnect::Solid) => Some(Connect::Solid),
            Some(ZoneConnect::ThermalThrough) if !through => Some(Connect::Solid),
            Some(ZoneConnect::None) => Some(Connect::None),
            Some(_) => Some(Connect::Thermal),
            None => None,
        };
        // A pour file's `thermal` is its default and says nothing.
        let file = (this.connect != Connect::Thermal).then_some(this.connect);
        let (style, style_source) = own
            .map(|c| (c, "pad".to_owned()))
            .or_else(|| scoped(self, item, pour, |c| c.style))
            .or_else(|| file.map(|c| (c, "pour".to_owned())))
            .or_else(|| below(&|c| c.style.map(code)).map(|(v, s)| (of_code(v), s)))
            .unwrap_or_else(|| {
                let c = if via {
                    Connect::Solid
                } else {
                    Connect::Thermal
                };
                (c, "ryueda".to_owned())
            });
        let stated = scoped(self, item, pour, |c| c.spokes)
            .or_else(|| this.spokes.map(|n| (n, "pour".to_owned())))
            .or_else(|| below(&|c| c.spokes.map(i64::from)).map(|(v, s)| (v as u8, s)));
        let (spokes, wanted, spokes_source) = match stated {
            Some((n, s)) => (n, n, s),
            None => (4, super::pour::WANTED_SPOKES, "ryueda".to_owned()),
        };
        let angle = scoped(self, item, pour, |c| c.angle)
            .map(|x| x.0)
            .or(this.spoke_angle)
            .or_else(|| below(&|c| c.angle.map(i64::from)).map(|x| x.0 as u16))
            .unwrap_or(0);
        // Gap and spoke: the pad's own as given (as the fill takes them
        // today), else a scoped rule's, the class's or board's `connect`,
        // then 7.D's chain ([`Rules::pour`]), floored as it floors them.
        let ((gap_nm, gap_raised), (spoke_nm, spoke_raised)) = match thermal {
            Some((gap, spoke)) => ((gap, None), (spoke, None)),
            None => {
                let r = self.pour(this);
                let own = |x: Option<(i64, String)>, below: Resolved| {
                    x.map_or(below, |(value, source)| Resolved { value, source })
                };
                let [gap, spoke] = self.thermal_asked(this, item.net);
                (
                    at_least(
                        own(scoped(self, item, pour, |c| c.gap_nm), gap),
                        &r.clearance,
                        self.clearance(Some(&this.net)).value,
                    ),
                    at_least(
                        own(scoped(self, item, pour, |c| c.spoke_nm), spoke),
                        &r.min_width,
                        self.track_width_min(Some(&this.net)).value,
                    ),
                )
            }
        };
        ConnectOf {
            style,
            spokes,
            wanted,
            spoke_nm,
            gap_nm,
            angle,
            style_source,
            spokes_source,
            gap_raised,
            spoke_raised,
        }
    }

    /// The thermal gap and spoke asked of the pour `this` for copper of
    /// `net`, before the pour's clearance and least width raise them: its
    /// file's, then the class's `connect` and its `pour.thermal_*`, then
    /// the board's two in the same order, then ryueda's.
    fn thermal_asked(&self, this: &super::pour::Pour, net: Option<&str>) -> [Resolved; 2] {
        let asked = |file: Option<i64>,
                     get: &dyn Fn(&ConnectRule) -> Option<i64>,
                     thermal: &dyn Fn(&PourRule) -> Option<i64>| {
            let of = |s: &RuleSet| {
                s.connect
                    .as_ref()
                    .and_then(get)
                    .or_else(|| s.pour.as_ref().and_then(thermal))
            };
            let (value, source) = file
                .map(|v| (v, "pour".to_owned()))
                .or_else(|| {
                    self.class_set(net)
                        .and_then(|(id, s)| of(s).map(|v| (v, format!("class:{id}"))))
                })
                .or_else(|| of(&self.file.defaults).map(|v| (v, "board".to_owned())))
                .unwrap_or((THERMAL_NM, "ryueda".to_owned()));
            Resolved { value, source }
        };
        [
            asked(this.thermal.map(|t| t.gap_nm), &|c| c.gap_nm, &|p| {
                p.thermal_gap_nm
            }),
            asked(this.thermal.map(|t| t.spoke_nm), &|c| c.spoke_nm, &|p| {
                p.thermal_spoke_nm
            }),
        ]
    }

    /// The `rule_overridden` warnings of the pour `<board>:pour/<id>`'s
    /// thermal gap and spoke (#2677): each set, by its file, its net's
    /// class or the board, below what the pour holds.
    pub fn thermal_overridden(
        &self,
        reference: &str,
        p: &super::pour::Pour,
    ) -> Vec<crate::error::Error> {
        let r = self.pour(p);
        let [gap, spoke] = self.thermal_asked(p, Some(&p.net));
        let (clear, wide) = (
            self.clearance(Some(&p.net)),
            self.track_width_min(Some(&p.net)),
        );
        [
            ("pour.thermal_gap", "clearance", gap, &r.clearance, clear),
            ("pour.thermal_spoke", "min-width", spoke, &r.min_width, wide),
        ]
        .into_iter()
        .filter(|x| x.2.source != "ryueda")
        .filter_map(|(key, flag, asked, least, floor)| {
            let raised = at_least(asked, least, floor.value).1?;
            Some(raised.warning(key, flag, reference, &p.net))
        })
        .collect()
    }

    /// How a via is covered, and what said so; `tented` from ryueda.
    pub fn via_mask_of(&self, via: &crate::query::Subject) -> (ViaMask, String) {
        self.level_of(via, |s| s.via_mask)
            .unwrap_or((ViaMask::Tented, "ryueda".to_owned()))
    }

    /// The widest mask sliver any opening can ask (ryueda 16.B).
    pub fn widest_mask_sliver(&self) -> i64 {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .filter_map(|s| s.mask_sliver_min_nm)
            .chain(std::iter::once(self.preset.mask_bridge_nm))
            .max()
            .unwrap_or(0)
    }

    /// The least mask web beside an opening's owner: the rules', else the
    /// preset's bridge (0: not judged).
    pub fn mask_sliver_of(&self, owner: &crate::query::Subject) -> Resolved {
        let p = &self.preset;
        self.pick_for(
            owner,
            |s| s.mask_sliver_min_nm,
            p.mask_bridge_nm,
            p.mask_bridge_nm,
        )
    }

    /// Whether a via may sit in the SMD pad `pad`, and what said so
    /// (ryueda 16.A): a scoped rule, the class, the board, else the
    /// preset's offering.
    pub fn via_in_pad_of(&self, pad: &crate::query::Subject) -> (ViaInPad, String) {
        let get = |s: &RuleSet| s.via_in_pad;
        if let Some(x) = self.scoped_single(pad, &get) {
            return x;
        }
        if let Some((id, s)) = self.class_set(pad.net)
            && let Some(v) = s.via_in_pad
        {
            return (v, format!("class:{id}"));
        }
        if let Some(v) = self.file.defaults.via_in_pad {
            return (v, "board".into());
        }
        use super::preset::ViaInPadOffer as O;
        (
            match self.preset.via_in_pad {
                O::None => ViaInPad::Forbidden,
                O::FilledCapped => ViaInPad::Filled,
                O::Plain => ViaInPad::Allowed,
            },
            format!("preset:{}", self.preset.name),
        )
    }

    /// Whether any set holds a same-net spacing that doesn't start at a
    /// via (`smd_pad/smd_pad`, `smd_pad/track`): then DRC asks every pair.
    pub fn same_net_beyond_vias(&self) -> bool {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .any(|s| s.same_net.keys().any(|k| !k.contains("via")))
    }

    /// The widest same-net spacing any pair can need.
    pub fn widest_same_net(&self) -> i64 {
        std::iter::once(&self.file.defaults)
            .chain(self.file.classes.values())
            .chain(self.order.iter().map(|(_, r)| &r.set))
            .flat_map(|s| s.same_net.values().copied())
            .chain(std::iter::once(
                self.preset.mask_expansion_nm.max(0) + self.preset.mask_bridge_nm,
            ))
            .max()
            .unwrap_or(0)
    }
}

/// `silk_ref_overlap`, no longer raised, is read as `silk_overlap` in
/// `--code`, `severity` and waivers through the ryueda 0.4 line (16.B).
pub fn alias_of(code: Code) -> Option<Code> {
    match code {
        Code::SilkOverlap => Some(Code::SilkRefOverlap),
        _ => None,
    }
}

/// A board's severity overrides applied (ryueda 16.A): a code made an
/// error or a warning, or dropped; the dropped codes, sorted.
pub fn apply_severity(
    f: &mut Vec<super::drc::Finding>,
    sev: &BTreeMap<String, Level>,
) -> Vec<String> {
    if sev.is_empty() {
        return Vec::new();
    }
    let mut off = BTreeSet::new();
    f.retain_mut(|x| {
        let name = serde_json::json!(x.code)
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let alias = alias_of(x.code).and_then(|a| serde_json::json!(a).as_str().map(str::to_owned));
        let (name, set) = match sev.get(&name) {
            Some(l) => (name, Some(l)),
            None => {
                let l = alias.as_ref().and_then(|a| sev.get(a));
                (alias.clone().unwrap_or(name), l)
            }
        };
        match set {
            Some(Level::Off) => {
                off.insert(name);
                false
            }
            Some(Level::Error) => {
                x.severity = crate::fault::Severity::Error;
                true
            }
            Some(Level::Warning) => {
                x.severity = crate::fault::Severity::Warning;
                true
            }
            None => true,
        }
    });
    off.into_iter().collect()
}

/// A board's rules from the project: its preset, its `rules.json` (when
/// it reads) and its design's classes.
pub fn of(p: &crate::project::Project, b: &super::load::BoardFiles) -> crate::error::Result<Rules> {
    let file = b.board.item.as_ref().map_err(Clone::clone)?;
    let preset = super::preset::resolve(p, &file.preset)
        .unwrap_or_else(|| std::sync::Arc::new(super::preset::DEFAULT.clone()));
    let (n, occs) = super::occ::occurrences(p, &file.design)?;
    let rules = b.rules.as_ref().and_then(|l| l.item.as_ref().ok());
    let cats = part_categories(p, &file.design, &n);
    Ok(Rules::new(preset, rules, &n)
        .with_stackup(&super::stackup::on(&p.presets, b, file))
        .with_parts(&occs, &cats))
}

/// Codes a waiver can't waive: a short is a different circuit from the
/// schematic; an unbuildable footprint leaves copper out of the check.
pub const NOT_WAIVABLE: [Code; 2] = [Code::NetShort, Code::BoardFootprintUnsupported];

/// A finding's measurement, for codes that have one, and whether a larger
/// value is worse (a drill over the maximum) or a smaller one (the rest).
pub fn measurement(code: Code, details: &serde_json::Value) -> Option<(i64, bool)> {
    let get = |k: &str| details[k].as_i64();
    match code {
        Code::DrcClearance
        | Code::DrcMaskClearance
        | Code::DrcSameNetSpacing
        | Code::DrcHoleClearance
        | Code::DrcEdgeClearance
        | Code::DrcHoleSpacing
        | Code::DrcComponentSpacing
        | Code::DrcCreepage
        | Code::DrcLayerClearance => Some((get("distance_nm")?, false)),
        Code::DrcTrackWidth | Code::DrcMaskSliver => Some((get("width_nm")?, false)),
        // 8.C's: worse is past the bound broken, further off the gap or
        // target, or more skew or uncoupled length.
        Code::DrcLength => Some((get("length_nm")?, details["bound"] == "max")),
        // ryueda 16.F: picoseconds to the femtosecond, so femtoseconds.
        Code::DrcDelay => Some((
            (details.get("delay_ps")?.as_f64()? * 1000.0).round() as i64,
            details["bound"] == "max",
        )),
        Code::DrcPairGap => Some((get("gap_nm")?, details["wide"] == true)),
        Code::DrcPairUncoupled => Some((get("uncoupled_nm")?, true)),
        Code::DrcPairSkew => Some((get("skew_nm")?, true)),
        Code::DrcImpedance => Some((get("impedance_mohm")?, details["high"] == true)),
        Code::DrcAnnularRing => Some((get("ring_nm")?, false)),
        Code::PlacementConstraintUnmet => Some((get("distance_nm")?, true)),
        // 12.E's: a longer decoupling loop is worse.
        Code::PiDecouplingFar => Some((get("loop_nm")?, true)),
        // 16.D's: a longer stub or plane path, a wider neck, a sharper
        // angle, a thinner sliver or a shorter exit is worse.
        Code::CopperAntenna | Code::SmdToPlane => Some((get("length_nm")?, true)),
        Code::CopperAcuteAngle => Some((get("angle_mdeg")?, false)),
        // ryueda 16.G: off-grid is worse larger; sizes and distances
        // smaller. A side or a part above isn't measured.
        Code::TestpointStyle => match details["fact"].as_str()? {
            "grid" => Some((get("measured_nm")?, true)),
            "size" | "spacing" | "to_edge" | "to_part" => Some((get("measured_nm")?, false)),
            _ => None,
        },
        // ryueda 16.I: as its rule's. Clear space, a track's width and a
        // jog's length are worse smaller; every other measure larger.
        Code::LintMandatory => {
            if let Some(from) = super::lint::priced_from(details["code"].as_str()?) {
                return measurement(from, &details["finding"]["drc_details"]);
            }
            let smaller = ["pcb_access_blocked", "pcb_width_for_current", "pcb_jog"]
                .contains(&details["code"].as_str()?)
                || details["finding"]["least"] == true;
            Some((get("measured")?, !smaller))
        }
        Code::CopperSliver => Some((get("width_nm")?, false)),
        Code::SmdToCorner => Some((get("length_nm")?, false)),
        Code::SmdNeck => Some((get("share_ppm")?, true)),
        Code::DrcDrill => {
            let d = get("drill_nm")?;
            Some((d, get("max_nm").is_some_and(|m| d > m)))
        }
        _ => None,
    }
}

/// Marks each finding a waiver holds; a finding that got worse than its
/// waiver's limit stays an error with `details.waiver_exceeded`. Returns
/// the waivers no finding used, as `waiver_unused` warnings.
pub fn apply_waivers(
    findings: &mut [crate::board::drc::Finding],
    waivers: &BTreeMap<String, Waiver>,
    board: &str,
) -> Vec<crate::board::drc::Finding> {
    let mut used = BTreeSet::new();
    for f in findings.iter_mut() {
        // A waiver written for the old code's ID holds (16.B's alias).
        let old = alias_of(f.code).map(|a| super::drc::finding_id(a, board, &f.refs));
        let (key, w) = match waivers.get(&f.id) {
            Some(w) => (f.id.clone(), w),
            None => match old
                .as_ref()
                .and_then(|o| waivers.get(o).map(|w| (o.clone(), w)))
            {
                Some(x) => x,
                None => continue,
            },
        };
        if NOT_WAIVABLE.contains(&f.code) {
            continue;
        }
        used.insert(key);
        let worse = match (w.limit, measurement(f.code, &f.details)) {
            (Some(limit), Some((now, larger_worse))) => {
                if larger_worse {
                    now > limit
                } else {
                    now < limit
                }
            }
            _ => false,
        };
        // `limit` only when the waiver has one, as in the file.
        let mut about = serde_json::json!({"reason": w.reason, "by": w.by});
        if let Some(l) = w.limit {
            about["limit"] = serde_json::json!(l);
        }
        if worse {
            if let Some(d) = f.details.as_object_mut() {
                let mut x = about.clone();
                x["code"] = serde_json::json!(Code::WaiverExceeded);
                d.insert("waiver_exceeded".into(), x);
            }
        } else {
            f.waived = Some(about);
        }
    }
    waivers
        .iter()
        // A channel's finding's waiver (ryueda 12.D) is judged by `board si
        // run`, and a rail's (12.E) by `board pi run`, which DRC doesn't
        // run: never unused here.
        .filter(|(id, w)| {
            !used.contains(*id)
                && !NOT_WAIVABLE.contains(&w.code)
                && !crate::si::FINDINGS.contains(&w.code)
                && !crate::board::picmd::FINDINGS.contains(&w.code)
        })
        .map(|(id, w)| {
            crate::board::drc::finding(
                Code::WaiverUnused,
                crate::fault::Severity::Warning,
                board,
                vec![format!("{board}:waiver/{id}")],
                format!(
                    "waiver {id} ({}) waives a finding the board doesn't have",
                    w.reason
                ),
                serde_json::json!({"waiver": id, "code": w.code, "refs": w.refs}),
            )
        })
        .collect()
}

/// A pad's or via's connection to a pour, resolved (ryueda 16.C).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectOf {
    pub style: super::pour::Connect,
    /// How many spokes the fill keeps at most.
    pub spokes: u8,
    /// How many it wants: `spokes` when a level states it, else 2.
    pub wanted: u8,
    pub spoke_nm: i64,
    pub gap_nm: i64,
    /// Whole degrees: 0 or 45.
    pub angle: u16,
    pub style_source: String,
    pub spokes_source: String,
    /// What the gap or the spokes were asked to be, when the pour holds
    /// more.
    pub gap_raised: Option<Raised>,
    pub spoke_raised: Option<Raised>,
}

/// A pour's resolved rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PourRules {
    pub clearance: Resolved,
    pub min_width: Resolved,
    pub gap: Resolved,
    pub spoke: Resolved,
}

/// A thermal gap or spoke asked below what the pour holds (#2677): its
/// clearance, or its least width. The pour's is used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raised {
    pub asked: Resolved,
    pub to: Resolved,
    /// The least the net's rules let the pour hold, whatever its own says.
    pub floor: i64,
}

impl Raised {
    /// The `rule_overridden` warning for the setting `key` of the pour
    /// `reference`, whose own `flag` held.
    pub fn warning(
        &self,
        key: &str,
        flag: &str,
        reference: &str,
        net: &str,
    ) -> crate::error::Error {
        let what = match flag {
            "clearance" => "thermal gap is",
            _ => "thermal spokes are",
        };
        crate::error::Error::new(
            crate::error::Code::RuleOverridden,
            format!("{reference}'s {what} {}", self.says(flag, reference)),
        )
        .with("rule", key)
        .with("set", self.asked.value)
        .with("used", self.to.value)
        .with("source", self.to.source.as_str())
        .with("net", net)
        .with("pour", reference)
    }

    /// What is used and why, and the command that gives way: `flag` is the
    /// pour's own setting that held, `reference` the pour's.
    pub fn says(&self, flag: &str, reference: &str) -> String {
        let mm = crate::textconv::mm;
        let what = match flag {
            "clearance" => "clearance",
            _ => "least width",
        };
        let by = |source: &str| match source {
            "pour" => "its own".to_owned(),
            s => format!("from {s}"),
        };
        let mut said = format!(
            "{} and not the {} asked ({}), since the pour's {what} is {} ({})",
            mm(self.to.value),
            mm(self.asked.value),
            self.asked.source,
            mm(self.to.value),
            by(&self.to.source)
        );
        if self.to.source == "pour"
            && self.floor < self.to.value
            && let Some((board, pour)) = reference.split_once(":pour/")
        {
            let to = mm(self.asked.value.max(self.floor));
            said.push_str(&format!(
                "; board pour edit {board} {pour} --{flag} {} makes it {to}",
                to.replace(' ', "")
            ));
        }
        said
    }
}

/// `asked`, or `least` when that is more, and then what gave way; `floor`
/// is what `least` can't be set under.
fn at_least(asked: Resolved, least: &Resolved, floor: i64) -> (i64, Option<Raised>) {
    if asked.value >= least.value {
        return (asked.value, None);
    }
    let to = least.clone();
    (to.value, Some(Raised { asked, to, floor }))
}

/// KiCad's zone defaults: a 0.5 mm thermal gap and spoke.
pub const THERMAL_NM: i64 = 500_000;

impl Rules {
    /// A pour's rules: its own values, else its net's class's or the
    /// board's `pour` rules, else the net's clearance and least width and
    /// 0.5 mm thermals; a gap never under the clearance, a spoke never
    /// under the least width.
    pub fn pour(&self, p: &super::pour::Pour) -> PourRules {
        let net = Some(p.net.as_str());
        let rule = |get: fn(&PourRule) -> Option<i64>| -> Option<(i64, String)> {
            self.class_set(net)
                .and_then(|(id, s)| {
                    s.pour
                        .as_ref()
                        .and_then(get)
                        .map(|v| (v, format!("class:{id}")))
                })
                .or_else(|| {
                    self.file
                        .defaults
                        .pour
                        .as_ref()
                        .and_then(get)
                        .map(|v| (v, "board".to_owned()))
                })
        };
        let own = |v: Option<i64>| {
            v.map(|v| Resolved {
                value: v,
                source: "pour".into(),
            })
        };
        let or = |found: Option<(i64, String)>, fallback: Resolved| {
            found
                .map(|(value, source)| Resolved { value, source })
                .unwrap_or(fallback)
        };
        let floor = self.clearance(net);
        let width_floor = self.track_width_min(net);
        let clearance =
            own(p.clearance_nm).unwrap_or_else(|| or(rule(|r| r.clearance_nm), floor.clone()));
        let clearance = if clearance.value < floor.value {
            floor
        } else {
            clearance
        };
        let min_width = own(p.min_width_nm)
            .unwrap_or_else(|| or(rule(|r| r.min_width_nm), width_floor.clone()));
        let min_width = if min_width.value < width_floor.value {
            width_floor
        } else {
            min_width
        };
        let ryueda = |v: i64| Resolved {
            value: v,
            source: "ryueda".into(),
        };
        let mut gap = own(p.thermal.map(|t| t.gap_nm))
            .unwrap_or_else(|| or(rule(|r| r.thermal_gap_nm), ryueda(THERMAL_NM)));
        if gap.value < clearance.value {
            gap = clearance.clone();
        }
        let mut spoke = own(p.thermal.map(|t| t.spoke_nm))
            .unwrap_or_else(|| or(rule(|r| r.thermal_spoke_nm), ryueda(THERMAL_NM)));
        if spoke.value < min_width.value {
            spoke = min_width.clone();
        }
        PourRules {
            clearance,
            min_width,
            gap,
            spoke,
        }
    }
}

#[cfg(test)]
mod tests {
    /// ryueda 16.G: what makes a pad or a via a test point, and why.
    #[test]
    fn testpoint_pads_names_vias_and_pads_by_query() {
        use crate::board::length::tests::{pad_on, via};
        let file: RulesFile = serde_json::from_value(serde_json::json!({
            "defaults": {"testpoint_pads": {"all": [{"kind": "via"}, {"net": "swd*"}]}},
            "scoped": {"tp": {"priority": 1, "scope": {"part": "J1"},
                              "set": {"testpoint_pads": {"kind": "smd_pad"}}}}
        }))
        .unwrap();
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L.clone()),
            Some(file),
            Default::default(),
        );
        for (occ, refdes, cat) in [
            ("o1", "J1", "connector"),
            ("o2", "TP1", "test_point"),
            ("o3", "R1", "resistor"),
        ] {
            r.parts.insert(
                occ.into(),
                PartFacts {
                    refdes: Some(refdes.into()),
                    category: Some(cat.into()),
                    ..Default::default()
                },
            );
        }
        let pad = |occ: &str| {
            let mut p = pad_on(&format!("b:{occ}/1"), "sig", [0, 0], true, false);
            p.occurrence = occ.into();
            p
        };
        assert_eq!(r.testpoint_of_pad(&pad("o1")).as_deref(), Some("rule:tp"));
        assert_eq!(r.testpoint_of_pad(&pad("o2")).as_deref(), Some("category"));
        assert_eq!(r.testpoint_of_pad(&pad("o3")), None);
        let mut flagged = pad("o3");
        flagged.testpoint = Some("footprint");
        assert_eq!(r.testpoint_of_pad(&flagged).as_deref(), Some("footprint"));
        let v = via("v1", "swdio", [0, 0], 0, 1);
        assert_eq!(r.testpoint_of_via(&v, "b:via/v1").as_deref(), Some("board"));
        let v = via("v2", "sig", [0, 0], 0, 1);
        assert_eq!(r.testpoint_of_via(&v, "b:via/v2"), None);
    }

    /// ryueda 27.A: `layer` in `testpoint_pads` picks pads a probe
    /// reaches. A through pad is on both sides and on no inner layer; a
    /// via answers only a rule that names vias, whether its query or its
    /// scope says so; and a rule that asks no layer names vias as ever.
    #[test]
    fn testpoint_pads_by_layer_takes_a_via_only_when_it_is_named() {
        use crate::board::length::tests::{pad_on, via};
        use serde_json::json;
        let smd = pad_on("b:o1/1", "sig", [0, 0], true, false);
        let through = pad_on("b:o1/2", "sig", [0, 0], true, true);
        // Top to bottom, and between the inner layers.
        let vias = [
            via("v1", "sig", [0, 0], 0, 3),
            via("v2", "sig", [0, 0], 1, 2),
        ];
        let named = |file: serde_json::Value| -> Vec<&str> {
            let mut r = Rules::from_parts(
                std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
                Some(serde_json::from_value(file).unwrap()),
                Default::default(),
            );
            r.layer_names = positions(4);
            [
                ("smd", r.testpoint_of_pad(&smd)),
                ("through", r.testpoint_of_pad(&through)),
                ("via", r.testpoint_of_via(&vias[0], "b:via/v1")),
                ("buried", r.testpoint_of_via(&vias[1], "b:via/v2")),
            ]
            .into_iter()
            .filter(|x| x.1.is_some())
            .map(|x| x.0)
            .collect()
        };
        let scoped = |scope: serde_json::Value, q: &serde_json::Value| {
            json!({"scoped": {"tp": {"priority": 1, "scope": scope,
                "set": {"testpoint_pads": q}}}})
        };
        let on = |l: &str| json!({"layer": [l]});
        let kind = |k: &str| json!({"kind": k});
        for (q, want) in [
            // By layer alone: pads, on the outer layers.
            (on("top"), &["smd", "through"][..]),
            (on("bottom"), &["through"]),
            (on("in1"), &[]),
            (json!({"not": on("bottom")}), &["smd"]),
            (json!({"all": [kind("smd_pad"), on("top")]}), &["smd"]),
            // Vias, once named.
            (json!({"all": [kind("via"), on("bottom")]}), &["via"]),
            (json!({"all": [kind("via"), on("in1")]}), &[]),
            (
                json!({"all": [{"any": [kind("via"), kind("smd_pad")]}, on("top")]}),
                &["smd", "via"],
            ),
            // Named by one choice, not by the one that asks the layer.
            (
                json!({"any": [{"all": [kind("via"), {"net": "x"}]}, on("bottom")]}),
                &["through"],
            ),
            (
                json!({"all": [{"not": kind("via")}, on("bottom")]}),
                &["through"],
            ),
            // No layer: vias as they always were.
            (kind("via"), &["via", "buried"]),
            (json!({"net": "s*"}), &["smd", "through", "via", "buried"]),
            (
                json!({"everything": true}),
                &["smd", "through", "via", "buried"],
            ),
            (
                json!({"not": kind("smd_pad")}),
                &["through", "via", "buried"],
            ),
        ] {
            assert_eq!(
                named(json!({"defaults": {"testpoint_pads": q}})),
                want,
                "{q}"
            );
            let all = json!({"everything": true});
            assert_eq!(named(scoped(all, &q)), want, "scoped {q}");
        }
        // The rule's scope and its query are asked as one.
        let bottom = |q: serde_json::Value| named(scoped(on("bottom"), &q));
        assert_eq!(bottom(json!({"net": "s*"})), ["through"]);
        assert_eq!(bottom(kind("via")), ["via"]);
        assert_eq!(named(scoped(kind("via"), &on("bottom"))), ["via"]);
    }

    /// ryueda 16.G: a testpoint_pads query naming what the board lacks is
    /// a fault at its pointer, at every level.
    /// #2214: every setting a scoped rule can hold has a row, and warns
    /// under a room or a pour unless its row says it honours one.
    #[test]
    fn each_setting_warns_under_a_scope_it_may_not_honour() {
        use serde_json::json;
        // A value of each setting, by its place in the file.
        let every: serde_json::Value = serde_json::from_str(
            r#"{
            "clearance_nm": 1, "track_width_nm": 1, "via": {"drill_nm": 1, "diameter_nm": 2},
            "hole_clearance_nm": 1, "edge_clearance_nm": 1, "pair": {"gap_nm": 1},
            "tune": {"amplitude_nm": 1}, "impedance_tolerance_ppm": 1,
            "clearance_by": {"smd_pad/via": 1}, "same_net": {"smd_pad/via": 1},
            "via_in_pad": "allowed", "mask": {"none": true}, "via_mask": "tented",
            "paste": {"none": true}, "mask_sliver_min_nm": 1, "silk_to_mask_nm": 1,
            "silk_to_via_nm": 1, "silk_to_silk_nm": 1, "silk_to_edge_nm": 1,
            "silk_text": {"height_min_nm": 1}, "designator_orientation": "two",
            "connect": {"spokes": 4}, "plane_clearance_nm": 1, "plane_neck_min_nm": 1,
            "return_path": "off", "return_stitch_max_nm": 1, "acute_angle_min_mdeg": 1,
            "copper_sliver_min_nm": 1, "layer_pairs": [["top", "bottom"]],
            "edge_clearance_by": {"via": 1}, "smd_to_corner_nm": 1, "smd_neck": {"width_max_ppm": 1},
            "smd_entry": {"sides": "any", "corners": "forbid", "angle": "any"}, "smd_to_plane_max_nm": 1,
            "neck": {"width_min_nm": 1, "length_max_nm": 1},
            "component_spacing": {"side_nm": 1, "end_nm": 1, "side_end_nm": 1},
            "orientations": [0], "polarised_same": true, "sides": ["top"],
            "under_parts": "warn",
            "via_styles": [{"id": "a", "drill_nm": 1, "diameter_nm": 2}],
            "layers_allowed": ["top"], "vias_max": 1, "corners": {"style": "any"},
            "topology": {"kind": "star"}, "stub_max_nm": 1, "exposed_max_nm": 1,
            "parallel": [{"gap_nm": 1, "length_max_nm": 1}], "via_stub_max_nm": 1,
            "creepage_nm": 1, "layer_clearance_nm": 1, "routing_priority": 1, "testpoint_pads": {"kind": "via"},
            "testpoint": {"size_min_nm": 1}, "testpoint_required": "one", "testpoint_max": 1}"#,
        )
        .unwrap();
        // Every field serde knows, from what it says of one it doesn't.
        let e = serde_json::from_value::<RuleSet>(json!({"zzz": 1}))
            .unwrap_err()
            .to_string();
        let known: BTreeSet<&str> = e
            .split('`')
            .skip(3)
            .step_by(2)
            .filter(|k| k.starts_with(char::is_alphabetic))
            .collect();
        assert!(known.len() > 50, "{e}");
        let refused = [
            "length",
            "layers",
            "pi",
            "fanout",
            "pour",
            "courtyard_clearance_nm",
            "placement_grid_nm",
        ];
        let want: BTreeSet<&str> = known.into_iter().filter(|k| !refused.contains(k)).collect();
        let rows: BTreeSet<&str> = ROOM_POUR.iter().map(|(k, ..)| *k).collect();
        assert_eq!(
            rows, want,
            "a setting without a row in ROOM_POUR, or a row without one"
        );
        let warns = |scope: serde_json::Value, scope2: Option<serde_json::Value>, k: &str| {
            let mut r = json!({"priority": 1, "scope": scope, "set": {k: every[k]}});
            if let Some(q) = scope2 {
                r["scope2"] = q;
            }
            let f: RulesFile = serde_json::from_value(json!({"scoped": {"r": r}}))
                .unwrap_or_else(|e| panic!("{k}: {e}"));
            unreliable(&f)
        };
        for &(k, room, pour) in ROOM_POUR {
            let bad = room != Honours::Yes;
            for scope in [
                json!({"region": "a"}),
                json!({"touching": "a"}),
                json!({"not": {"region": "a"}}),
                json!({"any": [{"net": "x"}, {"all": [{"not": {"touching": "a"}}, {"kind": "via"}]}]}),
            ] {
                let w = warns(scope.clone(), None, k);
                assert_eq!(!w.is_empty(), bad, "{k} under {scope}: {w:?}");
            }
            for scope in [json!({"in_pour": true}), json!({"not": {"in_pour": true}})] {
                let w = warns(scope, None, k);
                assert_eq!(w.len(), usize::from(pour != Honours::Yes), "{k}");
                assert!(w.iter().all(|w| w.scopes == ["in_pour"]), "{k}");
            }
            assert!(
                warns(
                    json!({"all": [{"net": "x"}, {"part": "U1"}, {"not": {"kind": "via"}}]}),
                    None,
                    k
                )
                .is_empty(),
                "{k}"
            );
            let two = warns(json!({"net": "x"}), Some(json!({"region": "a"})), k);
            assert_eq!(!two.is_empty(), bad, "{k} as a pair rule");
        }
        // What it says: each setting by how it goes wrong, and only the
        // scopes and settings that do.
        let f: RulesFile = serde_json::from_value(json!({"scoped": {"r": {"priority": 1,
            "scope": {"region": "a"},
            "set": {"track_width_nm": 1, "vias_max": 1, "clearance_nm": 1, "via": every["via"], "sides": ["top"]}}}}))
        .unwrap();
        let w = unreliable(&f);
        assert_eq!(w[0].names(), ["via", "vias_max"]);
        let m = w[0].message();
        for part in [
            "rule r is scoped by region",
            "vias_max (no effect)",
            "via (not reliably applied)",
            "by net or class instead, and a silk or placement one by part or footprint",
        ] {
            assert!(m.contains(part), "{part:?} isn't in {m:?}");
        }
        for quiet in ["sides", "track_width", "clearance ("] {
            assert!(!m.contains(quiet), "{quiet:?} is in {m:?}");
        }
        // A fill can't know what is in a pour (#2216).
        let w = warns(json!({"in_pour": true}), None, "clearance_nm");
        let m = w[0].message();
        assert!(
            m.contains("clearance (a pour's fill is made without it)"),
            "{m}"
        );
    }

    #[test]
    fn testpoint_pads_naming_a_missing_class_is_a_fault_at_its_pointer() {
        let file: RulesFile = serde_json::from_value(serde_json::json!({
            "defaults": {"testpoint_pads": {"class": "nope"}},
            "scoped": {"tp": {"priority": 1, "scope": {"everything": true},
                              "set": {"testpoint_pads": {"class": "nope"}}}}
        }))
        .unwrap();
        let ptrs: Vec<String> = judge(&file, &crate::board::preset::JLC_2L, &BTreeSet::new(), 2)
            .iter()
            .filter(|f| f.error.code == Code::BoardClassNotFound)
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ptrs,
            ["/defaults/testpoint_pads", "/scoped/tp/set/testpoint_pads"]
        );
    }

    /// #2384: only a file that says `vias_match` is format 4.
    #[test]
    fn rules_that_dont_use_format_4_keep_their_bytes() {
        use serde_json::json;
        let format = |v: serde_json::Value| crate::conn::format_of(super::super::RULES_KIND, &v);
        assert_eq!(format(json!({"defaults": {"clearance_nm": 1}})), 1);
        for (old, at) in [
            (
                json!({"match_groups": {"g": {"nets": ["a"], "tolerance_nm": 1}}}),
                "/match_groups/g",
            ),
            (
                json!({"classes": {"c": {"length": {"match_nm": 1}}}}),
                "/classes/c/length",
            ),
            (
                json!({"scoped": {}, "classes": {"c": {"length": {"max_nm": 1}}}}),
                "/classes/c/length",
            ),
        ] {
            assert!(format(old.clone()) < 4, "{old}");
            let mut new = old;
            new.pointer_mut(at).unwrap()["vias_match"] = json!(true);
            assert_eq!(format(new.clone()), 4, "{new}");
        }
    }

    #[test]
    fn copper_and_smt_keys_read_resolve_and_refuse() {
        use crate::board::preset::JLC_4L;
        use crate::query::{Kind, Subject};
        let file: RulesFile = serde_json::from_str(
            r#"{
                "defaults":{"acute_angle_min_mdeg":60000,"copper_sliver_min_nm":100000,
                            "smd_to_corner_nm":250000,"smd_neck":{"width_max_ppm":800000},
                            "smd_entry":{"sides":"ends","corners":"forbid","angle":"axis"},
                            "smd_to_plane_max_nm":1500000,
                            "layer_pairs":[["top","bottom"],["top","in1"]],
                            "edge_clearance_by":{"via":400000,"pour":600000},
                            "neck":{"width_min_nm":100000,"length_max_nm":500000}}}"#,
        )
        .unwrap();
        let r = Rules::from_parts(
            std::sync::Arc::new(JLC_4L.clone()),
            Some(file),
            Default::default(),
        );
        let t = Subject {
            kind: Some(Kind::Track),
            net: Some("a"),
            ..Default::default()
        };
        assert_eq!(r.acute_angle_min_of(&t).value, 60_000);
        assert_eq!(r.copper_sliver_min_of(&t).value, 100_000);
        assert_eq!(r.smd_to_corner_of(&t).unwrap().value, 250_000);
        assert_eq!(r.smd_neck_of(&t).unwrap().value, 800_000);
        assert_eq!(r.smd_entry_of(&t).unwrap().0.sides, EntrySides::Ends);
        assert_eq!(r.smd_to_plane_of(&t).unwrap().value, 1_500_000);
        assert_eq!(r.layer_pairs_of(&t).unwrap().0.len(), 2);
        assert_eq!(r.neck_of(&t).unwrap().0.width_min_nm, 100_000);
        let v = Subject {
            kind: Some(Kind::Via),
            ..Default::default()
        };
        let e = r.edge_clearance_for(&v);
        assert_eq!(e.value, 400_000);
        assert_eq!(e.source, "board edge_clearance_by.via");
        // A track keeps the plain edge clearance: the preset's.
        assert_eq!(r.edge_clearance_for(&t).value, JLC_4L.edge_clearance_nm);
        // Defaults with no file: 90°, the preset's least track width, 0.2 mm,
        // 100 %, corners forbidden on axis, 2 mm on capacitors only.
        let d = Rules::from_parts(
            std::sync::Arc::new(JLC_4L.clone()),
            None,
            Default::default(),
        );
        assert_eq!(d.acute_angle_min_of(&t).value, 90_000);
        assert_eq!(d.copper_sliver_min_of(&t).value, JLC_4L.track_width_min_nm);
        assert_eq!(d.smd_to_corner_of(&t).unwrap().value, 200_000);
        assert_eq!(d.smd_neck_of(&t).unwrap().value, 1_000_000);
        assert_eq!(d.smd_entry_of(&t).unwrap().0, SmdEntry::DEFAULT);
        assert!(d.layer_pairs_of(&t).is_none());
        assert!(d.neck_of(&t).is_none());
        let cap = Subject {
            category: Some("capacitor"),
            ..t
        };
        assert!(d.smd_to_plane_of(&t).is_none());
        assert_eq!(d.smd_to_plane_of(&cap).unwrap().value, 2_000_000);
        // Refused: an unknown layer, a pair of one layer, a share of 0, an
        // angle at or past 180°, a negative length.
        for bad in [
            r#""layer_pairs":[["top","in9"]]"#,
            r#""layer_pairs":[["top","top"]]"#,
            r#""smd_neck":{"width_max_ppm":0}"#,
            r#""acute_angle_min_mdeg":180000"#,
            r#""copper_sliver_min_nm":-1"#,
            r#""edge_clearance_by":{"pad":-1}"#,
            r#""neck":{"width_min_nm":0,"length_max_nm":1}"#,
        ] {
            let f: RulesFile =
                serde_json::from_str(&format!(r#"{{"defaults":{{{bad}}}}}"#)).unwrap();
            assert!(
                !judge(&f, &JLC_4L, &BTreeSet::new(), 4).is_empty(),
                "{bad} refused"
            );
        }
        // And in a scoped rule.
        let f: RulesFile = serde_json::from_str(
            r#"{"scoped":{"x":{"priority":1,
                "scope":{"kind":"via"},"set":{"layer_pairs":[["top","in7"]]}}}}"#,
        )
        .unwrap();
        assert!(!judge(&f, &JLC_4L, &BTreeSet::new(), 4).is_empty());
    }

    #[test]
    fn copper_and_smt_codes_waive_by_their_measurement() {
        use serde_json::json;
        let at = |c, d| measurement(c, &d);
        assert_eq!(
            at(Code::CopperAntenna, json!({"length_nm": 400000})),
            Some((400_000, true))
        );
        assert_eq!(
            at(Code::CopperAcuteAngle, json!({"angle_mdeg": 45000})),
            Some((45_000, false))
        );
        assert_eq!(
            at(Code::CopperSliver, json!({"width_nm": 80000})),
            Some((80_000, false))
        );
        assert_eq!(
            at(Code::SmdToCorner, json!({"length_nm": 100000})),
            Some((100_000, false))
        );
        assert_eq!(
            at(Code::SmdNeck, json!({"share_ppm": 1200000})),
            Some((1_200_000, true))
        );
        assert_eq!(
            at(Code::SmdToPlane, json!({"length_nm": 3000000})),
            Some((3_000_000, true))
        );
        assert_eq!(at(Code::SmdEntry, json!({})), None);
        assert_eq!(at(Code::DrcLayerPair, json!({})), None);
    }

    #[test]
    fn silk_rules_resolve_by_scope_and_from_the_preset() {
        use super::*;
        use crate::board::preset;
        use crate::query::{Kind, Subject};
        let file: RulesFile = serde_json::from_str(r#"{"defaults":{"silk_to_silk_nm":100000,"designator_orientation":"four"},"scoped":{"j9":{"priority":3,"scope":{"part":"J9"},"set":{"silk_to_mask_nm":200000,"silk_text":{"height_min_nm":800000}}}}}"#).unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(preset::JLC_2L),
            Some(file),
            Default::default(),
        );
        let part = |p: &'static str| Subject {
            part: Some(p),
            kind: Some(Kind::Silk),
            ..rules.subject_net(None)
        };
        let r = rules.silk_to_mask_of(&part("J9"));
        assert_eq!((r.value, r.source.as_str()), (200_000, "rule:j9"));
        let r = rules.silk_to_mask_of(&part("R1"));
        assert_eq!((r.value, r.source.as_str()), (150_000, "preset:jlc-2l"));
        assert_eq!(rules.silk_to_silk_of(&part("R1")).value, 100_000);
        assert_eq!(rules.silk_to_via_of(&part("R1")).value, 0);
        assert_eq!(rules.silk_to_edge_of(&part("R1")).value, 0);
        // Text: each field resolves on its own.
        let t = rules.silk_text_of(&part("J9"));
        assert_eq!(
            (t.0.map(|r| r.value), t.1.map(|r| r.value)),
            (Some(800_000), Some(150_000))
        );
        assert_eq!(rules.orientation_of(&part("R1")).0, Orientation::Four);
        assert_eq!(
            Rules::plain(&preset::JLC_2L).orientation_of(&part("R1")),
            (Orientation::Two, "ryueda".to_owned())
        );
        // `four` is the readable half and the two upside-down quarter turns
        // exactly (design 1360); 135° is neither.
        for (theta, two, four) in [
            (0, true, true),
            (45_000, true, true),
            (90_000, true, true),
            (135_000, false, false),
            (180_000, false, true),
            (225_000, false, false),
            (270_000, false, true),
            (-90_000, false, true),
            (315_000, true, true),
        ] {
            assert_eq!(Orientation::Two.reads(theta), two, "{theta}");
            assert_eq!(Orientation::Four.reads(theta), four, "{theta}");
        }
        assert_eq!(rules.widest_silk(), 200_000);
        // Negative distances are faults at their pointers.
        let bad: RulesFile = serde_json::from_str(
            r#"{"defaults":{"silk_to_via_nm":-1,"silk_text":{"stroke_min_nm":-5}}}"#,
        )
        .unwrap();
        let ptrs: Vec<String> = judge(&bad, &preset::JLC_2L, &BTreeSet::new(), 2)
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ptrs,
            [
                "/defaults/silk_to_via_nm",
                "/defaults/silk_text/stroke_min_nm"
            ]
        );
    }

    /// ryueda 16.C: a connection resolves field by field: the pad's own,
    /// a pair rule, the item's rule, the pour's file, the class, the board,
    /// ryueda.
    /// Review of ryueda 16.C: a class's `pour.thermal_*` outranks the
    /// board's `connect` gap and spoke (the class level before the
    /// board's, each `connect` then `pour`).
    #[test]
    fn a_classs_thermal_outranks_the_boards_connect() {
        use super::*;
        use crate::board::pour::Pour;
        use crate::board::preset;
        use crate::query::Kind;
        use std::sync::Arc;
        let text = r#"{"defaults":{"connect":{"gap_nm":200000,"spoke_nm":250000}},"classes":{"power":{"pour":{"thermal_gap_nm":500000,"thermal_spoke_nm":400000}}}}"#;
        let file: RulesFile = serde_json::from_str(text).unwrap();
        let rules = Rules::from_parts(
            Arc::new(preset::JLC_2L.clone()),
            Some(file),
            [(
                "p".to_owned(),
                crate::id::Id::parse("power", "class").unwrap(),
            )]
            .into(),
        );
        let pour = Pour::whole("p", crate::board::file::CopperLayer::Bottom);
        let subject = |net: &'static str, kind: Kind| {
            let mut s = rules.subject_net(Some(net));
            s.kind = Some(kind);
            s.layer = Some("bottom");
            s
        };
        let c = rules.connect_of(
            &subject("p", Kind::SmdPad),
            &subject("p", Kind::Plane),
            &pour,
            None,
            None,
        );
        assert_eq!((c.gap_nm, c.spoke_nm), (500_000, 400_000));
        // A net of no class: the board's `connect`.
        let pour = Pour::whole("q", crate::board::file::CopperLayer::Bottom);
        let c = rules.connect_of(
            &subject("q", Kind::SmdPad),
            &subject("q", Kind::Plane),
            &pour,
            None,
            None,
        );
        assert_eq!((c.gap_nm, c.spoke_nm), (200_000, 250_000));
    }

    #[test]
    fn a_connection_resolves_field_by_field() {
        use super::*;
        use crate::board::pour::{Connect, Pour};
        use crate::board::preset;
        use crate::footprint::ZoneConnect;
        use crate::query::Kind;
        use std::sync::Arc;
        let text = r#"{"defaults":{"connect":{"spokes":3}},"classes":{"power":{"connect":{"style":"solid"}}},"scoped":{"vias":{"priority":3,"scope":{"kind":"via"},"set":{"connect":{"style":"thermal","angle":45}}},"pair":{"priority":1,"scope":{"part":"U1"},"scope2":{"kind":"plane"},"set":{"connect":{"spokes":2}}}}}"#;
        let file: RulesFile = serde_json::from_str(text).unwrap();
        let rules = Rules::from_parts(
            Arc::new(preset::JLC_2L.clone()),
            Some(file),
            [(
                "p".to_owned(),
                crate::id::Id::parse("power", "class").unwrap(),
            )]
            .into(),
        );
        let pour = Pour::whole("gnd", crate::board::file::CopperLayer::Bottom);
        fn at<'a>(
            r: &'a Rules,
            net: &'static str,
            kind: Kind,
            part: Option<&'static str>,
        ) -> crate::query::Subject<'a> {
            let mut s = r.subject_net(Some(net));
            s.kind = Some(kind);
            s.layer = Some("bottom");
            s.part = part;
            s
        }
        let plane = at(&rules, "gnd", Kind::Plane, None);
        // A plain pad: ryueda's thermal, the board's 3 spokes, 3 wanted.
        let c = rules.connect_of(
            &at(&rules, "gnd", Kind::SmdPad, None),
            &plane,
            &pour,
            None,
            None,
        );
        assert_eq!(
            (c.style, c.spokes, c.wanted, c.angle),
            (Connect::Thermal, 3, 3, 0)
        );
        assert_eq!(c.spokes_source, "board");
        // The pad's own zone connect wins over everything.
        let c = rules.connect_of(
            &at(&rules, "gnd", Kind::SmdPad, None),
            &plane,
            &pour,
            Some(ZoneConnect::Solid),
            None,
        );
        assert_eq!((c.style, c.style_source.as_str()), (Connect::Solid, "pad"));
        // U1's pads on a plane: the pair rule's 2 spokes.
        let c = rules.connect_of(
            &at(&rules, "gnd", Kind::SmdPad, Some("U1")),
            &plane,
            &pour,
            None,
            None,
        );
        assert_eq!((c.spokes, c.spokes_source.as_str()), (2, "rule:pair"));
        // A via: the scoped rule makes it thermal at 45°.
        let c = rules.connect_of(
            &at(&rules, "gnd", Kind::Via, None),
            &plane,
            &pour,
            None,
            None,
        );
        assert_eq!(
            (c.style, c.angle, c.style_source.as_str()),
            (Connect::Thermal, 45, "rule:vias")
        );
        // A power-class pad: the class's solid.
        let c = rules.connect_of(
            &at(&rules, "p", Kind::SmdPad, None),
            &at(&rules, "p", Kind::Plane, None),
            &pour,
            None,
            None,
        );
        assert_eq!(
            (c.style, c.style_source.as_str()),
            (Connect::Solid, "class:power")
        );
        // Nothing said: 4 tried, 2 wanted, 7.D's gap and spoke.
        let bare = Rules::plain(&preset::JLC_2L);
        let c = bare.connect_of(
            &at(&bare, "gnd", Kind::SmdPad, None),
            &plane,
            &pour,
            None,
            None,
        );
        let r = bare.pour(&pour);
        assert_eq!(
            (c.style, c.spokes, c.wanted, c.angle),
            (Connect::Thermal, 4, 2, 0)
        );
        assert_eq!((c.gap_nm, c.spoke_nm), (r.gap.value, r.spoke.value));
        // A via with nothing said is solid, as before 16.C.
        let c = bare.connect_of(
            &at(&bare, "gnd", Kind::Via, None),
            &plane,
            &pour,
            None,
            None,
        );
        assert_eq!(c.style, Connect::Solid);
    }

    /// ryueda 16.C: a plane and another net's via need the plane
    /// clearance when it is larger, naming it; a pour that isn't whole,
    /// or a track, doesn't.
    #[test]
    fn a_plane_clears_vias_by_its_rule() {
        use super::*;
        use crate::board::preset;
        use crate::query::Kind;
        use std::sync::Arc;
        let file: RulesFile =
            serde_json::from_str(r#"{"defaults":{"plane_clearance_nm":400000}}"#).unwrap();
        let rules = Rules::from_parts(
            Arc::new(preset::JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        fn at<'a>(r: &'a Rules, net: &'static str, kind: Kind) -> crate::query::Subject<'a> {
            let mut s = r.subject_net(Some(net));
            s.kind = Some(kind);
            s.layer = Some("in1");
            s
        }
        let (n, kind) = rules.pair_need_kind(
            &at(&rules, "gnd", Kind::Plane),
            &at(&rules, "sig", Kind::Via),
        );
        assert_eq!(
            (n.value, n.source.as_str(), kind),
            (400_000, "board", "plane_clearance")
        );
        let (n, kind) = rules.pair_need_kind(
            &at(&rules, "sig", Kind::ThPad),
            &at(&rules, "gnd", Kind::Plane),
        );
        assert_eq!((n.value, kind), (400_000, "plane_clearance"));
        let (n, kind) = rules.pair_need_kind(
            &at(&rules, "gnd", Kind::Pour),
            &at(&rules, "sig", Kind::Via),
        );
        assert_eq!((n.value, kind), (preset::JLC_2L.clearance_nm, "clearance"));
        let n = rules.pair_need(
            &at(&rules, "gnd", Kind::Plane),
            &at(&rules, "sig", Kind::Track),
        );
        assert_eq!(n.value, preset::JLC_2L.clearance_nm);
        assert!(rules.has_planes());
        assert_eq!(rules.widest_clearance(), 400_000);
    }

    /// ryueda 16.C: a plane's matrix key is a pour's.
    #[test]
    fn a_planes_matrix_key_is_a_pours() {
        use super::kinds_key;
        use crate::query::Kind;
        assert_eq!(
            kinds_key(Some(Kind::Plane), Some(Kind::Via)).as_deref(),
            Some("pour/via")
        );
        assert_eq!(
            kinds_key(Some(Kind::Plane), Some(Kind::Plane)).as_deref(),
            Some("pour/pour")
        );
    }

    /// ryueda 16.C: the planes' fields read and write, each scopable, and
    /// their faults are at their pointers.
    #[test]
    fn plane_fields_round_trip() {
        use super::*;
        use crate::board::pour::Connect;
        use crate::board::preset;
        let text = r#"{"defaults":{"connect":{"style":"thermal","spokes":4,"spoke_nm":250000,"gap_nm":300000,"angle":45},"plane_clearance_nm":400000,"plane_neck_min_nm":500000,"return_path":"error","return_stitch_max_nm":2000000},"scoped":{"vias":{"priority":2,"scope":{"kind":"via"},"set":{"connect":{"style":"solid"}}}}}"#;
        let f: RulesFile = serde_json::from_str(text).unwrap();
        let c = f.defaults.connect.unwrap();
        assert_eq!(
            (c.style, c.spokes, c.spoke_nm, c.gap_nm, c.angle),
            (
                Some(Connect::Thermal),
                Some(4),
                Some(250_000),
                Some(300_000),
                Some(45)
            )
        );
        assert_eq!(f.defaults.plane_clearance_nm, Some(400_000));
        assert_eq!(f.defaults.plane_neck_min_nm, Some(500_000));
        assert_eq!(f.defaults.return_path, Some(ReturnPath::Error));
        assert_eq!(f.defaults.return_stitch_max_nm, Some(2_000_000));
        assert_eq!(
            f.scoped["vias"].set.connect.unwrap().style,
            Some(Connect::Solid)
        );
        assert!(has_planes(&f));
        assert!(!has_planes(&RulesFile::default()));
        let none: RulesFile =
            serde_json::from_str(r#"{"defaults":{"connect":{"style":"none"}}}"#).unwrap();
        assert_eq!(none.defaults.connect.unwrap().style, Some(Connect::None));
        // What was read writes back alike.
        let back: RulesFile = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
        // Faults at their pointers: spokes 2..=4, angle 0 or 45, no negatives.
        let bad: RulesFile = serde_json::from_str(
            r#"{"defaults":{"connect":{"spokes":5,"angle":30,"gap_nm":-1},"plane_neck_min_nm":-2}}"#,
        )
        .unwrap();
        let ptrs: Vec<String> = judge(&bad, &preset::JLC_2L, &BTreeSet::new(), 2)
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        for p in [
            "/defaults/connect/spokes",
            "/defaults/connect/angle",
            "/defaults/connect/gap_nm",
            "/defaults/plane_neck_min_nm",
        ] {
            assert!(ptrs.iter().any(|x| x == p), "{p}: {ptrs:?}");
        }
    }

    #[test]
    fn openings_resolve_by_scope_then_class_then_board_then_preset() {
        use super::*;
        use crate::query::{Kind, Subject};
        let file: RulesFile = serde_json::from_str(r#"{"defaults":{"mask":{"expansion_nm":20000},"via_mask":"untented"},"classes":{"power":{"paste":{"margin_nm":-30000}}},"scoped":{"j9":{"priority":3,"scope":{"part":"J9"},"set":{"paste":{"none":true},"mask":{"expansion_nm":-10000}}},"gnd":{"priority":1,"scope":{"net":"gnd"},"set":{"via_mask":"filled","mask_sliver_min_nm":150000}}}}"#).unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            Some(file),
            [("vin".to_owned(), Id::parse("power", "class").unwrap())]
                .into_iter()
                .collect(),
        );
        let pad = |net: &'static str, part: &'static str| Subject {
            kind: Some(Kind::SmdPad),
            layer: Some("top"),
            part: Some(part),
            ..rules.subject_net(Some(net))
        };
        // J9's scoped rule wins over the board's.
        let r = rules.mask_expansion_of(&pad("sig", "J9")).unwrap();
        assert_eq!((r.value, r.source.as_str()), (-10_000, "rule:j9"));
        let r = rules.mask_expansion_of(&pad("sig", "R1")).unwrap();
        assert_eq!((r.value, r.source.as_str()), (20_000, "board"));
        // No rule level says: the caller takes the footprint's or the preset's.
        let plain = Rules::plain(&crate::board::preset::JLC_2L);
        assert_eq!(plain.mask_expansion_of(&plain.subject_net(None)), None);
        assert!(rules.paste_none_of(&pad("sig", "J9")));
        assert!(!rules.paste_none_of(&pad("sig", "R1")));
        assert!(!rules.mask_none_of(&pad("sig", "R1")));
        let r = rules.paste_margin_of(&pad("vin", "R1")).unwrap();
        assert_eq!((r.value, r.source.as_str()), (-30_000, "class:power"));
        assert_eq!(rules.paste_ratio_of(&pad("vin", "R1")), None);
        // Tenting: gnd's scoped rule, else the board's, else tented.
        let via = |net: &'static str| Subject {
            kind: Some(Kind::Via),
            ..rules.subject_net(Some(net))
        };
        assert_eq!(rules.via_mask_of(&via("gnd")).0, ViaMask::Filled);
        assert_eq!(
            rules.via_mask_of(&via("sig")),
            (ViaMask::Untented, "board".to_owned())
        );
        assert_eq!(
            plain.via_mask_of(&plain.subject_net(Some("sig"))),
            (ViaMask::Tented, "ryueda".to_owned())
        );
        // The sliver: scoped, else the preset's bridge.
        assert_eq!(rules.mask_sliver_of(&via("gnd")).value, 150_000);
        let r = rules.mask_sliver_of(&pad("sig", "R1"));
        assert_eq!((r.value, r.source.as_str()), (100_000, "preset:jlc-2l"));
        // Whether the file says anything of openings.
        assert!(has_openings(&rules.file));
        assert!(!has_openings(&RulesFile::default()));
    }

    #[test]
    fn mask_paste_and_tenting_read_write_and_are_judged() {
        use super::*;
        let text = r#"{"format":3,"kind":"ryueda.board-rules","defaults":{"via_mask":"untented","mask_sliver_min_nm":120000},"scoped":{"tc":{"priority":4,"scope":{"part":"J9"},"set":{"paste":{"none":true},"mask":{"expansion_nm":-10000}}},"fine":{"priority":2,"scope":{"footprint":"QFN*"},"set":{"paste":{"ratio_ppm":-100000}}}}}"#;
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        let mut body = v.clone();
        body.as_object_mut().unwrap().remove("format");
        body.as_object_mut().unwrap().remove("kind");
        let f: RulesFile = serde_json::from_value(body).unwrap();
        assert_eq!(f.defaults.via_mask, Some(ViaMask::Untented));
        let tc = &f.scoped[&Id::parse("tc", "rule").unwrap()].set;
        assert_eq!(tc.paste.unwrap().none, Some(true));
        assert_eq!(tc.mask.unwrap().expansion_nm, Some(-10_000));
        // It writes back as it read.
        let back = serde_json::to_value(&f).unwrap();
        assert_eq!(back["defaults"]["via_mask"], "untented");
        // Format 3: a 2 reader can't hold them, defaults alone included.
        let only =
            serde_json::json!({"kind": "ryueda.board-rules", "defaults": {"via_mask": "plugged"}});
        assert_eq!(crate::conn::format_of("ryueda.board-rules", &only), 3);
        // Under the preset's bridge, an expansion past 10 mm, a ratio past
        // a whole pad: faults at their pointers.
        let bad: RulesFile = serde_json::from_str(r#"{"defaults":{"mask_sliver_min_nm":50000,"paste":{"ratio_ppm":-1500000},"mask":{"expansion_nm":20000000}}}"#).unwrap();
        let faults = judge(&bad, &crate::board::preset::JLC_2L, &BTreeSet::new(), 2);
        let ptrs: Vec<String> = faults
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        assert_eq!(
            ptrs,
            [
                "/defaults/mask_sliver_min_nm",
                "/defaults/mask/expansion_nm",
                "/defaults/paste/ratio_ppm"
            ],
            "{faults:?}"
        );
    }

    #[test]
    fn the_new_codes_waive_by_their_measurement() {
        use super::*;
        use serde_json::json;
        assert_eq!(
            measurement(Code::DrcSameNetSpacing, &json!({"distance_nm": 60000})),
            Some((60_000, false))
        );
        // drc_via_in_pad (3p2.A's, 16.A's) has none: its waiver holds while
        // the finding exists.
    }

    #[test]
    fn spacing_keys_are_judged() {
        use super::*;
        use serde_json::json;
        let p = &crate::board::preset::JLC_2L;
        let f: RulesFile = serde_json::from_value(json!({"defaults": {
            "clearance_by": {"via/smd_pad": 200000, "smd_pad/via": 50000, "hole/via": 300000},
            "same_net": {"pour/via": 100000, "smd_pad/via": -1},
            "via_in_pad": "filled"
        }}))
        .unwrap();
        let faults = judge(&f, p, &BTreeSet::new(), 2);
        let at: BTreeSet<String> = faults
            .iter()
            .map(|x| x.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        for want in [
            "/defaults/clearance_by/via/smd_pad", // not in order: smd_pad/via
            "/defaults/clearance_by/smd_pad/via", // under the preset's clearance
            "/defaults/clearance_by/hole/via",    // not a spacing kind
            "/defaults/same_net/pour/via",        // not a same-net key
            "/defaults/same_net/smd_pad/via",     // negative
            "/defaults/via_in_pad",               // jlc-2l fills none
        ] {
            assert!(at.contains(want), "{want} in {at:?}");
        }
    }

    #[test]
    fn same_net_and_via_in_pad_resolve_with_preset_defaults() {
        use super::*;
        use crate::query::{Kind, Subject};
        use serde_json::json;
        let f: RulesFile = serde_json::from_value(json!({
            "scoped": {"ep": {"priority": 1, "scope": {"part": "U1"}, "set": {"via_in_pad": "filled"}}}
        }))
        .unwrap();
        let r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L),
            Some(f),
            BTreeMap::new(),
        );
        let via = Subject {
            kind: Some(Kind::Via),
            layer: Some("top"),
            ..r.subject_net(Some("gnd"))
        };
        let pad = Subject {
            kind: Some(Kind::SmdPad),
            layer: Some("top"),
            part: Some("C1"),
            ..r.subject_net(Some("gnd"))
        };
        assert_eq!(
            r.same_net_need(&via, &pad),
            Some(Resolved {
                value: 100_000,
                source: "preset:jlc-4l".into()
            })
        );
        let track = Subject {
            kind: Some(Kind::Track),
            ..via
        };
        assert_eq!(r.same_net_need(&track, &pad), None, "no default");
        assert_eq!(
            r.via_in_pad_of(&pad),
            (ViaInPad::Filled, "preset:jlc-4l".to_owned())
        );
        let r2 = Rules::plain(&crate::board::preset::JLC_2L);
        assert_eq!(
            r2.via_in_pad_of(&r2.subject_net(Some("gnd"))).0,
            ViaInPad::Forbidden
        );
        let ep = Subject {
            part: Some("U1"),
            ..pad
        };
        assert_eq!(
            r.via_in_pad_of(&ep),
            (ViaInPad::Filled, "rule:ep".to_owned())
        );
    }

    #[test]
    fn a_pair_rule_sets_a_pair_exactly_and_sides_only_raise() {
        use crate::query::{Kind, Subject};
        use serde_json::json;
        let f: RulesFile = serde_json::from_value(json!({
            "defaults": {"clearance_nm": 150000},
            "scoped": {
                "bga": {"priority": 9, "scope": {"part": "U1"}, "scope2": {"everything": true}, "set": {"clearance_nm": 100000}},
                "vp": {"priority": 3, "scope": {"kind": "via"}, "set": {"clearance_by": {"smd_pad/via": 250000}}},
                "pc": {"priority": 2, "scope": {"class": "power"}, "scope2": {"class": "signal"}, "set": {"clearance_nm": 500000}}
            }
        }))
        .unwrap();
        let r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            Some(f),
            [
                ("vcc".to_owned(), Id::parse("power", "class").unwrap()),
                ("sda".to_owned(), Id::parse("signal", "class").unwrap()),
            ]
            .into(),
        );
        let pad_u1 = Subject {
            kind: Some(Kind::SmdPad),
            part: Some("U1"),
            layer: Some("top"),
            ..r.subject_net(Some("sda"))
        };
        let track = Subject {
            kind: Some(Kind::Track),
            layer: Some("top"),
            ..r.subject_net(Some("gnd"))
        };
        // The pair rule lowers U1's pairs under the board's 150 µm.
        assert_eq!(
            r.pair_need(&pad_u1, &track),
            Resolved {
                value: 100_000,
                source: "rule:bga".into()
            }
        );
        assert_eq!(
            r.pair_need(&track, &pad_u1).source,
            "rule:bga",
            "either way round"
        );
        // A via beside another part's SMD pad: its side's matrix entry raises.
        let pad_r1 = Subject {
            part: Some("R1"),
            ..pad_u1
        };
        let via = Subject {
            kind: Some(Kind::Via),
            layer: Some("top"),
            ..r.subject_net(Some("gnd"))
        };
        assert_eq!(
            r.pair_need(&via, &pad_r1),
            Resolved {
                value: 250_000,
                source: "rule:vp".into()
            }
        );
        // A track by that pad: the board's.
        assert_eq!(r.pair_need(&track, &pad_r1).value, 150_000);
        // Class to class.
        let vcc = Subject {
            kind: Some(Kind::Track),
            layer: Some("top"),
            ..r.subject_net(Some("vcc"))
        };
        let sda = Subject {
            kind: Some(Kind::Track),
            layer: Some("top"),
            ..r.subject_net(Some("sda"))
        };
        assert_eq!(r.pair_need(&vcc, &sda).value, 500_000);
        // A pair rule never goes under the preset's floor.
        assert!(r.pair_need(&pad_u1, &track).value >= crate::board::preset::JLC_2L.clearance_nm);
    }

    #[test]
    fn a_scoped_rule_wins_field_by_field_over_classes_and_defaults() {
        use crate::query::{Kind, Subject};
        use serde_json::json;
        let f: RulesFile = serde_json::from_value(json!({
            "defaults": {"clearance_nm": 150000, "track_width_nm": 200000},
            "classes": {"power": {"clearance_nm": 300000}},
            "scoped": {
                "low": {"priority": 1, "scope": {"net": "vcc"}, "set": {"clearance_nm": 120000}},
                "high": {"priority": 9, "scope": {"all": [{"net": "vcc"}, {"layer": ["top"]}]}, "set": {"clearance_nm": 400000}},
                "vias": {"priority": 5, "scope": {"kind": "via"}, "set": {"track_width_nm": 0}}
            }
        }))
        .unwrap();
        let r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_2L),
            Some(f),
            [("vcc".to_owned(), Id::parse("power", "class").unwrap())].into(),
        );
        // A net-only lookup can't see the layer: `high` is unknown, `low` holds.
        assert_eq!(
            r.clearance(Some("vcc")),
            Resolved {
                value: 120_000,
                source: "rule:low".into()
            }
        );
        let top = Subject {
            kind: Some(Kind::Track),
            layer: Some("top"),
            ..r.subject_net(Some("vcc"))
        };
        assert_eq!(
            r.clearance_for(&top),
            Resolved {
                value: 400_000,
                source: "rule:high".into()
            }
        );
        let bottom = Subject {
            layer: Some("bottom"),
            ..top
        };
        assert_eq!(r.clearance_for(&bottom).source, "rule:low");
        // A field no scoped rule sets falls through to the board.
        assert_eq!(
            r.track_width_min(Some("vcc")),
            Resolved {
                value: 200_000,
                source: "board".into()
            }
        );
        // Without scoped rules, nothing changes: the class's.
        let gnd = r.clearance(Some("gnd"));
        assert_eq!(
            gnd,
            Resolved {
                value: 150_000,
                source: "board".into()
            }
        );
    }

    #[test]
    fn scoped_rules_and_severities_are_judged() {
        use serde_json::json;
        let p = &crate::board::preset::JLC_2L;
        let classes: BTreeSet<Id> = [Id::parse("power", "class").unwrap()].into();
        let f: RulesFile = serde_json::from_value(json!({
            "scoped": {
                "a": {"priority": 1, "scope": {"class": "ghost"}, "set": {"clearance_nm": 200000}},
                "b": {"priority": 1, "scope": {"layer": ["in3"]}, "set": {"clearance_nm": 50000}},
                "c": {"priority": 2, "scope": {"everything": true}, "set": {"length": {"max_nm": 1}}},
                "d": {"priority": 3, "scope": {"kind": "via"}, "scope2": {"kind": "smd_pad"}, "set": {"track_width_nm": 200000}},
                "e": {"priority": 4, "scope": {"net": ""}, "set": {"clearance_nm": 200000}}
            },
            "severity": {"net_short": "warning", "no_such_code": "off", "drc_keepout": "warning", "pi_ir_drop": "off"}
        }))
        .unwrap();
        let faults = judge(&f, p, &classes, 2);
        let at: Vec<(String, String)> = faults
            .iter()
            .map(|x| {
                (
                    json!(x.error.code).as_str().unwrap().to_owned(),
                    x.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        for want in [
            ("board_class_not_found", "/scoped/a/scope"),
            ("board_layer_not_found", "/scoped/b/scope"),
            ("rule_below_preset", "/scoped/b/set/clearance_nm"),
            ("invalid_document", "/scoped/b/priority"),
            ("invalid_document", "/scoped/c/set/length"),
            ("invalid_document", "/scoped/d/set/track_width_nm"),
            ("invalid_document", "/scoped/e/scope"),
            ("invalid_document", "/severity/net_short"),
            ("invalid_document", "/severity/no_such_code"),
            ("invalid_document", "/severity/pi_ir_drop"),
        ] {
            assert!(
                at.contains(&(want.0.into(), want.1.into())),
                "{want:?} in {at:?}"
            );
        }
        assert_eq!(at.len(), 10, "{at:?}");
    }

    #[test]
    fn scoped_rules_and_severities_are_format_3_and_round_trip() {
        let text = r#"{"format":3,"kind":"ryueda.board-rules","scoped":{"fine":{"priority":10,"scope":{"part":"U1"},"set":{"clearance_nm":90000}},"vp":{"label":"via to pad","priority":5,"scope":{"kind":"via"},"scope2":{"kind":"smd_pad"},"set":{"clearance_nm":200000}}},"severity":{"silk_ref_overlap":"off","drc_keepout":"warning"}}"#;
        let f: RulesFile =
            crate::doc::read(text.as_bytes(), "r.json", crate::board::RULES_KIND, FORMAT).unwrap();
        assert_eq!(f.scoped.len(), 2);
        assert_eq!(
            f.scoped[&Id::parse("vp", "rule").unwrap()].scope2,
            Some(serde_json::from_str(r#"{"kind":"smd_pad"}"#).unwrap())
        );
        assert_eq!(f.severity["silk_ref_overlap"], Level::Off);
        let back = crate::doc::to_string(&f, crate::board::RULES_KIND, 3);
        // Canonical: the same value, and reading it again gives the file.
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&back).unwrap(),
            serde_json::from_str::<serde_json::Value>(text).unwrap()
        );
        let again: RulesFile =
            crate::doc::read(back.as_bytes(), "r.json", crate::board::RULES_KIND, FORMAT).unwrap();
        assert_eq!(again, f);
        let v = serde_json::to_value(&f).unwrap();
        assert_eq!(crate::conn::format_of(crate::board::RULES_KIND, &v), 3);
        let only_sev = serde_json::json!({"severity": {"drc_keepout": "warning"}});
        assert_eq!(
            crate::conn::format_of(crate::board::RULES_KIND, &only_sev),
            3
        );
    }

    use super::*;
    use crate::board::preset::JLC_2L;
    use std::collections::BTreeSet;

    /// ryueda 16.C: a pair rule holds a connection and a plane's
    /// clearance besides clearances, and nothing else.
    #[test]
    fn a_pair_rule_may_hold_a_connection_and_a_planes_clearance() {
        let set = RuleSet {
            clearance_nm: Some(1),
            connect: Some(ConnectRule::default()),
            plane_clearance_nm: Some(2),
            track_width_nm: Some(3),
            ..RuleSet::default()
        };
        assert_eq!(not_pairwise(&set), vec!["track_width_nm".to_owned()]);
    }

    /// ryueda 16.C: a split's severity: the net's scoped rule, its class,
    /// the board; with nothing said, an error on a net with an impedance
    /// target and a warning otherwise.
    #[test]
    fn return_path_severity_resolves() {
        use crate::fault::Severity;
        let r = controlled();
        assert_eq!(
            r.return_path_of(&r.subject_net(Some("sig"))),
            Some((Severity::Error, "ryueda".into()))
        );
        assert_eq!(
            r.return_path_of(&r.subject_net(Some("led"))),
            Some((Severity::Warning, "ryueda".into()))
        );
        let file: RulesFile = serde_json::from_str(
            r#"{"classes":{"slow":{"return_path":"off"}},
                "defaults":{"return_path":"error"},
                "scoped":{"clk":{"priority":1,"scope":{"net":"sig"},"set":{"return_path":"warning"}}}}"#,
        )
        .unwrap();
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(file),
            BTreeMap::from([("led".to_owned(), Id::parse("slow", "class").unwrap())]),
        );
        r.target_of.insert("sig".into(), 50_000);
        assert_eq!(r.return_path_of(&r.subject_net(Some("led"))), None);
        assert_eq!(
            r.return_path_of(&r.subject_net(Some("sig"))),
            Some((Severity::Warning, "rule:clk".into()))
        );
        assert_eq!(
            r.return_path_of(&r.subject_net(Some("x"))),
            Some((Severity::Error, "board".into()))
        );
        assert_eq!(
            r.return_stitch_max_of(&r.subject_net(Some("sig"))),
            2_000_000
        );
        // The stitch distance by the same levels (review of 16.C): the
        // track's scoped rule, its class, the board, else 2 mm.
        let file: RulesFile = serde_json::from_str(
            r#"{"classes":{"slow":{"return_stitch_max_nm":3000000}},
                "defaults":{"return_stitch_max_nm":1000000},
                "scoped":{"clk":{"priority":1,"scope":{"net":"sig"},"set":{"return_stitch_max_nm":500000}}}}"#,
        )
        .unwrap();
        let r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            Some(file),
            BTreeMap::from([("led".to_owned(), Id::parse("slow", "class").unwrap())]),
        );
        assert_eq!(
            r.return_stitch_max_of(&r.subject_net(Some("led"))),
            3_000_000
        );
        assert_eq!(r.return_stitch_max_of(&r.subject_net(Some("sig"))), 500_000);
        assert_eq!(r.return_stitch_max_of(&r.subject_net(Some("x"))), 1_000_000);
    }

    fn controlled() -> Rules {
        let mut r = Rules::from_parts(
            std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
            None,
            BTreeMap::new(),
        );
        r.target_of.insert("sig".into(), 50_000);
        r.target_of.insert("dp".into(), 100_000);
        r.target_of.insert("dn".into(), 100_000);
        r.pair_of
            .insert("dp".into(), ("dn".into(), crate::conn::Polarity::P));
        r.pair_of
            .insert("dn".into(), ("dp".into(), crate::conn::Polarity::N));
        r
    }

    fn stack() -> super::super::stackup::Stackup {
        crate::board::preset::jlc_4l_stackup()
    }

    #[test]
    fn a_rails_pi_rules_take_its_class_over_the_board_and_defaults_under_both() {
        let power = Id::parse("power", "class").unwrap();
        let mut file = RulesFile::default();
        file.defaults.pi = Some(PiRule {
            sources: vec!["L1/2".into()],
            loads: vec!["J4/2".into()],
            drop_max_ppm: Some(10_000),
            ..PiRule::default()
        });
        file.classes.insert(
            power.clone(),
            RuleSet {
                pi: Some(PiRule {
                    loads: vec!["U1/2=1 A".into()],
                    temperature_mc: Some(40_000),
                    ..PiRule::default()
                }),
                ..RuleSet::default()
            },
        );
        let class_of = BTreeMap::from([("rail:v5v".to_owned(), power)]);
        let r = Rules::from_parts(
            std::sync::Arc::new(JLC_2L.clone()),
            Some(file.clone()),
            class_of,
        );
        let v5 = r.pi_of("rail:v5v");
        assert_eq!(
            (v5.sources, v5.loads),
            (vec!["L1/2".to_owned()], vec!["U1/2=1 A".to_owned()])
        );
        assert_eq!(
            (
                v5.drop_max_ppm,
                v5.temperature_mc,
                v5.rise_max_mc,
                v5.decoupling_loop_max_nm
            ),
            (10_000, 40_000, 10_000, 10_000_000)
        );
        let v3 = r.pi_of("rail:v3v3");
        assert_eq!(
            (v3.loads, v3.temperature_mc, v3.drop_max_ppm),
            (vec!["J4/2".to_owned()], 20_000, 10_000)
        );
        // A file with `pi` is format 2; one without stays 1.
        let v = serde_json::to_value(&file).unwrap();
        assert_eq!(crate::conn::format_of(crate::board::RULES_KIND, &v), 2);
        file.defaults.pi = None;
        file.classes.clear();
        let v = serde_json::to_value(&file).unwrap();
        assert_eq!(crate::conn::format_of(crate::board::RULES_KIND, &v), 1);
    }

    #[test]
    fn a_fanout_rule_takes_the_layer_then_the_class_then_the_board_field_by_field() {
        let fine = Id::parse("fine", "class").unwrap();
        let mut file = RulesFile::default();
        file.defaults.fanout = Some(FanoutRule {
            direction: Some(FanoutDirection::Out),
            stub_max_nm: Some(1_000_000),
            ..FanoutRule::default()
        });
        file.classes.insert(
            fine.clone(),
            RuleSet {
                fanout: Some(FanoutRule {
                    stub_max_nm: Some(500_000),
                    ..FanoutRule::default()
                }),
                layers: BTreeMap::from([(
                    "bottom".to_owned(),
                    LayerRule {
                        fanout: Some(FanoutRule {
                            pads: Some(FanoutPads::All),
                            ..FanoutRule::default()
                        }),
                        ..LayerRule::default()
                    },
                )]),
                ..RuleSet::default()
            },
        );
        let class_of = BTreeMap::from([("qspi_sd0".to_owned(), fine)]);
        let mut r = Rules::from_parts(
            std::sync::Arc::new(JLC_2L.clone()),
            Some(file.clone()),
            class_of,
        );
        r.copper = 4;
        let top = r.fanout_on(Some("qspi_sd0"), 0);
        assert_eq!(
            (top.direction, top.stub_max_nm, top.pads),
            (FanoutDirection::Out, 500_000, FanoutPads::Smd)
        );
        let bottom = r.fanout_on(Some("qspi_sd0"), 3);
        assert_eq!(bottom.pads, FanoutPads::All);
        assert_eq!(bottom.stub_max_nm, 500_000);
        // A net without a class: the board's, then the defaults.
        let other = r.fanout_on(Some("other"), 0);
        assert_eq!(
            (other.direction, other.stub_max_nm, other.pads),
            (FanoutDirection::Out, 1_000_000, FanoutPads::Smd)
        );
        let plain = Rules::plain(&JLC_2L).fanout_on(None, 0);
        assert_eq!(
            (plain.direction, plain.stub_max_nm, plain.pads),
            (FanoutDirection::Pattern, FANOUT_STUB_NM, FanoutPads::Smd)
        );
        // A file with `fanout` is format 3, a class layer's too.
        let v = serde_json::to_value(&file).unwrap();
        assert_eq!(crate::conn::format_of(crate::board::RULES_KIND, &v), 3);
        file.defaults.fanout = None;
        file.classes.values_mut().for_each(|c| c.fanout = None);
        let v = serde_json::to_value(&file).unwrap();
        assert_eq!(crate::conn::format_of(crate::board::RULES_KIND, &v), 3);
        file.classes.clear();
        let v = serde_json::to_value(&file).unwrap();
        assert_eq!(crate::conn::format_of(crate::board::RULES_KIND, &v), 1);
    }

    #[test]
    fn a_fanouts_stub_max_is_positive() {
        let mut file = RulesFile::default();
        file.defaults.fanout = Some(FanoutRule {
            stub_max_nm: Some(0),
            ..FanoutRule::default()
        });
        let f = judge(&file, &JLC_2L, &BTreeSet::new(), 2);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(
            f[0].error.details["pointer"],
            "/defaults/fanout/stub_max_nm"
        );
    }

    /// #2385: every level in turn, highest first, each taken away for the
    /// next to be used.
    #[test]
    fn a_tracks_least_width_goes_by_level_and_a_pairs_before_the_plain() {
        let hs = Id::parse("hs", "class").unwrap();
        let mut file: RulesFile = serde_json::from_value(serde_json::json!({
            "defaults": {
                "track_width_nm": 210_000, "pair": {"width_nm": 220_000},
                "layers": {"top": {"track_width_nm": 230_000, "pair": {"width_nm": 240_000}}}
            },
            "classes": {"hs": {
                "track_width_nm": 250_000, "pair": {"width_nm": 260_000},
                "layers": {"top": {"track_width_nm": 270_000, "pair": {"width_nm": 280_000}}}
            }},
            "scoped": {"r": {"priority": 1, "scope": {"kind": "track"},
                             "set": {"track_width_nm": 290_000, "pair": {"width_nm": 300_000}}}}
        }))
        .unwrap();
        let mut seen = [Vec::new(), Vec::new(), Vec::new()];
        type Take = fn(&mut RulesFile);
        let takes: [Take; 10] = [
            |f| f.scoped.values_mut().next().unwrap().set.pair = None,
            |f| f.scoped.clear(),
            |f| set_of(f, true).layers.get_mut("top").unwrap().pair = None,
            |f| set_of(f, true).pair = None,
            |f| set_of(f, true).layers.clear(),
            |f| set_of(f, true).track_width_nm = None,
            |f| set_of(f, false).layers.get_mut("top").unwrap().pair = None,
            |f| set_of(f, false).pair = None,
            |f| set_of(f, false).layers.clear(),
            |f| set_of(f, false).track_width_nm = None,
        ];
        fn set_of(f: &mut RulesFile, class: bool) -> &mut RuleSet {
            if class {
                f.classes.values_mut().next().unwrap()
            } else {
                &mut f.defaults
            }
        }
        for k in 0..=takes.len() {
            let mut r = Rules::from_parts(
                std::sync::Arc::new(crate::board::preset::JLC_4L.clone()),
                Some(file.clone()),
                ["dp", "dn", "sig"]
                    .map(|n| (n.to_owned(), hs.clone()))
                    .into(),
            );
            for (a, b, p) in [
                ("dp", "dn", crate::conn::Polarity::P),
                ("dn", "dp", crate::conn::Polarity::N),
            ] {
                r.pair_of.insert(a.into(), (b.into(), p));
            }
            assert_eq!(r.has_width_rules(), k < takes.len());
            for (seen, (net, layer)) in
                seen.iter_mut()
                    .zip([("dp", "top"), ("sig", "top"), ("dp", "bottom")])
            {
                let s = r.subject_object(
                    Some(net),
                    crate::query::Kind::Track,
                    On::One(layer),
                    None,
                    "board/b:track/t",
                );
                let w = r.track_width_min_for(&s);
                seen.push(format!("{} {}", w.value / 1000, w.source));
                // What the commands draw is never under what DRC asks.
                if net == "dp" {
                    let l = if layer == "top" { 0 } else { 3 };
                    assert!(r.pair_on("dp", l).width.value >= w.value, "{k}: {w:?}");
                }
                // Half of a pair on its own too.
                let l = if layer == "top" { 0 } else { 3 };
                let own = r.track_width_on(Some(net), l);
                assert!(own.value >= w.value, "{k}: {own:?} {w:?}");
                // A width under the least everywhere is refused before any
                // search; one the net may take somewhere never is, nor any
                // while a scoped rule could allow it.
                let least = (0..4).map(|l| r.least_on(Some(net), l).value).min();
                let least = least.unwrap();
                assert!(r.too_narrow_for(net, least, l).is_none(), "{k}");
                let no = r.too_narrow_for(net, least - 1, l);
                assert_eq!(no.is_some(), r.file.scoped.is_empty(), "{k}: {no:?}");
            }
            if let Some(take) = takes.get(k) {
                take(&mut file);
            }
        }
        for s in &mut seen {
            s.dedup();
        }
        let floor = format!(
            "{} preset:{}",
            crate::board::preset::JLC_4L.track_width_min_nm / 1000,
            crate::board::preset::JLC_4L.name
        );
        assert_eq!(
            seen[0],
            [
                "300 rule:r pair.width",
                "290 rule:r",
                "280 class:hs layers.top.pair.width",
                "260 class:hs pair.width",
                "270 class:hs layers.top.track_width",
                "250 class:hs",
                "240 board layers.top.pair.width",
                "220 board pair.width",
                "230 board layers.top.track_width",
                "210 board",
                &floor
            ]
        );
        assert_eq!(
            seen[1],
            [
                "290 rule:r",
                "270 class:hs layers.top.track_width",
                "250 class:hs",
                "230 board layers.top.track_width",
                "210 board",
                &floor
            ]
        );
        assert_eq!(
            seen[2],
            [
                "300 rule:r pair.width",
                "290 rule:r",
                "260 class:hs pair.width",
                "250 class:hs",
                "220 board pair.width",
                "210 board",
                &floor
            ]
        );
    }

    /// A width the solve draws past isn't judged (#2385): the board's on a
    /// layer for a single net, and a pair's set width at a set gap.
    #[test]
    fn a_solved_width_isnt_judged_by_what_it_outranks() {
        let mut r = controlled();
        r.target_of.insert("dp".into(), 90_000);
        r.target_of.insert("dn".into(), 90_000);
        r.file = serde_json::from_value(serde_json::json!({"defaults": {
            "pair": {"width_nm": 600_000, "gap_nm": 150_000},
            "layers": {"top": {"track_width_nm": 700_000}}
        }}))
        .unwrap();
        let r = r.with_stackup(&stack());
        for net in ["sig", "dp", "dn"] {
            let s = r.subject_object(
                Some(net),
                crate::query::Kind::Track,
                On::One("top"),
                None,
                "board/b:track/t",
            );
            let least = r.track_width_min_for(&s);
            assert!(least.source.starts_with("preset:"), "{net}: {least:?}");
        }
        let s = r.subject_object(
            Some("other"),
            crate::query::Kind::Track,
            On::One("top"),
            None,
            "board/b:track/t",
        );
        assert_eq!(r.track_width_min_for(&s).value, 700_000);
    }

    #[test]
    fn a_controlled_nets_width_is_solved_per_layer() {
        let r = controlled().with_stackup(&stack());
        let top = r.track_width_on(Some("sig"), 0);
        // Coated (#1246): 358,928 nm by the formula (Python, 2026-11-30).
        assert_eq!(top.value, 359_000);
        assert_eq!(top.source, "impedance:coated-microstrip");
        assert_eq!(
            r.track_width_on(Some("sig"), 1).source,
            "impedance:offset-stripline"
        );
        // An uncontrolled net keeps the rules' width.
        assert_eq!(
            r.track_width_on(Some("other"), 0),
            r.track_width_default(Some("other"))
        );
    }

    #[test]
    fn a_set_pair_width_the_solve_overrides_is_listed() {
        // A gap and a width both set at 90 Ω: the width is solved at the
        // gap (294 µm), and the set 200 µm gives way, once per pair.
        let mut r = controlled();
        r.target_of.insert("dp".into(), 90_000);
        r.file.defaults.pair = Some(PairRule {
            gap_nm: Some(150_000),
            width_nm: Some(200_000),
            ..Default::default()
        });
        let r = r.with_stackup(&stack());
        let o = r.overridden();
        assert!(!o.is_empty(), "{o:?}");
        assert!(o.iter().all(|x| x.net == "dp"), "{o:?}");
        let top = o.iter().find(|x| x.layer == 0).expect("top");
        assert_eq!((top.set, top.used), (200_000, 294_000));
        assert_eq!(top.source, "impedance:coupled-coated-microstrip");
        assert!(r.width_overridden("dn", 0).is_some(), "either half");
    }

    #[test]
    fn a_pair_width_the_solve_keeps_is_not() {
        // A width alone: the gap is solved at it, and the width holds.
        let mut r = controlled();
        r.file.defaults.pair = Some(PairRule {
            width_nm: Some(200_000),
            ..Default::default()
        });
        let r = r.with_stackup(&stack());
        assert!(r.overridden().is_empty());
        assert!(r.width_overridden("dp", 0).is_none());
    }

    #[test]
    fn board_default_layer_pair_rules_are_judged() {
        // ryueda 15.E (#1576): the board's defaults hold a layer's pair
        // rules; an unclassed pair takes them, and a class's own value,
        // on the layer or not, outranks them.
        let layer = |w: i64| LayerRule {
            pair: Some(LayerPair {
                width_nm: Some(w),
                gap_nm: Some(150_000),
            }),
            ..Default::default()
        };
        let mut out = Vec::new();
        let mut defaults = RuleSet::default();
        defaults.layers.insert("top".into(), layer(250_000));
        judge_set(
            &defaults,
            &crate::board::preset::JLC_4L,
            "defaults",
            false,
            &mut out,
        );
        assert!(out.is_empty(), "{out:?}");
        let mut r = controlled();
        r.file.defaults = defaults;
        let w = r.pair_width_rule(Some("dp"), 0).expect("top");
        assert_eq!((w.value, w.source.as_str()), (250_000, "board"));
        assert!(r.pair_width_rule(Some("dp"), 3).is_none(), "bottom unset");
        let fast = Id::parse("fast", "class").unwrap();
        r.class_of.insert("dp".into(), fast.clone());
        let mut class = RuleSet::default();
        class.layers.insert("top".into(), layer(300_000));
        r.file.classes.insert(fast.clone(), class);
        let w = r.pair_width_rule(Some("dp"), 0).unwrap();
        assert_eq!((w.value, w.source.as_str()), (300_000, "class:fast"));
        let class = RuleSet {
            pair: Some(PairRule {
                width_nm: Some(220_000),
                ..Default::default()
            }),
            ..Default::default()
        };
        r.file.classes.insert(fast, class);
        let w = r.pair_width_rule(Some("dp"), 0).unwrap();
        assert_eq!((w.value, w.source.as_str()), (220_000, "class:fast"));
        // The gap the class doesn't set is still the board's layer's.
        let g = r.pair_gap_rule(Some("dp"), 0).unwrap();
        assert_eq!((g.value, g.source.as_str()), (150_000, "board"));
    }

    #[test]
    fn a_pairs_width_is_solved_at_its_gap_else_its_gap_at_its_width() {
        let r = controlled().with_stackup(&stack());
        // No pair rules: the width held at the track width (jlc-4l's
        // 0.2 mm), the gap solved: 100 Ω lies between 97.8 Ω at the 90 µm
        // floor and 108.1 Ω at 150 µm.
        let p = r.pair_on("dp", 0);
        assert_eq!(p.width.value, 200_000);
        assert_eq!(p.gap.source, "impedance:coupled-coated-microstrip");
        assert!((90_000..150_000).contains(&p.gap.value), "{p:?}");
        assert!(p.judged_gap);
        // 90 Ω at 0.2 mm would need a gap under the floor: unreachable,
        // and the pair keeps the clearance, its gap not judged.
        let mut low = controlled();
        low.target_of.insert("dp".into(), 90_000);
        let low = low.with_stackup(&stack());
        assert!(matches!(
            low.solved[&("dp".to_owned(), 0)],
            Solved::Unreachable { at_nm: 90_000, .. }
        ));
        let p = low.pair_on("dp", 0);
        assert_eq!(p.gap.value, 90_000);
        assert!(!p.judged_gap);
        // A gap rule: the width solved at it (294 µm at 150 µm coated,
        // #1246; 311 µm bare).
        let mut r2 = controlled();
        r2.target_of.insert("dp".into(), 90_000);
        r2.file.defaults.pair = Some(PairRule {
            gap_nm: Some(150_000),
            ..Default::default()
        });
        let r2 = r2.with_stackup(&stack());
        let p = r2.pair_on("dp", 0);
        assert_eq!((p.gap.value, p.gap.source.as_str()), (150_000, "board"));
        assert_eq!(
            (p.width.value, p.width.source.as_str()),
            (294_000, "impedance:coupled-coated-microstrip")
        );
        assert_eq!(p.via_pitch.value, 600_000 + 150_000);
        assert!(p.uncoupled_max.is_none() && p.skew_max.is_none());
    }

    #[test]
    fn an_unreachable_solve_says_what_it_held_and_what_it_searched() {
        // #1284: 90 Ω at jlc-4l's 0.2 mm with no pair rule: the width held
        // at the preset's, the gap searched down to its 90 µm floor.
        let mut low = controlled();
        low.target_of.insert("dp".into(), 90_000);
        let low = low.with_stackup(&stack());
        let x = &low.solved[&("dp".to_owned(), 0)];
        let Solved::Unreachable {
            solved,
            held,
            at_nm,
            ..
        } = x
        else {
            panic!("unreachable: {x:?}")
        };
        assert_eq!((*solved, *at_nm), ("gap", 90_000));
        let held = held.as_ref().expect("the width it held");
        assert_eq!(
            (held.value, held.source.as_str()),
            (200_000, "preset:jlc-4l")
        );
        let j = x.to_json();
        assert_eq!(j["unreachable"]["solved"], "gap");
        assert_eq!(j["unreachable"]["held"], "width");
        assert_eq!(j["unreachable"]["held_nm"], 200_000);
        assert_eq!(j["unreachable"]["held_source"], "preset:jlc-4l");
        // A single net searches its width and holds nothing: 1 Ω is below
        // what even the widest track the solve tries gives.
        let mut one = controlled();
        one.target_of.insert("sig".into(), 1_000);
        let one = one.with_stackup(&stack());
        let x = &one.solved[&("sig".to_owned(), 0)];
        let Solved::Unreachable { solved, held, .. } = x else {
            panic!("unreachable: {x:?}")
        };
        assert_eq!((*solved, held), ("width", &None));
        assert!(x.to_json()["unreachable"].get("held").is_none());
    }

    #[test]
    fn a_class_layer_override_wins_over_the_solve() {
        let mut r = controlled();
        let rf = Id::parse("rf", "t").unwrap();
        r.class_of.insert("sig".into(), rf.clone());
        let mut set = RuleSet::default();
        set.layers.insert(
            "top".into(),
            LayerRule {
                track_width_nm: Some(400_000),
                ..LayerRule::default()
            },
        );
        r.file.classes.insert(rf, set);
        let r = r.with_stackup(&stack());
        assert_eq!(
            r.track_width_on(Some("sig"), 0),
            Resolved {
                value: 400_000,
                source: "class:rf".into()
            }
        );
        // Coated (#1246).
        assert_eq!(r.track_width_on(Some("sig"), 3).value, 359_000);
    }

    #[test]
    fn the_solve_wins_over_a_board_layer_width() {
        // 15.E's review: a board default's layer width ranks below a
        // controlled net's solve, as its plain width does; an
        // uncontrolled net takes it.
        let mut r = controlled();
        r.file.defaults.layers.insert(
            "top".into(),
            LayerRule {
                track_width_nm: Some(150_000),
                ..LayerRule::default()
            },
        );
        let r = r.with_stackup(&stack());
        let w = r.track_width_on(Some("sig"), 0);
        assert!(w.source.starts_with("impedance:"), "{w:?}");
        assert_ne!(w.value, 150_000);
        assert_eq!(
            r.track_width_on(Some("other"), 0),
            Resolved {
                value: 150_000,
                source: "board".into()
            }
        );
    }

    #[test]
    fn a_meanders_spacing_is_two_widths_or_the_width_and_clearance() {
        let r = Rules::plain(&crate::board::preset::JLC_4L);
        // jlc-4l's clearance is 90 µm: two widths of 200 µm hold it…
        assert_eq!(r.tune_of("a", 200_000).1.value, 400_000);
        // …two of 60 µm don't, so the width and the clearance.
        assert_eq!(r.tune_of("a", 60_000).1.value, 150_000);
    }

    #[test]
    fn a_board_without_targets_solves_nothing() {
        let r = Rules::plain(&crate::board::preset::JLC_4L).with_stackup(&stack());
        assert!(r.lines.is_empty() && r.solved.is_empty());
        assert_eq!(r.copper, 4);
        assert_eq!(r.impedance_tolerance(None).value, 100_000);
    }

    #[test]
    fn stage_8c_rules_read_write_and_judge() {
        use crate::board::preset::JLC_4L;
        let f: RulesFile = serde_json::from_value(serde_json::json!({
            "defaults": {"pair": {"gap_nm": 150000, "skew_max_nm": 100000}, "impedance_tolerance_ppm": 50000},
            "classes": {"usb": {
                "pair": {"width_nm": 200000, "uncoupled_max_nm": 2000000, "via_pitch_nm": 900000},
                "length": {"max_nm": 50000000, "match_nm": 1000000},
                "tune": {"amplitude_nm": 600000, "spacing_nm": 400000},
                "layers": {"top": {"track_width_nm": 300000, "pair": {"gap_nm": 140000}}}
            }}
        }))
        .unwrap();
        let back: RulesFile = serde_json::from_str(&serde_json::to_string(&f).unwrap()).unwrap();
        assert_eq!(back, f);
        let usb: BTreeSet<Id> = [Id::parse("usb", "t").unwrap()].into();
        assert!(
            judge(&f, &JLC_4L, &usb, 4).is_empty(),
            "{:?}",
            judge(&f, &JLC_4L, &usb, 4)
        );
        let bad: RulesFile = serde_json::from_value(serde_json::json!({
            // 15.E (#1576): the defaults may hold layers; a bad name is still a fault.
            "defaults": {"length": {"max_nm": 1}, "layers": {"middle": {"track_width_nm": 200000}}},
            "classes": {"usb": {
                "pair": {"gap_nm": 1000},
                "length": {"min_nm": 5, "max_nm": 4},
                "tune": {"amplitude_nm": 0},
                "layers": {"middle": {"track_width_nm": 200000}},
                "impedance_tolerance_ppm": 0
            }}
        }))
        .unwrap();
        let mut pointers: Vec<String> = judge(&bad, &JLC_4L, &usb, 4)
            .iter()
            .map(|f| f.error.details["pointer"].as_str().unwrap().to_owned())
            .collect();
        pointers.sort();
        assert_eq!(
            pointers,
            [
                "/classes/usb/impedance_tolerance_ppm",
                "/classes/usb/layers/middle",
                "/classes/usb/length",
                "/classes/usb/pair/gap_nm",
                "/classes/usb/tune/amplitude_nm",
                "/defaults/layers/middle",
                "/defaults/length",
            ]
        );
    }

    fn classes() -> BTreeSet<Id> {
        [Id::parse("power", "class").unwrap()].into_iter().collect()
    }

    #[test]
    fn a_rules_file_reads_and_writes_canonically() {
        let v = serde_json::json!({
            "defaults": {"clearance_nm": 150000, "via": {"drill_nm": 300000, "diameter_nm": 600000}},
            "classes": {"power": {"track_width_nm": 500000, "clearance_nm": 200000}},
            "waivers": {"0123456789abcdef": {"code": "drc_clearance", "refs": ["b:R1/1", "b:R2/1"],
                "reason": "measured", "by": "agent", "limit": 95000}}});
        let r: RulesFile = serde_json::from_value(v.clone()).unwrap();
        assert_eq!(serde_json::to_value(&r).unwrap(), v);
        assert!(
            serde_json::from_value::<RulesFile>(
                serde_json::json!({"defaults": {"clearence_nm": 1}})
            )
            .is_err()
        );
        assert_eq!(
            serde_json::to_value(RulesFile::default()).unwrap(),
            serde_json::json!({})
        );
    }

    #[test]
    fn component_spacing_resolves_by_pair_then_side_then_board() {
        use crate::query::Subject;
        let file: RulesFile = serde_json::from_value(serde_json::json!({
            "defaults": {"component_spacing": {"side_nm": 250000, "end_nm": 500000, "side_end_nm": 400000}},
            "part_classes": {"big": {"part": "U*"}},
            "scoped": {
                "big-small": {"priority": 5, "scope": {"part_class": "big"}, "scope2": {"everything": true},
                    "set": {"component_spacing": {"side_nm": 1000000, "end_nm": 1000000, "side_end_nm": 1000000, "vertical_nm": 2000000}}},
                "c": {"priority": 4, "scope": {"part": "C*"},
                    "set": {"component_spacing": {"side_nm": 600000, "end_nm": 100000, "side_end_nm": 100000}}}
            }
        }))
        .unwrap();
        let rules = Rules::from_parts(
            std::sync::Arc::new(JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        let big = vec!["big".to_owned()];
        let none: Vec<String> = vec![];
        let u = Subject {
            part: Some("U1"),
            part_classes: Some(&big),
            ..Default::default()
        };
        let r = Subject {
            part: Some("R1"),
            part_classes: Some(&none),
            ..Default::default()
        };
        let c = Subject {
            part: Some("C1"),
            part_classes: Some(&none),
            ..Default::default()
        };
        let need = |a: &Subject, b: &Subject, f| {
            let n = rules.spacing_need(a, b, f).unwrap();
            (n.value, n.source)
        };
        assert_eq!(need(&r, &r, Facing::End), (500000, "board".into()));
        assert_eq!(
            need(&u, &r, Facing::Side),
            (1000000, "rule:big-small".into())
        );
        assert_eq!(
            need(&r, &u, Facing::Side),
            (1000000, "rule:big-small".into())
        );
        assert_eq!(need(&r, &c, Facing::Side), (600000, "rule:c".into()));
        assert_eq!(need(&c, &r, Facing::End), (100000, "rule:c".into()));
        assert_eq!(rules.spacing_vertical(&u, &r), Some(2000000));
        assert_eq!(rules.spacing_vertical(&r, &r), None);
        // #1976 review: a part's own (single-scope) rule's height gap
        // applies, as its spacing does.
        let file: RulesFile = serde_json::from_value(serde_json::json!({
            "defaults": {"component_spacing": {"side_nm": 250000, "end_nm": 500000, "side_end_nm": 400000, "vertical_nm": 100000}},
            "scoped": {
                "u": {"priority": 4, "scope": {"part": "U*"},
                    "set": {"component_spacing": {"side_nm": 600000, "end_nm": 600000, "side_end_nm": 600000, "vertical_nm": 3000000}}},
                "c": {"priority": 3, "scope": {"part": "C*"},
                    "set": {"component_spacing": {"side_nm": 600000, "end_nm": 100000, "side_end_nm": 100000}}}
            }
        }))
        .unwrap();
        let single = Rules::from_parts(
            std::sync::Arc::new(JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        assert_eq!(single.spacing_vertical(&u, &r), Some(3000000));
        assert_eq!(single.spacing_vertical(&r, &u), Some(3000000));
        assert_eq!(
            single.spacing_vertical(&c, &r),
            None,
            "C's own rule sets no gap"
        );
        assert_eq!(single.spacing_vertical(&r, &r), Some(100000), "the board's");
        assert!(
            Rules::plain(&JLC_2L)
                .spacing_need(&r, &r, Facing::Side)
                .is_none(),
            "off until set"
        );
        let mut bad = RulesFile::default();
        bad.defaults.component_spacing = Some(ComponentSpacing {
            side_nm: -1,
            ..Default::default()
        });
        let f = judge(&bad, &JLC_2L, &classes(), 2);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(
            f[0].error.details["pointer"],
            "/defaults/component_spacing/side_nm"
        );
    }

    #[test]
    fn a_part_is_in_every_class_its_queries_match() {
        let file: RulesFile = serde_json::from_value(serde_json::json!({
            "part_classes": {
                "passives": {"any": [{"category": "resistor"}, {"category": "capacitor"}]},
                "r1": {"part": "R1"}
            },
            "scoped": {"wide": {"priority": 10, "scope": {"part_class": "passives"},
                "set": {"clearance_nm": 300000}}}
        }))
        .unwrap();
        let mut rules = Rules::from_parts(
            std::sync::Arc::new(JLC_2L.clone()),
            Some(file),
            BTreeMap::new(),
        );
        rules.parts.insert(
            "o1".into(),
            PartFacts {
                refdes: Some("R1".into()),
                category: Some("resistor".into()),
                ..Default::default()
            },
        );
        rules.parts.insert(
            "o2".into(),
            PartFacts {
                refdes: Some("U1".into()),
                category: Some("ic".into()),
                ..Default::default()
            },
        );
        rules.classify_parts();
        assert_eq!(rules.parts["o1"].classes, ["passives", "r1"]);
        assert!(rules.parts["o2"].classes.is_empty());
        let labels = rules.labels();
        let s = rules.subject_part("b:R1", crate::query::Kind::Pad, "b.top", &labels);
        assert_eq!(
            s.part_classes,
            Some(&["passives".to_owned(), "r1".to_owned()][..])
        );
    }

    #[test]
    fn a_scope_naming_an_unknown_part_class_is_refused() {
        let r: RulesFile = serde_json::from_value(serde_json::json!({
            "part_classes": {"fine": {"footprint": "QFN*"}, "bad": {"net": "GND"}},
            "scoped": {
                "x": {"priority": 1, "scope": {"part_class": "nope"}, "set": {"clearance_nm": 200000}},
                "y": {"priority": 2, "scope": {"any": [{"part_class": "fine"}, {"part_class": "ryueda-fine-pitch"}]},
                    "set": {"clearance_nm": 200000}}
            }
        }))
        .unwrap();
        let f = judge(&r, &JLC_2L, &classes(), 2);
        let got: Vec<(String, String)> = f
            .iter()
            .map(|x| {
                (
                    format!("{:?}", x.error.code),
                    x.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("InvalidDocument".to_owned(), "/part_classes/bad".to_owned()),
                ("PartClassNotFound".to_owned(), "/scoped/x/scope".to_owned()),
            ]
        );
        assert_eq!(f[1].error.details["part_class"], "nope");
    }

    #[test]
    fn values_under_the_floor_and_unknown_classes_are_faults() {
        let mut r = RulesFile::default();
        r.defaults.clearance_nm = Some(JLC_2L.clearance_nm - 1);
        r.defaults.via = Some(ViaRule {
            drill_nm: 100_000,
            diameter_nm: 600_000,
        });
        r.classes
            .insert(Id::parse("ghost", "class").unwrap(), RuleSet::default());
        r.classes.insert(
            Id::parse("power", "class").unwrap(),
            RuleSet {
                placement_grid_nm: Some(100_000),
                track_width_nm: Some(1),
                ..RuleSet::default()
            },
        );
        let f = judge(&r, &JLC_2L, &classes(), 2);
        let got: Vec<(String, String)> = f
            .iter()
            .map(|x| {
                (
                    format!("{:?}", x.error.code),
                    x.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            got,
            [
                ("RuleBelowPreset".into(), "/defaults/clearance_nm".into()),
                ("RuleBelowPreset".into(), "/defaults/via/drill_nm".into()),
                ("BoardClassNotFound".into(), "/classes/ghost".into()),
                (
                    "RuleBelowPreset".into(),
                    "/classes/power/track_width_nm".into()
                ),
                (
                    "InvalidDocument".into(),
                    "/classes/power/placement_grid_nm".into()
                ),
            ]
        );
        assert!(
            f[0].error
                .message
                .contains(&JLC_2L.clearance_nm.to_string()),
            "{}",
            f[0].error.message
        );
        let ok = RulesFile {
            defaults: RuleSet {
                clearance_nm: Some(JLC_2L.clearance_nm),
                ..RuleSet::default()
            },
            ..RulesFile::default()
        };
        assert!(judge(&ok, &JLC_2L, &classes(), 2).is_empty());
    }
    fn rules(file: Option<RulesFile>) -> Rules {
        let class_of: BTreeMap<String, Id> =
            [("rail:vin".to_owned(), Id::parse("power", "class").unwrap())]
                .into_iter()
                .collect();
        Rules::from_parts(std::sync::Arc::new(JLC_2L), file, class_of)
    }

    #[test]
    fn a_value_is_its_class_else_the_board_else_the_preset() {
        let r = rules(None);
        let c = r.clearance(Some("rail:vin"));
        assert_eq!(
            (c.value, c.source.as_str()),
            (JLC_2L.clearance_nm, "preset:jlc-2l")
        );
        let mut f = RulesFile::default();
        f.defaults.clearance_nm = Some(150_000);
        f.defaults.track_width_nm = Some(200_000);
        f.classes.insert(
            Id::parse("power", "class").unwrap(),
            RuleSet {
                clearance_nm: Some(250_000),
                ..RuleSet::default()
            },
        );
        let r = rules(Some(f));
        assert_eq!(r.clearance(Some("rail:vin")).value, 250_000);
        assert_eq!(r.clearance(Some("rail:vin")).source, "class:power");
        assert_eq!(r.clearance(Some("sda")).value, 150_000);
        assert_eq!(r.clearance(Some("sda")).source, "board");
        assert_eq!(r.clearance(None).source, "board");
        // The class sets no width: the board's.
        assert_eq!(r.track_width_min(Some("rail:vin")).source, "board");
        assert_eq!(r.track_width_default(Some("rail:vin")).value, 200_000);
        // With nothing set, the least width is the preset's minimum and the
        // drawn width its default.
        let r0 = rules(None);
        assert_eq!(
            r0.track_width_min(Some("sda")).value,
            JLC_2L.track_width_min_nm
        );
        assert_eq!(
            r0.track_width_default(Some("sda")).value,
            JLC_2L.default_track_width_nm
        );
        assert_eq!(r0.widest_clearance(), JLC_2L.clearance_nm);
        assert_eq!(r.widest_clearance(), 250_000);
    }

    #[test]
    fn a_pair_takes_the_larger_side() {
        let mut f = RulesFile::default();
        f.classes.insert(
            Id::parse("power", "class").unwrap(),
            RuleSet {
                clearance_nm: Some(250_000),
                ..RuleSet::default()
            },
        );
        let r = rules(Some(f));
        let p = r.pair_clearance(&["sda"], &["rail:vin"]);
        assert_eq!((p.value, p.source.as_str()), (250_000, "class:power"));
        let q = r.pair_clearance(&["sda"], &["scl"]);
        assert_eq!(q.source, "preset:jlc-2l");
        assert!(r.has_clearance_rules());
        assert!(!rules(None).has_clearance_rules());
    }

    #[test]
    fn the_json_lists_each_board_value_and_each_class() {
        let mut f = RulesFile::default();
        f.defaults.edge_clearance_nm = Some(300_000);
        f.classes.insert(
            Id::parse("power", "class").unwrap(),
            RuleSet {
                clearance_nm: Some(250_000),
                ..RuleSet::default()
            },
        );
        let v = rules(Some(f)).to_json();
        assert_eq!(
            v["board"]["edge_clearance_nm"],
            serde_json::json!({"value": 300000, "source": "board"})
        );
        assert_eq!(v["board"]["clearance_nm"]["source"], "preset:jlc-2l");
        assert_eq!(v["classes"]["power"]["clearance_nm"]["value"], 250000);
        assert_eq!(v["nets"]["rail:vin"], "power");
    }
    fn finding(
        code: Code,
        refs: &[&str],
        details: serde_json::Value,
    ) -> crate::board::drc::Finding {
        crate::board::drc::finding(
            code,
            crate::fault::Severity::Error,
            "b",
            refs.iter().map(|r| (*r).to_owned()).collect(),
            "m".into(),
            details,
        )
    }

    fn waiver(f: &crate::board::drc::Finding, limit: Option<i64>) -> (String, Waiver) {
        (
            f.id.clone(),
            Waiver {
                code: f.code,
                refs: f.refs.clone(),
                reason: "measured".into(),
                by: "agent".into(),
                limit,
            },
        )
    }

    #[test]
    fn a_waiver_holds_at_and_over_its_limit_and_not_under() {
        let gap = |d: i64| {
            finding(
                Code::DrcClearance,
                &["b:R1/1", "b:R2/1"],
                serde_json::json!({"distance_nm": d, "rule_nm": 100_000}),
            )
        };
        let waivers: BTreeMap<String, Waiver> =
            [waiver(&gap(90_000), Some(90_000))].into_iter().collect();
        for (d, waived) in [(95_000, true), (90_000, true), (89_999, false)] {
            let mut f = vec![gap(d)];
            let unused = apply_waivers(&mut f, &waivers, "b");
            assert!(unused.is_empty());
            assert_eq!(f[0].waived.is_some(), waived, "{d}");
            assert_eq!(f[0].is_error(), !waived, "{d}");
            if !waived {
                assert_eq!(f[0].details["waiver_exceeded"]["limit"], 90_000);
                assert_eq!(f[0].details["waiver_exceeded"]["code"], "waiver_exceeded");
            }
        }
    }

    #[test]
    fn stage_8c_findings_are_worse_past_their_bound() {
        // (code, details at the limit, a worse value, a better one, key).
        let cases = [
            (
                Code::DrcLength,
                serde_json::json!({"bound": "max"}),
                "length_nm",
                110,
                90,
            ),
            (
                Code::DrcLength,
                serde_json::json!({"bound": "min"}),
                "length_nm",
                90,
                110,
            ),
            (
                Code::DrcPairGap,
                serde_json::json!({"wide": true}),
                "gap_nm",
                110,
                90,
            ),
            (
                Code::DrcPairGap,
                serde_json::json!({"wide": false}),
                "gap_nm",
                90,
                110,
            ),
            (
                Code::DrcPairUncoupled,
                serde_json::json!({}),
                "uncoupled_nm",
                110,
                90,
            ),
            (Code::DrcPairSkew, serde_json::json!({}), "skew_nm", 110, 90),
            (
                Code::DrcImpedance,
                serde_json::json!({"high": true}),
                "impedance_mohm",
                110,
                90,
            ),
            (
                Code::DrcImpedance,
                serde_json::json!({"high": false}),
                "impedance_mohm",
                90,
                110,
            ),
        ];
        for (code, base, key, worse, better) in cases {
            let at = |v: i64| {
                let mut d = base.clone();
                d[key] = serde_json::json!(v);
                finding(code, &["b:net:a"], d)
            };
            let waivers: BTreeMap<String, Waiver> =
                [waiver(&at(100), Some(100))].into_iter().collect();
            for (v, waived) in [(100, true), (better, true), (worse, false)] {
                let mut f = vec![at(v)];
                apply_waivers(&mut f, &waivers, "b");
                assert_eq!(f[0].waived.is_some(), waived, "{code:?} {base} {v}");
            }
        }
    }

    #[test]
    fn an_unmet_constraint_is_worse_when_farther() {
        assert_eq!(
            measurement(
                Code::PlacementConstraintUnmet,
                &serde_json::json!({"distance_nm": 5})
            ),
            Some((5, true))
        );
    }

    /// A waiver without a limit leaves `limit` out of `waived`, as out
    /// of the file, and holds whatever the finding measures; one with a
    /// limit shows it.
    #[test]
    fn a_waiver_without_a_limit_says_none() {
        let open = finding(Code::NetOpen, &["b:net/a"], serde_json::Value::Null);
        let gap = finding(
            Code::DrcClearance,
            &["b:R1/1", "b:R2/1"],
            serde_json::json!({"distance_nm": 10, "rule_nm": 100_000}),
        );
        let w: BTreeMap<String, Waiver> = [waiver(&open, None), waiver(&gap, None)]
            .into_iter()
            .collect();
        let mut f = vec![open.clone(), gap.clone()];
        apply_waivers(&mut f, &w, "b");
        for x in &f {
            let waived = x.waived.as_ref().unwrap();
            assert!(waived.get("limit").is_none(), "{waived}");
            assert!(x.details.get("waiver_exceeded").is_none());
            assert!(
                !serde_json::to_string(x).unwrap().contains("\"limit\""),
                "{x:?}"
            );
        }
        let w: BTreeMap<String, Waiver> = [waiver(&gap, Some(10))].into_iter().collect();
        let mut f = vec![gap];
        apply_waivers(&mut f, &w, "b");
        assert_eq!(f[0].waived.as_ref().unwrap()["limit"], 10);
    }

    #[test]
    fn a_drill_over_the_maximum_is_worse_when_larger() {
        let big = |d: i64| {
            finding(
                Code::DrcDrill,
                &["b:hole/h1"],
                serde_json::json!({"drill_nm": d, "min_nm": 500_000, "max_nm": 6_300_000}),
            )
        };
        let w: BTreeMap<String, Waiver> = [waiver(&big(6_400_000), Some(6_400_000))]
            .into_iter()
            .collect();
        let mut f = vec![big(6_500_000)];
        apply_waivers(&mut f, &w, "b");
        assert!(f[0].waived.is_none());
        let mut f = vec![big(6_350_000)];
        apply_waivers(&mut f, &w, "b");
        assert!(f[0].waived.is_some());
    }

    #[test]
    fn an_unused_waiver_is_a_warning_and_shorts_are_not_waived() {
        let short = finding(Code::NetShort, &["b:R1/1"], serde_json::Value::Null);
        let w: BTreeMap<String, Waiver> = [
            waiver(&short, None),
            (
                "0123456789abcdef".into(),
                Waiver {
                    code: Code::DrcClearance,
                    refs: vec![],
                    reason: "gone".into(),
                    by: "agent".into(),
                    limit: None,
                },
            ),
        ]
        .into_iter()
        .collect();
        let mut f = vec![short.clone()];
        let unused = apply_waivers(&mut f, &w, "b");
        assert!(f[0].waived.is_none(), "a short is never waived");
        assert_eq!(unused.len(), 1);
        assert_eq!(unused[0].code, Code::WaiverUnused);
        assert!(!unused[0].is_error());
        assert_eq!(unused[0].refs, ["b:waiver/0123456789abcdef"]);
        let file = RulesFile {
            waivers: w,
            ..RulesFile::default()
        };
        let faults = judge(&file, &JLC_2L, &classes(), 2);
        assert!(
            faults
                .iter()
                .any(|x| x.error.code == Code::FindingNotWaivable),
            "{faults:?}"
        );
    }
    #[test]
    fn pour_rules_come_from_the_pour_then_the_rules_then_defaults() {
        use crate::board::pour::{Pour, ThermalRule};
        let p = Pour::whole("rail:vin", crate::board::file::CopperLayer::Top);
        let r = Rules::from_parts(std::sync::Arc::new(JLC_2L), None, Default::default());
        let x = r.pour(&p);
        assert_eq!(
            (x.clearance.value, x.clearance.source.as_str()),
            (100_000, "preset:jlc-2l")
        );
        assert_eq!(x.min_width.value, JLC_2L.track_width_min_nm);
        assert_eq!((x.gap.value, x.gap.source.as_str()), (500_000, "ryueda"));
        assert_eq!(x.spoke.value, 500_000);
        let mut f = RulesFile::default();
        f.defaults.pour = Some(PourRule {
            clearance_nm: Some(300_000),
            thermal_gap_nm: Some(200_000),
            ..PourRule::default()
        });
        let r = Rules::from_parts(std::sync::Arc::new(JLC_2L), Some(f), Default::default());
        let x = r.pour(&p);
        assert_eq!(
            (x.clearance.value, x.clearance.source.as_str()),
            (300_000, "board")
        );
        assert_eq!(x.gap.value, 300_000, "never under the clearance");
        let own = Pour {
            clearance_nm: Some(400_000),
            thermal: Some(ThermalRule {
                gap_nm: 600_000,
                spoke_nm: 350_000,
            }),
            ..p
        };
        let x = r.pour(&own);
        assert_eq!(
            (x.clearance.value, x.clearance.source.as_str()),
            (400_000, "pour")
        );
        assert_eq!((x.gap.value, x.spoke.value), (600_000, 350_000));
    }

    #[test]
    fn floors_are_what_a_set_is_refused_under() {
        let p = crate::board::preset::by_name("jlc-4l").unwrap();
        let f: std::collections::BTreeMap<_, _> = floors(p).into_iter().collect();
        assert_eq!(f["clearance_nm"], p.clearance_nm);
        assert_eq!(f["track_width_nm"], p.track_width_min_nm);
        assert_eq!(f["placement_grid_nm"], 1);
        let set = RuleSet {
            clearance_nm: Some(f["clearance_nm"] - 1),
            ..Default::default()
        };
        let mut out = Vec::new();
        judge_set(&set, p, "/defaults", false, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].error.details["floor_nm"], f["clearance_nm"]);
    }

    /// ryueda 16.F: a scope's `via_style` names a style some rule of the
    /// file defines, and a style's ID names one style wherever it is
    /// written.
    #[test]
    fn a_scope_naming_a_missing_via_style_is_a_fault_at_its_pointer() {
        let file = |v: serde_json::Value| -> RulesFile { serde_json::from_value(v).unwrap() };
        let std = serde_json::json!({"id": "std", "drill_nm": 300000, "diameter_nm": 600000});
        let ok = file(serde_json::json!({
            "defaults": {"via_styles": [std]},
            "scoped": {"s": {"priority": 1, "scope": {"via_style": "std"}, "set": {"clearance_nm": 200000}}},
        }));
        assert!(judge(&ok, &JLC_2L, &classes(), 2).is_empty());
        let missing = file(serde_json::json!({
            "scoped": {"s": {"priority": 1, "scope": {"not": {"via_style": "micro"}}, "set": {"clearance_nm": 200000}}},
        }));
        let f = judge(&missing, &JLC_2L, &classes(), 2);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].error.code, Code::ViaStyleNotFound);
        assert_eq!(f[0].error.details["pointer"], "/scoped/s/scope/not");
        assert_eq!(f[0].error.details["via_style"], "micro");
        // The same ID twice in a list, and as another style elsewhere.
        let twice = file(serde_json::json!({
            "defaults": {"via_styles": [std, std]},
            "scoped": {"s": {"priority": 1, "scope": {"everything": true},
                "set": {"via_styles": [{"id": "std", "drill_nm": 300000, "diameter_nm": 650000}]}}},
        }));
        let f = judge(&twice, &JLC_2L, &classes(), 2);
        let at: Vec<&serde_json::Value> = f.iter().map(|f| &f.error.details["pointer"]).collect();
        assert_eq!(
            at,
            ["/defaults/via_styles/1/id", "/scoped/s/set/via_styles/0/id"],
            "{f:#?}"
        );
    }

    /// ryueda 16.F: a level's first via style is its default via; `via`
    /// stays the shorthand where no level lists styles.
    #[test]
    fn via_default_is_the_first_style() {
        let file = |v: serde_json::Value| -> RulesFile { serde_json::from_value(v).unwrap() };
        let rules = |f| {
            Rules::from_parts(
                std::sync::Arc::new(super::super::preset::JLC_4L.clone()),
                Some(f),
                Default::default(),
            )
        };
        let r = rules(file(serde_json::json!({"defaults": {"via_styles": [
            {"id": "small", "drill_nm": 200000, "diameter_nm": 450000},
            {"id": "big", "drill_nm": 400000, "diameter_nm": 800000}]}})));
        let (v, source) = r.via_default(Some("a"));
        assert_eq!((v.drill_nm, v.diameter_nm), (200000, 450000));
        assert_eq!(source, "board");
        let r = rules(file(
            serde_json::json!({"defaults": {"via": {"drill_nm": 300000, "diameter_nm": 600000}}}),
        ));
        assert_eq!(r.via_default(Some("a")).0.drill_nm, 300000);
    }

    /// ryueda 16.F: one level gives `via` or `via_styles`, not both; a
    /// style's span names copper layers, and its drill is inside its disc.
    #[test]
    fn via_and_via_styles_together_are_refused() {
        let file = |v: serde_json::Value| -> RulesFile { serde_json::from_value(v).unwrap() };
        let both = file(serde_json::json!({"defaults": {
            "via": {"drill_nm": 300000, "diameter_nm": 600000},
            "via_styles": [{"id": "std", "drill_nm": 300000, "diameter_nm": 600000}]}}));
        let f = judge(&both, &JLC_2L, &classes(), 2);
        assert_eq!(f.len(), 1, "{f:#?}");
        assert_eq!(f[0].error.details["pointer"], "/defaults/via_styles");
        assert!(
            f[0].error.message.contains("give via or via_styles"),
            "{f:#?}"
        );
        let bad = file(serde_json::json!({"defaults": {"via_styles": [
            {"id": "a", "drill_nm": 300000, "diameter_nm": 300000},
            {"id": "b", "drill_nm": 200000, "diameter_nm": 450000, "from": "top", "to": "in3"}]}}));
        let f = judge(&bad, &JLC_2L, &classes(), 2);
        let at: Vec<&serde_json::Value> = f.iter().map(|f| &f.error.details["pointer"]).collect();
        assert_eq!(
            at,
            [
                "/defaults/via_styles/0/diameter_nm",
                "/defaults/via_styles/1/to"
            ],
            "{f:#?}"
        );
    }

    /// ryueda 16.F: `layers_allowed` names the board's copper layers, at
    /// least one.
    #[test]
    fn layers_allowed_names_only_stackup_layers() {
        let file = |v: serde_json::Value| -> RulesFile { serde_json::from_value(v).unwrap() };
        let ok = file(serde_json::json!({"defaults": {"layers_allowed": ["top", "bottom"]}}));
        assert!(judge(&ok, &JLC_2L, &classes(), 2).is_empty());
        let bad = file(
            serde_json::json!({"defaults": {"layers_allowed": ["top", "in3"]},
            "classes": {"power": {"layers_allowed": []}}}),
        );
        let f = judge(&bad, &JLC_2L, &classes(), 2);
        let at: Vec<&serde_json::Value> = f.iter().map(|f| &f.error.details["pointer"]).collect();
        assert_eq!(
            at,
            [
                "/defaults/layers_allowed/1",
                "/classes/power/layers_allowed"
            ],
            "{f:#?}"
        );
    }
}
