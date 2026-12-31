//! The rule catalogue (design 1360, ryueda 16.A; #1577): every rule kind
//! a board's rules hold, with its unit, scopes, the DRC codes that judge
//! it and its Altium, Allegro and KiCad names; and Altium's and Allegro's
//! rule types, each covered, not applicable with a reason, or not covered
//! yet with its issue's number. The rows are #1577's two tables (the
//! owner's, ryueda 0.3.1), then checked (ryueda 16.J):
//!
//! - Altium's against the index of its documentation,
//!   altium.com/documentation/altium-designer/pcb/design-rule-types (2026-10-13,
//!   65 types), and its Electrical (2026-11-26), Routing and Testpoint
//!   (2026-10-13), Manufacturing (2026-10-19) and High Speed (2026-10-25)
//!   pages. The other categories were read from the index alone.
//! - Allegro's electrical rows against FlowCAD's application note
//!   "Electrical Constraining, Setup & Basics", V2.0 (2021-08-09).
//!   Cadence's own reference wasn't reachable, so the other Allegro rows
//!   were checked against nothing but #1577's table.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scopes {
    /// One item: a scoped rule's `scope`.
    Single,
    /// A pair: `scope` and `scope2`.
    Pair,
    /// The board as a whole (defaults only).
    Board,
    /// A class's only.
    Class,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Judged {
    PerObject,
    Pairwise,
    Whole,
    /// Read by a command (the router, a fill), judged by no rule of its own.
    Not,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Kind {
    pub key: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    pub scopes: Scopes,
    pub codes: &'static [&'static str],
    pub judged: Judged,
    pub altium: &'static [&'static str],
    pub allegro: &'static [&'static str],
    pub kicad: &'static [&'static str],
}

#[allow(clippy::too_many_arguments)]
const fn k(
    key: &'static str,
    label: &'static str,
    unit: &'static str,
    scopes: Scopes,
    codes: &'static [&'static str],
    judged: Judged,
    altium: &'static [&'static str],
    allegro: &'static [&'static str],
    kicad: &'static [&'static str],
) -> Kind {
    Kind {
        key,
        label,
        unit,
        scopes,
        codes,
        judged,
        altium,
        allegro,
        kicad,
    }
}

use Judged::*;
use Scopes::*;

pub const CATALOGUE: &[Kind] = &[
    k(
        "clearance",
        "Clearance between nets",
        "length",
        Pair,
        &["drc_clearance"],
        Pairwise,
        &["Clearance"],
        &["Spacing: line to line", "Class-to-class spacing"],
        &["clearance"],
    ),
    k(
        "clearance_by",
        "Clearance by object kinds",
        "length",
        Pair,
        &["drc_clearance"],
        Pairwise,
        &["Clearance (object matrix)"],
        &["Spacing matrix"],
        &["clearance"],
    ),
    k(
        "same_net",
        "Same-net spacing",
        "length",
        Pair,
        &["drc_same_net_spacing"],
        Pairwise,
        &["Clearance (same net)"],
        &["Same Net Spacing"],
        &[],
    ),
    k(
        "via_in_pad",
        "Vias in SMD pads",
        "forbidden|filled|allowed",
        Single,
        &["drc_via_in_pad"],
        Pairwise,
        &["Vias Under SMD"],
        &["Allow via-in-pad", "Allow pad-pad connect"],
        &["physical_clearance", "physical_hole_clearance"],
    ),
    k(
        "mask.expansion",
        "Solder mask expansion",
        "length",
        Single,
        &["drc_mask_on_pad", "drc_mask_sliver", "drc_mask_clearance"],
        PerObject,
        &["Solder Mask Expansion"],
        &["Mask: pad-to-mask, sliver, pad not covered, via tenting"],
        &["solder_mask_margin", "pad_to_mask_clearance"],
    ),
    k(
        "mask.none",
        "No mask opening",
        "bool",
        Single,
        &[],
        Not,
        &["Solder Mask Expansion"],
        &[],
        &[],
    ),
    k(
        "via_mask",
        "Via tenting",
        "tented|untented|plugged|filled",
        Single,
        &[],
        Not,
        &["Solder Mask Expansion"],
        &["Mask: pad-to-mask, sliver, pad not covered, via tenting"],
        &["tenting"],
    ),
    k(
        "paste.margin",
        "Paste margin",
        "length",
        Single,
        &["drc_paste_off_pad"],
        PerObject,
        &["Paste Mask Expansion"],
        &["Paste: paste to pad, no-paste pads"],
        &["solder_paste_margin"],
    ),
    k(
        "paste.ratio",
        "Paste ratio",
        "ppm",
        Single,
        &["drc_paste_off_pad"],
        PerObject,
        &["Paste Mask Expansion"],
        &[],
        &["solder_paste_margin_ratio"],
    ),
    k(
        "paste.none",
        "No paste opening",
        "bool",
        Single,
        &["drc_paste_forbidden"],
        PerObject,
        &[],
        &["Paste: paste to pad, no-paste pads"],
        &[],
    ),
    k(
        "mask_sliver_min",
        "Mask sliver",
        "length",
        Single,
        &["drc_mask_sliver"],
        Pairwise,
        &["Minimum Solder Mask Sliver"],
        &["Mask: pad-to-mask, sliver, pad not covered, via tenting"],
        &["solder_mask_min_width"],
    ),
    k(
        "silk_to_mask",
        "Silk to solder mask",
        "length",
        Single,
        &["silk_over_pad"],
        Pairwise,
        &["Silk To Solder Mask Clearance"],
        &["Silkscreen: silk to pad/mask"],
        &["silk_clearance"],
    ),
    k(
        "silk_to_via",
        "Silk to via",
        "length",
        Single,
        &["silk_over_via"],
        Pairwise,
        &[],
        &[],
        &[],
    ),
    k(
        "silk_to_silk",
        "Silk to silk",
        "length",
        Single,
        &["silk_overlap"],
        Pairwise,
        &["Silk To Silk Clearance"],
        &[],
        &["silk_clearance"],
    ),
    k(
        "silk_to_edge",
        "Silk to board edge",
        "length",
        Single,
        &["silk_off_board"],
        PerObject,
        &[],
        &[],
        &[],
    ),
    k(
        "silk_text.height_min",
        "Designator height",
        "length",
        Single,
        &["silk_text_small"],
        PerObject,
        &[],
        &["Silkscreen: text size"],
        &["text_height"],
    ),
    k(
        "silk_text.stroke_min",
        "Designator stroke",
        "length",
        Single,
        &["silk_text_small"],
        PerObject,
        &[],
        &["Silkscreen: text size"],
        &["text_thickness"],
    ),
    k(
        "designator_orientation",
        "Designator reading",
        "two|four|any",
        Single,
        &["designator_unreadable"],
        PerObject,
        &[],
        &[],
        &[],
    ),
    k(
        "track_width",
        "Track width",
        "length",
        Single,
        &["drc_track_width"],
        PerObject,
        &["Width"],
        &["Line width min"],
        &["track_width"],
    ),
    k(
        "via",
        "Via size drawn",
        "length,length",
        Single,
        &["drc_drill", "drc_annular_ring"],
        Not,
        &["Routing Via Style"],
        &["Vias list"],
        &["via_diameter", "hole_size"],
    ),
    k(
        "hole_clearance",
        "Copper to hole",
        "length",
        Single,
        &["drc_hole_clearance"],
        Pairwise,
        &["Hole To Hole Clearance"],
        &["Spacing: hole to line"],
        &["hole_clearance"],
    ),
    k(
        "edge_clearance",
        "Copper to board edge",
        "length",
        Single,
        &["drc_edge_clearance"],
        PerObject,
        &["Board Outline Clearance"],
        &["Outline to route"],
        &["edge_clearance"],
    ),
    k(
        "courtyard_clearance",
        "Courtyard clearance",
        "length",
        Board,
        &["drc_courtyard_overlap"],
        Pairwise,
        &["Component Clearance"],
        &["Package to package"],
        &["courtyard_clearance"],
    ),
    k(
        "placement_grid",
        "Placement grid",
        "length",
        Board,
        &[],
        Not,
        &[],
        &[],
        &[],
    ),
    k(
        "pour.clearance",
        "Pour clearance",
        "length",
        Board,
        &["drc_clearance"],
        Not,
        &["Clearance (polygon)"],
        &["Shape to line"],
        &["clearance"],
    ),
    k(
        "pour.min_width",
        "Pour least width",
        "length",
        Board,
        &[],
        Not,
        &[],
        &["Minimum shape width"],
        &[],
    ),
    k(
        "pour.thermal_gap",
        "Thermal gap",
        "length",
        Board,
        &["pour_thermal_starved"],
        Not,
        &["Polygon Connect Style"],
        &["Thermal relief"],
        &["thermal_relief_gap"],
    ),
    k(
        "pour.thermal_spoke",
        "Thermal spoke",
        "length",
        Board,
        &["pour_thermal_starved"],
        Not,
        &["Polygon Connect Style"],
        &["Thermal relief"],
        &["thermal_spoke_width"],
    ),
    k(
        "connect.style",
        "Pour connect style",
        "enum",
        Single,
        &["pour_thermal_starved"],
        PerObject,
        &["Polygon Connect Style", "Power Plane Connect Style"],
        &["Thermal relief"],
        &["zone_connection"],
    ),
    k(
        "connect.spokes",
        "Thermal spokes",
        "count",
        Single,
        &["pour_thermal_starved"],
        PerObject,
        &["Polygon Connect Style", "Power Plane Connect Style"],
        &["Thermal relief"],
        &["min_resolved_spokes"],
    ),
    k(
        "connect.spoke",
        "Thermal spoke width (by scope)",
        "length",
        Single,
        &["pour_thermal_starved"],
        PerObject,
        &["Polygon Connect Style", "Power Plane Connect Style"],
        &["Thermal relief"],
        &["thermal_spoke_width"],
    ),
    k(
        "connect.gap",
        "Thermal gap (by scope)",
        "length",
        Single,
        &["pour_thermal_starved"],
        PerObject,
        &["Polygon Connect Style", "Power Plane Connect Style"],
        &["Thermal relief"],
        &["thermal_relief_gap"],
    ),
    k(
        "connect.angle",
        "Thermal spoke angle",
        "angle",
        Single,
        &[],
        Not,
        &["Polygon Connect Style"],
        &[],
        &[],
    ),
    k(
        "plane_clearance",
        "Plane clearance",
        "length",
        Single,
        &["drc_clearance"],
        Pairwise,
        &["Power Plane Clearance"],
        &[],
        &[],
    ),
    k(
        "plane_neck_min",
        "Least pour neck",
        "length",
        Single,
        &["pour_neck"],
        Whole,
        &[],
        &[],
        &[],
    ),
    k(
        "return_path",
        "Return path across a split",
        "enum",
        Single,
        &["drc_reference_split"],
        Whole,
        &["Return Path"],
        &["Return path / reference plane"],
        &[],
    ),
    k(
        "return_stitch_max",
        "Stitching capacitor distance",
        "length",
        Single,
        &["drc_reference_split"],
        Whole,
        &["Return Path"],
        &["Return path / reference plane"],
        &[],
    ),
    k(
        "pair.gap",
        "Pair gap",
        "length",
        Single,
        &["drc_pair_gap"],
        Whole,
        &["Differential Pairs Routing"],
        &["Differential pair primary gap"],
        &["diff_pair_gap"],
    ),
    k(
        "pair.width",
        "Pair width",
        "length",
        Single,
        &["drc_track_width"],
        PerObject,
        &["Differential Pairs Routing"],
        &["Line width"],
        &["track_width"],
    ),
    k(
        "pair.uncoupled_max",
        "Pair uncoupled length",
        "length",
        Single,
        &["drc_pair_uncoupled"],
        Whole,
        &["Differential Pairs Routing"],
        &["Uncoupled length"],
        &["diff_pair_uncoupled"],
    ),
    k(
        "pair.skew_max",
        "Pair skew",
        "length",
        Single,
        &["drc_pair_skew"],
        Whole,
        &["Matched Lengths"],
        &["Static phase"],
        &["skew"],
    ),
    k(
        "pair.neck",
        "Pair neck gap and length",
        "gap, length",
        Single,
        &["drc_pair_gap"],
        Whole,
        &[],
        &["Differential pair neck gap"],
        &[],
    ),
    k(
        "pair.phase_max",
        "Pair dynamic phase",
        "time",
        Single,
        &["drc_pair_phase"],
        Whole,
        &[],
        &["Dynamic phase"],
        &[],
    ),
    k(
        "pair.via_pitch",
        "Pair via pitch",
        "length",
        Single,
        &[],
        Not,
        &[],
        &[],
        &[],
    ),
    k(
        "length.min",
        "Least length",
        "length",
        Class,
        &["drc_length"],
        Whole,
        &["Length"],
        &["Total etch length"],
        &["length"],
    ),
    k(
        "length.max",
        "Most length",
        "length",
        Class,
        &["drc_length"],
        Whole,
        &["Length"],
        &["Total etch length"],
        &["length"],
    ),
    k(
        "length.match",
        "Matched lengths",
        "length",
        Class,
        &["drc_length"],
        Whole,
        &["Matched Lengths"],
        &["Relative propagation delay"],
        &["skew"],
    ),
    k(
        "match_groups",
        "Match groups across classes",
        "group",
        Board,
        &["drc_length", "drc_delay", "route_via_match"],
        Whole,
        &["Matched Lengths (by xSignal)"],
        &["Match groups"],
        &[],
    ),
    k(
        "length.delay_min",
        "Least delay",
        "time",
        Class,
        &["drc_delay"],
        Whole,
        &[],
        &["Propagation delay"],
        &[],
    ),
    k(
        "length.delay_max",
        "Most delay",
        "time",
        Class,
        &["drc_delay"],
        Whole,
        &[],
        &["Propagation delay"],
        &[],
    ),
    k(
        "length.delay_match",
        "Matched delays",
        "time",
        Class,
        &["drc_delay"],
        Whole,
        &[],
        &["Relative propagation delay"],
        &[],
    ),
    k(
        "length.vias_match",
        "Same via count",
        "flag",
        Class,
        &["route_via_match"],
        Whole,
        &[],
        &["Same via count across nets"],
        &[],
    ),
    k(
        "tune.amplitude",
        "Meander amplitude",
        "length",
        Single,
        &[],
        Not,
        &[],
        &[],
        &[],
    ),
    k(
        "tune.spacing",
        "Meander spacing",
        "length",
        Single,
        &[],
        Not,
        &[],
        &[],
        &[],
    ),
    k(
        "impedance_tolerance",
        "Impedance tolerance",
        "ppm",
        Single,
        &["drc_impedance"],
        Whole,
        &["Impedance"],
        &["Impedance"],
        &[],
    ),
    k(
        "layer.track_width",
        "A class's width on a layer",
        "length",
        Class,
        &["drc_track_width"],
        PerObject,
        &["Width (layer)"],
        &["Line width by layer"],
        &["track_width"],
    ),
    k(
        "layer.pair.gap",
        "A class's pair gap on a layer",
        "length",
        Class,
        &["drc_pair_gap"],
        Whole,
        &["Differential Pairs Routing"],
        &[],
        &["diff_pair_gap"],
    ),
    k(
        "layer.pair.width",
        "A class's pair width on a layer",
        "length",
        Class,
        &["drc_track_width"],
        PerObject,
        &["Differential Pairs Routing"],
        &[],
        &["track_width"],
    ),
    k(
        "pi.decoupling_loop_max",
        "Decoupling loop",
        "length",
        Class,
        &["pi_decoupling_far"],
        Not,
        &[],
        &[],
        &[],
    ),
    k(
        "fanout.direction",
        "Fanout direction (ryueda 17.C)",
        "out|in|any|pattern",
        Class,
        &[],
        Not,
        &["Fanout Control"],
        &[],
        &[],
    ),
    k(
        "fanout.stub_max",
        "Fanout's longest stub",
        "length",
        Class,
        &[],
        Not,
        &["Fanout Control"],
        &[],
        &[],
    ),
    k(
        "fanout.pads",
        "Which pads fan out",
        "smd|all",
        Class,
        &[],
        Not,
        &["Fanout Control"],
        &[],
        &[],
    ),
    // ryueda 16.D: copper and SMT pads.
    k(
        "antennae",
        "Net antennae",
        "none",
        Board,
        &["copper_antenna"],
        Whole,
        &["Net Antennae"],
        &["Dangling lines", "Dangling vias"],
        &[],
    ),
    k(
        "acute_angle_min",
        "Least angle between copper",
        "angle",
        Single,
        &["copper_acute_angle"],
        PerObject,
        &["Acute Angle"],
        &["Acute angle"],
        &[],
    ),
    k(
        "copper_sliver_min",
        "Least copper width",
        "length",
        Single,
        &["copper_sliver"],
        Whole,
        &[],
        &["Copper sliver", "Minimum feature"],
        &[],
    ),
    k(
        "layer_pairs",
        "Allowed via spans",
        "layer pairs",
        Single,
        &["drc_layer_pair"],
        PerObject,
        &["Layer Pairs"],
        &["Allowed via spans"],
        &[],
    ),
    k(
        "edge_clearance_by",
        "Edge clearance by object kind",
        "length per kind",
        Single,
        &["drc_edge_clearance"],
        PerObject,
        &[],
        &["Route to outline", "Shape to outline", "Via to outline"],
        &[],
    ),
    k(
        "smd_to_corner",
        "SMD pad to a track's first bend",
        "length",
        Single,
        &["smd_to_corner"],
        PerObject,
        &["SMD To Corner"],
        &[],
        &[],
    ),
    k(
        "smd_neck",
        "Track width into an SMD pad",
        "share",
        Single,
        &["smd_neck"],
        PerObject,
        &["SMD Neck-Down"],
        &[],
        &[],
    ),
    k(
        "smd_entry",
        "How a track enters an SMD pad",
        "sides, corners, angle",
        Single,
        &["smd_entry"],
        PerObject,
        &["SMD Entry"],
        &[],
        &[],
    ),
    k(
        "smd_to_plane_max",
        "SMD pad to its plane's via",
        "length",
        Single,
        &["smd_to_plane"],
        Whole,
        &["SMD To Plane"],
        &[],
        &[],
    ),
    k(
        "neck",
        "Track neck-down (drawn by the router, and excusing a pad's neck from drc_impedance)",
        "width, length",
        Single,
        &["drc_neck"],
        PerObject,
        &[],
        &["Neck width", "Neck length"],
        &[],
    ),
    // ryueda 16.E's placement rows (design 1360 phase 8).
    // `component_spacing`: off until set (Q2259), since no default suits
    // every assembly house; when set, by facing (side, end, corner).
    k(
        "component_spacing",
        "Component spacing",
        "length",
        Pair,
        &["drc_component_spacing"],
        Pairwise,
        &["Component Clearance"],
        &["Component spacing matrix (DFA)"],
        &[],
    ),
    // `orientations`: any until set, since a part's rotation is the
    // designer's unless the assembly house limits it.
    k(
        "orientations",
        "Permitted orientations",
        "angle",
        Single,
        &["placement_orientation"],
        PerObject,
        &["Component Orientations"],
        &["Component orientation"],
        &[],
    ),
    // `polarised_same`: off until set; one rotation for a class's parts
    // speeds inspection, but is a house's choice.
    k(
        "polarised_same",
        "One rotation per class",
        "flag",
        Single,
        &["placement_orientation"],
        Whole,
        &[],
        &[],
        &[],
    ),
    // `sides`: both until set, since a board may be assembled on both.
    k(
        "sides",
        "Permitted sides",
        "sides",
        Single,
        &["placement_side"],
        PerObject,
        &["Permitted Layers"],
        &[],
        &[],
    ),
    // `under_parts`: warn, and forbid under fine pitch (the built-in
    // rule:ryueda-fine-pitch), because copper under a fine-pitch part
    // can't be inspected or reworked.
    k(
        "under_parts",
        "Routing under parts",
        "level",
        Single,
        &["drc_under_part"],
        PerObject,
        &[],
        &["Route / via keepouts in packages, routing under parts"],
        &["disallow"],
    ),
    // `part_classes`: none until defined, but the built-in
    // ryueda-fine-pitch (pitch under 0.8 mm).
    k(
        "part_classes",
        "Part classes",
        "query",
        Board,
        &[],
        Not,
        &[],
        &[],
        &[],
    ),
    // `rooms`: none until drawn; a room is a file of its own
    // (`rooms/<id>.json`), not a rule.
    k(
        "rooms",
        "Rooms",
        "file",
        Board,
        &["room_outside", "room_intruder"],
        PerObject,
        &["Room Definition"],
        &["Region constraints"],
        &[],
    ),
    // `keepout_height`: a footprint keepout's `max_height_nm` (ryueda
    // 16.E), judged against the heights of other parts' bodies; none
    // until a footprint sets it.
    k(
        "keepout_height",
        "Height under a keepout",
        "length",
        Board,
        &["drc_keepout_height", "keepout_height_unknown"],
        PerObject,
        &["Height"],
        &["Component height"],
        &[],
    ),
    // ryueda 16.F: off until set.
    k(
        "layers_allowed",
        "Routing layers",
        "layers",
        Single,
        &["route_layer"],
        PerObject,
        &["Routing Layers"],
        &["Min/max routing layer", "Allow etch on subclass"],
        &["disallow"],
    ),
    k(
        "via_styles",
        "Via styles",
        "styles",
        Single,
        &["drc_via_style"],
        PerObject,
        &["Routing Via Style"],
        &["Vias list per class", "Blind/buried and micro via rules"],
        &[],
    ),
    k(
        "vias_max",
        "Most vias a net",
        "count",
        Single,
        &["route_via_count"],
        Whole,
        &["Maximum Via Count"],
        &["Max via count"],
        &["via_count"],
    ),
    k(
        "corners",
        "Track corners",
        "style, setback, radius",
        Single,
        &["route_corner"],
        PerObject,
        &["Routing Corners"],
        &[],
        &[],
    ),
    k(
        "topology",
        "Routing topology and its order",
        "kind, schedule",
        Single,
        &["route_topology"],
        Whole,
        &["Routing Topology"],
        &["Topology / wiring schedule"],
        &[],
    ),
    k(
        "stub_max",
        "Longest stub off a daisy chain",
        "length",
        Single,
        &["route_stub"],
        Whole,
        &["Daisy Chain Stub Length"],
        &["Stub length"],
        &[],
    ),
    k(
        "exposed_max",
        "Most a net runs on the outer layers",
        "length",
        Single,
        &["route_exposed"],
        Whole,
        &[],
        &["Exposed length"],
        &[],
    ),
    k(
        "parallel",
        "Two nets side by side",
        "gap, length, adjacent layers",
        Single,
        &["route_parallel"],
        Pairwise,
        &["Parallel Segment"],
        &["Parallelism / crosstalk"],
        &[],
    ),
    k(
        "via_stub_max",
        "Longest via stub",
        "length",
        Single,
        &["via_stub"],
        Whole,
        &["Max Via Stub Length (Back Drilling)"],
        &[],
        &[],
    ),
    k(
        "creepage",
        "Creepage over the surface",
        "length",
        Pair,
        &["drc_creepage"],
        Pairwise,
        &["Creepage Distance"],
        &[],
        &["creepage"],
    ),
    k(
        "layer_clearance",
        "Clearance between layers",
        "length",
        Pair,
        &["drc_layer_clearance"],
        Pairwise,
        &["Z-Axis Clearance"],
        &[],
        &[],
    ),
    k(
        "routing_priority",
        "Routing order",
        "count",
        Single,
        &[],
        Not,
        &["Routing Priority"],
        &[],
        &[],
    ),
    // ryueda 16.G.
    k(
        "testpoint",
        "Test point style",
        "size, spacing, to part, to edge, sides, under part, grid",
        Single,
        &["testpoint_style"],
        Pairwise,
        &["Fabrication Testpoint Style", "Assembly Testpoint Style"],
        &["Testpoint constraints"],
        &[],
    ),
    k(
        "testpoint_required",
        "Test points a net must hold",
        "none, one or each end",
        Single,
        &["testpoint_missing"],
        Whole,
        &["Fabrication Testpoint Usage", "Assembly Testpoint Usage"],
        &["Testpoint constraints"],
        &[],
    ),
    k(
        "testpoint_max",
        "Most test points a net",
        "count",
        Single,
        &["testpoint_extra"],
        Whole,
        &["Fabrication Testpoint Usage", "Assembly Testpoint Usage"],
        &[],
        &[],
    ),
    k(
        "testpoint_pads",
        "What else is a test point",
        "query",
        Single,
        &[],
        Not,
        &[],
        &[],
        &[],
    ),
    // ryueda 16.G: a driven channel's limits, in its channel file.
    k(
        "channel.overshoot_max",
        "Far end's overshoot at most",
        "ppm of the settled step",
        Single,
        &["si_overshoot"],
        Whole,
        &["Overshoot / Undershoot"],
        &[],
        &[],
    ),
    k(
        "channel.undershoot_max",
        "Far end's ring back at most",
        "ppm of the settled step",
        Single,
        &["si_undershoot"],
        Whole,
        &["Overshoot / Undershoot"],
        &[],
        &[],
    ),
    k(
        "channel.top_min",
        "Far end's settled top at least",
        "ppm of the swing",
        Single,
        &["si_signal_top"],
        Whole,
        &["Signal Top / Base Value"],
        &[],
        &[],
    ),
    k(
        "channel.base_max",
        "Far end's settled base at most",
        "ppm of the swing",
        Single,
        &["si_signal_base"],
        Whole,
        &["Signal Top / Base Value"],
        &[],
        &[],
    ),
    k(
        "channel.flight_max",
        "Flight time at most",
        "time",
        Single,
        &["si_flight_time"],
        Whole,
        &["Flight Time"],
        &[],
        &[],
    ),
    k(
        "channel.slope_min",
        "Far end's slope at least",
        "V/ns",
        Single,
        &["si_slope"],
        Whole,
        &["Slope"],
        &[],
        &[],
    ),
];

#[derive(Clone, Copy, Debug)]
pub enum Status {
    Covered(&'static [&'static str]),
    NotApplicable(&'static str),
    /// Not checked yet: the open issue that asks for it.
    NotYet(u32),
}

/// Altium Designer's PCB rule types (#1577's table): name, category, status.
pub const ALTIUM: &[(&str, &str, Status)] = &[
    (
        "Clearance",
        "Electrical",
        Status::Covered(&["clearance", "clearance_by", "same_net"]),
    ),
    (
        "Short-Circuit",
        "Electrical",
        Status::NotApplicable("net_short is always judged; it isn't a rule"),
    ),
    (
        "Un-Routed Net",
        "Electrical",
        Status::NotApplicable("net_open is always judged; it isn't a rule"),
    ),
    (
        "Un-Connected Pin",
        "Electrical",
        Status::NotApplicable(
            "pin_unconnected is always judged on the board (16.F); it isn't a rule",
        ),
    ),
    (
        "Modified Polygon",
        "Electrical",
        Status::NotApplicable("fills are derived on every write, never stale (7.D)"),
    ),
    (
        "Creepage Distance",
        "Electrical",
        Status::Covered(&["creepage"]),
    ),
    ("Width", "Routing", Status::Covered(&["track_width"])),
    (
        "Routing Topology",
        "Routing",
        Status::Covered(&["topology"]),
    ),
    (
        "Routing Priority",
        "Routing",
        Status::Covered(&["routing_priority"]),
    ),
    (
        "Routing Layers",
        "Routing",
        Status::Covered(&["layers_allowed"]),
    ),
    ("Routing Corners", "Routing", Status::Covered(&["corners"])),
    (
        "Routing Via Style",
        "Routing",
        Status::Covered(&["via", "via_styles"]),
    ),
    // Its "Under Pads" style is where fanout vias go, a preference: never
    // a via-in-pad allowance (design 1509, 23.C). `Vias Under SMD` is.
    (
        "Fanout Control",
        "Routing",
        Status::Covered(&["fanout.direction", "fanout.stub_max", "fanout.pads"]),
    ),
    (
        "Differential Pairs Routing",
        "Routing",
        Status::Covered(&["pair.gap", "pair.uncoupled_max"]),
    ),
    ("SMD To Corner", "SMT", Status::Covered(&["smd_to_corner"])),
    (
        "SMD To Plane",
        "SMT",
        Status::Covered(&["smd_to_plane_max"]),
    ),
    // Three of Altium's index that #1577's table lacks (ryueda 16.J).
    ("Routing Neck-Down", "Routing", Status::Covered(&["neck"])),
    (
        "Z-Axis Clearance",
        "Electrical",
        Status::Covered(&["layer_clearance"]),
    ),
    (
        "Wire Bonding",
        "Routing",
        Status::NotApplicable("a ryueda board holds no bond wires"),
    ),
    ("SMD Neck-Down", "SMT", Status::Covered(&["smd_neck"])),
    ("SMD Entry", "SMT", Status::Covered(&["smd_entry"])),
    (
        "Solder Mask Expansion",
        "Mask",
        Status::Covered(&["mask.expansion", "mask.none", "via_mask"]),
    ),
    (
        "Paste Mask Expansion",
        "Mask",
        Status::Covered(&["paste.margin", "paste.ratio", "paste.none"]),
    ),
    (
        "Power Plane Connect Style",
        "Plane",
        Status::Covered(&[
            "connect.style",
            "connect.spokes",
            "connect.spoke",
            "connect.gap",
        ]),
    ),
    (
        "Power Plane Clearance",
        "Plane",
        Status::Covered(&["plane_clearance"]),
    ),
    (
        "Polygon Connect Style",
        "Plane",
        Status::Covered(&[
            "connect.style",
            "connect.spokes",
            "connect.spoke",
            "connect.gap",
            "connect.angle",
        ]),
    ),
    (
        "Fabrication Testpoint Style",
        "Testpoint",
        Status::Covered(&["testpoint"]),
    ),
    (
        "Fabrication Testpoint Usage",
        "Testpoint",
        Status::Covered(&["testpoint_required", "testpoint_max"]),
    ),
    (
        "Assembly Testpoint Style",
        "Testpoint",
        Status::Covered(&["testpoint"]),
    ),
    (
        "Assembly Testpoint Usage",
        "Testpoint",
        Status::Covered(&["testpoint_required", "testpoint_max"]),
    ),
    (
        "Minimum Annular Ring",
        "Manufacturing",
        Status::NotApplicable(
            "the preset's floor for the whole board, always judged (drc_annular_ring): no scope raises it",
        ),
    ),
    (
        "Acute Angle",
        "Manufacturing",
        Status::Covered(&["acute_angle_min"]),
    ),
    (
        "Hole Size",
        "Manufacturing",
        Status::NotApplicable("the preset's range, always judged (drc_drill)"),
    ),
    (
        "Layer Pairs",
        "Manufacturing",
        Status::Covered(&["layer_pairs"]),
    ),
    (
        "Hole To Hole Clearance",
        "Manufacturing",
        Status::NotApplicable("the preset's hole spacing, always judged (drc_hole_spacing)"),
    ),
    (
        "Minimum Solder Mask Sliver",
        "Manufacturing",
        Status::Covered(&["mask_sliver_min"]),
    ),
    (
        "Silk To Solder Mask Clearance",
        "Manufacturing",
        Status::Covered(&["silk_to_mask"]),
    ),
    (
        "Silk To Silk Clearance",
        "Manufacturing",
        Status::Covered(&["silk_to_silk"]),
    ),
    (
        "Net Antennae",
        "Manufacturing",
        Status::Covered(&["antennae"]),
    ),
    (
        "Board Outline Clearance",
        "Manufacturing",
        Status::Covered(&["edge_clearance"]),
    ),
    (
        "Parallel Segment",
        "High Speed",
        Status::Covered(&["parallel"]),
    ),
    (
        "Length",
        "High Speed",
        Status::Covered(&["length.min", "length.max"]),
    ),
    (
        "Matched Lengths",
        "High Speed",
        Status::Covered(&["length.match", "pair.skew_max"]),
    ),
    (
        "Daisy Chain Stub Length",
        "High Speed",
        Status::Covered(&["stub_max"]),
    ),
    (
        "Vias Under SMD",
        "High Speed",
        Status::Covered(&["via_in_pad"]),
    ),
    (
        "Maximum Via Count",
        "High Speed",
        Status::Covered(&["vias_max"]),
    ),
    (
        "Max Via Stub Length (Back Drilling)",
        "High Speed",
        Status::Covered(&["via_stub_max"]),
    ),
    (
        "Return Path",
        "High Speed",
        Status::Covered(&["return_path", "return_stitch_max"]),
    ),
    ("Room Definition", "Placement", Status::Covered(&["rooms"])),
    (
        "Component Clearance",
        "Placement",
        Status::Covered(&["component_spacing"]),
    ),
    (
        "Component Orientations",
        "Placement",
        Status::Covered(&["orientations"]),
    ),
    ("Permitted Layers", "Placement", Status::Covered(&["sides"])),
    (
        "Nets to Ignore",
        "Placement",
        Status::Covered(&["component_spacing"]),
    ),
    ("Height", "Placement", Status::Covered(&["keepout_height"])),
    (
        "Impedance",
        "Signal Integrity",
        Status::Covered(&["impedance_tolerance"]),
    ),
    (
        "Overshoot / Undershoot",
        "Signal Integrity",
        Status::Covered(&["channel.overshoot_max", "channel.undershoot_max"]),
    ),
    (
        "Signal Top / Base Value",
        "Signal Integrity",
        Status::Covered(&["channel.top_min", "channel.base_max"]),
    ),
    (
        "Flight Time",
        "Signal Integrity",
        Status::Covered(&["channel.flight_max"]),
    ),
    (
        "Slope",
        "Signal Integrity",
        Status::Covered(&["channel.slope_min"]),
    ),
    (
        "Supply Nets",
        "Signal Integrity",
        Status::NotApplicable(
            "configuration, not a check: the rails' voltages and the channel's drive",
        ),
    ),
    (
        "Signal Stimulus",
        "Signal Integrity",
        Status::NotApplicable(
            "configuration, not a check: the rails' voltages and the channel's drive",
        ),
    ),
];

/// Cadence Allegro's constraint types (#1577's table).
pub const ALLEGRO: &[(&str, &str, Status)] = &[
    (
        "Line width min/max",
        "Physical",
        Status::Covered(&["track_width"]),
    ),
    ("Neck width/length", "Physical", Status::Covered(&["neck"])),
    (
        "Vias list per class",
        "Physical",
        Status::Covered(&["via_styles"]),
    ),
    (
        "Blind/buried and micro via rules",
        "Physical",
        Status::Covered(&["via_styles"]),
    ),
    (
        "Min/max routing layer",
        "Physical",
        Status::Covered(&["layers_allowed"]),
    ),
    (
        "Allow etch on subclass",
        "Physical",
        Status::Covered(&["layers_allowed"]),
    ),
    (
        "Allow pad-pad connect",
        "Physical",
        Status::Covered(&["via_in_pad"]),
    ),
    (
        "Allow via-in-pad",
        "Physical",
        Status::Covered(&["via_in_pad"]),
    ),
    (
        "Differential pair primary/neck gap",
        "Physical",
        Status::Covered(&["pair.gap", "pair.neck"]),
    ),
    (
        "Spacing object matrix",
        "Spacing",
        Status::Covered(&["clearance_by"]),
    ),
    (
        "Class-to-class spacing",
        "Spacing",
        Status::Covered(&["clearance"]),
    ),
    ("Region constraints", "Spacing", Status::Covered(&["rooms"])),
    (
        "Same Net Spacing",
        "Same Net Spacing",
        Status::Covered(&["same_net"]),
    ),
    (
        "Topology / wiring schedule",
        "Electrical",
        Status::Covered(&["topology"]),
    ),
    ("Stub length", "Electrical", Status::Covered(&["stub_max"])),
    (
        "Exposed length",
        "Electrical",
        Status::Covered(&["exposed_max"]),
    ),
    (
        "Propagation delay / match groups",
        "Electrical",
        Status::Covered(&["length.delay_max", "match_groups"]),
    ),
    (
        "Total etch length",
        "Electrical",
        Status::Covered(&["length.min", "length.max"]),
    ),
    (
        "Max via count",
        "Electrical",
        Status::Covered(&["vias_max"]),
    ),
    (
        "Same via count across nets",
        "Electrical",
        Status::Covered(&["match_groups", "length.vias_match"]),
    ),
    (
        "Impedance",
        "Electrical",
        Status::Covered(&["impedance_tolerance"]),
    ),
    (
        "Differential pair static/dynamic phase",
        "Electrical",
        Status::Covered(&["pair.skew_max", "pair.phase_max"]),
    ),
    (
        "Uncoupled length",
        "Electrical",
        Status::Covered(&["pair.uncoupled_max"]),
    ),
    (
        "Parallelism / crosstalk",
        "Electrical",
        Status::Covered(&["parallel"]),
    ),
    (
        "Return path / reference plane",
        "Electrical",
        Status::Covered(&["return_path", "return_stitch_max"]),
    ),
    (
        "Component spacing matrix (DFA)",
        "Assembly",
        Status::Covered(&["component_spacing"]),
    ),
    (
        "Component height",
        "Assembly",
        Status::Covered(&["keepout_height"]),
    ),
    (
        "Component orientation",
        "Assembly",
        Status::Covered(&["orientations"]),
    ),
    // Pin-to-pin spacing between parts is pad-to-pad clearance between
    // their nets (plan 1584's decisions): `clearance_by` smd_pad/smd_pad.
    (
        "Pin-to-pin spacing (DFA)",
        "Assembly",
        Status::Covered(&["clearance_by"]),
    ),
    (
        "Outline: route/shape/via to outline",
        "Fabrication",
        Status::Covered(&["edge_clearance_by"]),
    ),
    (
        "Mask: pad-to-mask, sliver, pad not covered, via tenting",
        "Fabrication",
        Status::Covered(&["mask.expansion", "mask_sliver_min", "via_mask"]),
    ),
    (
        "Annular ring",
        "Fabrication",
        Status::NotApplicable("the preset's floor, always judged (drc_annular_ring)"),
    ),
    (
        "Copper features: acute angle, sliver, minimum width",
        "Fabrication",
        Status::Covered(&["acute_angle_min", "copper_sliver_min"]),
    ),
    (
        "Thermal relief",
        "Fabrication",
        Status::Covered(&[
            "connect.style",
            "connect.spokes",
            "connect.spoke",
            "connect.gap",
        ]),
    ),
    (
        "Silkscreen: silk to pad/mask, silk over part, text size",
        "Fabrication",
        Status::Covered(&[
            "silk_to_mask",
            "silk_text.height_min",
            "silk_text.stroke_min",
        ]),
    ),
    (
        "Drill: size, hole to hole, drill to copper",
        "Fabrication",
        Status::Covered(&["hole_clearance"]),
    ),
    (
        "Paste: paste to pad, no-paste pads",
        "Fabrication",
        Status::Covered(&["paste.margin", "paste.none"]),
    ),
    (
        "Test points: probe spacing, testpoint to component",
        "Fabrication",
        Status::Covered(&["testpoint", "testpoint_required"]),
    ),
    (
        "Dangling lines / vias",
        "Fabrication",
        Status::Covered(&["antennae"]),
    ),
    (
        "Route / via keepouts in packages, routing under parts",
        "Placement",
        Status::Covered(&["under_parts"]),
    ),
];

/// The choices of the kinds whose unit says only `enum`, by key, as
/// their rule's serde names (ryueda 23.F).
pub const ENUM_VALUES: &[(&str, &[&str])] = &[
    ("connect.style", &["thermal", "solid", "none"]),
    ("return_path", &["error", "warning", "off"]),
];

impl Kind {
    /// What `board rules set <key>=…` takes when it is a choice: an
    /// enum's names, `true` and `false` for a flag; empty otherwise.
    pub fn values(&self) -> Vec<&'static str> {
        if self.unit == "bool" {
            return vec!["true", "false"];
        }
        if let Some((_, v)) = ENUM_VALUES.iter().find(|(k, _)| *k == self.key) {
            return v.to_vec();
        }
        if self.unit.contains('|') && !self.unit.contains(' ') {
            return self.unit.split('|').collect();
        }
        Vec::new()
    }

    /// Where a rule set's file holds the kind's one value (`/silk_to_silk_nm`,
    /// `/paste/ratio_ppm`), found by reading a rule set that holds only it;
    /// `None` for a kind that isn't one value (a map, a pair, a list).
    pub fn field(&self) -> Option<String> {
        if self.key.contains('<') {
            return None;
        }
        let values = self.values();
        let parts: Vec<&str> = self.key.split('.').collect();
        let (last, outer) = parts.split_last()?;
        let (name, sample) = match self.unit {
            "length" => (format!("{last}_nm"), serde_json::json!(100_000)),
            "ppm" => (format!("{last}_ppm"), serde_json::json!(1)),
            "count" => ((*last).to_owned(), serde_json::json!(2)),
            _ if self.unit == "bool" => ((*last).to_owned(), serde_json::json!(true)),
            _ if !values.is_empty() => ((*last).to_owned(), serde_json::json!(values[0])),
            _ => return None,
        };
        let mut v = serde_json::json!({ name.clone(): sample });
        for o in outer.iter().rev() {
            v = serde_json::json!({ *o: v });
        }
        serde_json::from_value::<super::rules::RuleSet>(v).ok()?;
        let mut at: Vec<&str> = outer.to_vec();
        at.push(&name);
        Some(format!("/{}", at.join("/")))
    }
}

/// `board.rules.kinds`: the catalogue, and Altium's and Allegro's rows;
/// `only` one of `altium`, `allegro` or `kicad` keeps the kinds with such
/// names and that list.
pub fn json(only: Option<&str>) -> serde_json::Value {
    use serde_json::json;
    let row = |(name, cat, st): &(&str, &str, Status)| match st {
        Status::Covered(keys) => {
            json!({"rule": name, "category": cat, "status": "covered", "keys": keys})
        }
        Status::NotApplicable(why) => {
            json!({"rule": name, "category": cat, "status": "not_applicable", "reason": why})
        }
        Status::NotYet(issue) => {
            json!({"rule": name, "category": cat, "status": "not_covered_yet", "issue": issue})
        }
    };
    let kinds: Vec<&Kind> = CATALOGUE
        .iter()
        .filter(|k| match only {
            Some("altium") => !k.altium.is_empty(),
            Some("allegro") => !k.allegro.is_empty(),
            Some("kicad") => !k.kicad.is_empty(),
            _ => true,
        })
        .collect();
    // Each kind with its choices and its file's place (ryueda 23.F): what
    // the Rules tile builds its rows and forms from.
    let kinds: Vec<serde_json::Value> = kinds
        .into_iter()
        .map(|k| {
            let mut v = json!(k);
            let values = k.values();
            if !values.is_empty() {
                v["values"] = json!(values);
            }
            if let Some(f) = k.field() {
                v["field"] = json!(f);
            }
            v
        })
        .collect();
    let mut v = json!({"kinds": kinds});
    if only.is_none() || only == Some("altium") {
        v["altium"] = ALTIUM.iter().map(row).collect();
    }
    if only.is_none() || only == Some("allegro") {
        v["allegro"] = ALLEGRO.iter().map(row).collect();
    }
    v
}

#[cfg(test)]
mod tests {
    /// ryueda 23.F: every kind that is a choice has its choices, each
    /// one its rule reads, and every one-value kind of the tile's has its
    /// place in the file.
    #[test]
    fn every_choice_has_its_values_and_the_tiles_kinds_their_fields() {
        use super::*;
        for k in CATALOGUE {
            let choice = k.unit == "bool" || k.unit == "enum" || k.unit.contains('|');
            if choice && !k.unit.contains(' ') && !k.key.contains('<') {
                assert!(!k.values().is_empty(), "{} has no values", k.key);
            }
        }
        for (key, field) in [
            ("clearance", "/clearance_nm"),
            ("silk_to_silk", "/silk_to_silk_nm"),
            ("mask_sliver_min", "/mask_sliver_min_nm"),
            ("paste.ratio", "/paste/ratio_ppm"),
            ("paste.none", "/paste/none"),
            ("silk_text.height_min", "/silk_text/height_min_nm"),
            ("via_mask", "/via_mask"),
            ("designator_orientation", "/designator_orientation"),
            ("connect.style", "/connect/style"),
            ("return_path", "/return_path"),
        ] {
            let k = CATALOGUE.iter().find(|k| k.key == key).unwrap();
            assert_eq!(k.field().as_deref(), Some(field), "{key}");
        }
        for key in [
            "clearance_by",
            "via",
            "layer.track_width",
            "edge_clearance_by",
        ] {
            let k = CATALOGUE.iter().find(|k| k.key == key).unwrap();
            assert_eq!(k.field(), None, "{key}");
        }
    }

    #[test]
    fn the_placement_kinds_are_here() {
        for key in [
            "component_spacing",
            "orientations",
            "polarised_same",
            "sides",
            "under_parts",
            "part_classes",
            "rooms",
            "keepout_height",
        ] {
            assert!(CATALOGUE.iter().any(|k| k.key == key), "{key} has no row");
        }
    }

    use super::*;

    /// #1746: every code the catalogue names is one DRC raises, but the
    /// SI and PI analyses' (judged by `board drc --si`/`--pi`, outside DRC).
    #[test]
    fn every_catalogued_code_is_one_drc_raises() {
        for k in CATALOGUE {
            for c in k.codes {
                if c.starts_with("si_") || c.starts_with("pi_") {
                    continue;
                }
                let code: crate::error::Code = serde_json::from_value(serde_json::json!(c))
                    .unwrap_or_else(|_| panic!("{} names {c}, not a code", k.key));
                assert!(
                    crate::board::drc::RAISES.contains(&code),
                    "{} names {c}, which DRC doesn't raise",
                    k.key
                );
            }
        }
    }

    /// `rules set`'s keys as the catalogue names them: placeholders
    /// dropped, alternatives (`pair.gap|width`) spelled out.
    fn settable() -> Vec<String> {
        let mut out = Vec::new();
        for k in crate::board::rulecmd::KEYS {
            // `stem.<a|b|c>` (ryueda 16.D): the stem and each of its keys.
            if let Some((stem, rest)) = k.split_once(".<")
                && let Some(alts) = rest.strip_suffix('>')
                && alts.contains('|')
            {
                out.push(stem.to_owned());
                out.extend(alts.split('|').map(|a| format!("{stem}.{a}")));
                continue;
            }
            let k = k
                .replace(".<L>", "")
                .replace(".<A>/<B>", "")
                .replace(".<ID>", "");
            match k.split_once('|') {
                Some((a, b)) => {
                    let stem = &a[..a.rfind('.').map_or(0, |i| i + 1)];
                    out.push(a.to_owned());
                    out.push(format!("{stem}{b}"));
                }
                None => out.push(k),
            }
        }
        out
    }

    #[test]
    fn copper_and_smt_kinds_are_catalogued() {
        for key in [
            "acute_angle_min",
            "copper_sliver_min",
            "layer_pairs",
            "edge_clearance_by",
            "smd_to_corner",
            "smd_neck",
            "smd_entry",
            "smd_to_plane_max",
            "neck",
        ] {
            assert!(CATALOGUE.iter().any(|k| k.key == key), "{key}");
        }
        assert!(
            CATALOGUE
                .iter()
                .any(|k| k.codes.contains(&"copper_antenna"))
        );
    }

    /// Kinds no `rules set` key sets: antennae are on with no value, set
    /// its severity (ryueda 16.D); part classes are `rules.json`'s
    /// `part_classes`, written in the file, rooms are files of their own
    /// (`board room add`), and a keepout's height is its footprint's
    /// (`footprint edit --ops`) (ryueda 16.E). A driven channel's limits
    /// are its channel file's (`board si channel add|edit --limits`;
    /// ryueda 16.G).
    const NOT_SET: &[&str] = &[
        "antennae",
        "part_classes",
        "rooms",
        "keepout_height",
        "channel.overshoot_max",
        "channel.undershoot_max",
        "channel.top_min",
        "channel.base_max",
        "channel.flight_max",
        "channel.slope_min",
    ];

    #[test]
    fn every_kind_is_a_key_rules_set_takes() {
        let keys = settable();
        for k in CATALOGUE.iter().filter(|k| !NOT_SET.contains(&k.key)) {
            assert!(
                keys.iter().any(|x| x == k.key),
                "{} isn't a key `board rules set` takes: {keys:?}",
                k.key
            );
        }
    }

    #[test]
    fn every_code_a_kind_names_is_a_code() {
        for k in CATALOGUE {
            for c in k.codes {
                assert!(
                    serde_json::from_value::<crate::error::Code>(serde_json::json!(c)).is_ok(),
                    "{c}"
                );
            }
        }
    }

    #[test]
    fn every_altium_and_allegro_rule_has_a_row() {
        for (name, _, st) in ALTIUM.iter().chain(ALLEGRO) {
            match st {
                Status::Covered(keys) => {
                    assert!(!keys.is_empty(), "{name}");
                    for key in *keys {
                        assert!(
                            CATALOGUE.iter().any(|k| k.key == *key),
                            "{name}: {key} isn't a kind"
                        );
                    }
                }
                Status::NotApplicable(why) => assert!(!why.is_empty(), "{name}"),
                Status::NotYet(issue) => assert!(*issue > 0, "{name} names no issue"),
            }
        }
        assert!(ALTIUM.len() >= 50 && ALLEGRO.len() >= 30, "#1577's tables");
        // Altium's documentation's index (2026-10-13), each type its row's
        // but for its spelling, and an edge's its rule's.
        const INDEX: &str = "Clearance; Creepage Distance; Modified Polygon; Short-Circuit; \
            Un-Connected Pin; Un-Routed Net; Z-Axis Clearance; Differential Pairs Routing; Fanout Control; \
            Routing Corners; Routing Layers; Routing Neck-Down; Routing Priority; Routing Topology; \
            Routing Via Style; Width; Wire Bonding; SMD Entry; SMD Neck-Down; SMD To Corner; SMD To Plane; \
            Paste Mask Expansion; Solder Mask Expansion; Polygon Connect Style; \
            Power Plane Clearance; Power Plane Connect Style; Fabrication Testpoint Style; \
            Fabrication Testpoint Usage; Assembly Testpoint Style; Assembly Testpoint Usage; \
            Acute Angle; Board Outline Clearance; Hole Size; Hole To Hole Clearance; \
            Layer Pairs; Minimum Annular Ring; Minimum Solder Mask Sliver; Net Antennae; \
            Silk To Silk Clearance; Silk To Solder Mask Clearance; Daisy Chain Stub Length; \
            Length; Matched Lengths; Max Via Stub Length (Back Drilling); Maximum Via Count; \
            Parallel Segment; Return Path; Vias Under SMD; Component Clearance; \
            Component Orientations; Height; Nets to Ignore; Permitted Layers; Room Definition; \
            Flight Time; Impedance; Overshoot / Undershoot; Signal Top / Base Value; \
            Signal Stimulus; Slope; Supply Nets";
        for name in INDEX.split("; ") {
            assert!(
                ALTIUM.iter().any(|(n, ..)| *n == name),
                "Altium's {name} has no row"
            );
        }
    }
}
