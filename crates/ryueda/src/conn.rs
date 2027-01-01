//! Connectivity's files: a design's blocks, what they hold, and the
//! project-wide rails, net classes and designs.
//!
//! - `designs/<id>.json` (kind `ryueda.design`): a name and a root block.
//! - `blocks/<id>/block.json` (kind `ryueda.block`): a functional block's
//!   name, description, ports and buses. Inside its folder:
//!   `components/<id>.json` (`ryueda.component`), `nets/<id>.json`
//!   (`ryueda.net`) and `instances/<id>.json` (`ryueda.instance`).
//! - `rails/<id>.json` (`ryueda.rail`): project-wide nets.
//! - `classes/<id>.json` (`ryueda.class`): net classes.
//!
//! A pin names its net in its component's file, so a net is the set of
//! pins naming it and has no list of its own to conflict on. What one file
//! alone can be checked for is here; what needs others (a net of the
//! block, a cycle) is `design`'s.

use crate::error::Code;
use crate::fault::Fault;
use crate::id::Id;
use crate::libcomp::LibRef;
use crate::props::Properties;
use crate::symbol::{pin_number_ok, pointer_escape};
use crate::units::{Dim, Quantity};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const DESIGNS: &str = "designs";
pub const BLOCKS: &str = "blocks";
pub const RAILS: &str = "rails";
pub const CLASSES: &str = "classes";
/// A block's own file, in its folder.
pub const BLOCK_FILE: &str = "block.json";
pub const COMPONENTS: &str = "components";
pub const NETS: &str = "nets";
pub const INSTANCES: &str = "instances";

pub const DESIGN_KIND: &str = "ryueda.design";
pub const BLOCK_KIND: &str = "ryueda.block";
pub const COMPONENT_KIND: &str = "ryueda.component";
pub const NET_KIND: &str = "ryueda.net";
pub const INSTANCE_KIND: &str = "ryueda.instance";
pub const RAIL_KIND: &str = "ryueda.rail";
pub const CLASS_KIND: &str = "ryueda.class";
/// Connectivity files are at format 1 but for blocks and instances with
/// properties or a designator format, and components, nets and rails with
/// tags, which are format 2.
pub const FORMAT: u64 = 1;
/// The newest format of blocks, instances, components, nets and rails.
pub const FORMAT_2: u64 = 2;
/// Blocks with a bus or harness port, a harness, or a rail in a bus
/// (plan 18.C): format 2 already means a block's properties. Components
/// with a `jumper_state` (ryueda 16.E).
pub const FORMAT_3: u64 = 3;

/// The newest format of a file of `kind` this build reads.
pub fn newest(kind: &str) -> u64 {
    match kind {
        BLOCK_KIND | COMPONENT_KIND => FORMAT_3,
        INSTANCE_KIND | NET_KIND | RAIL_KIND => FORMAT_2,
        _ => FORMAT,
    }
}

/// The format a file of `kind` is written at: 2 for a block or an
/// instance holding properties or a designator format, or a component,
/// net or rail with tags, else 1, so files phase 0 could write stay
/// readable by it.
pub fn format_of(kind: &str, v: &serde_json::Value) -> u64 {
    if kind == BLOCK_KIND && block_needs_3(v) {
        return FORMAT_3;
    }
    if kind == COMPONENT_KIND && v.get("jumper_state").is_some() {
        return FORMAT_3;
    }
    // A text's or field override's own mirror (ryueda 26.B, #1814).
    if kind == crate::board::PLACEMENT_KIND
        && ["reference", "value"]
            .iter()
            .any(|k| v["fields"][*k].get("mirrored").is_some())
    {
        return FORMAT_3;
    }
    // A board with a text that holds its own outline (#2331).
    if kind == crate::board::BOARD_KIND && v.get("outlined_texts").is_some() {
        return crate::board::file::BOARD_NEWEST;
    }
    // A text's own outline (#2331).
    if kind == crate::board::file::DRAWING_KIND && v.get("outline").is_some() {
        return crate::board::file::DRAWING_NEWEST;
    }
    // A text's lines aligned to an edge (ryueda 27.C, #2191).
    if kind == crate::board::file::DRAWING_KIND && v.get("justify").is_some() {
        return FORMAT_3;
    }
    if kind == crate::board::file::DRAWING_KIND && v.get("mirrored").is_some() {
        return FORMAT_2;
    }
    let newer = match kind {
        BLOCK_KIND => v.get("properties").is_some(),
        INSTANCE_KIND => v.get("properties").is_some() || v.get("refdes").is_some(),
        COMPONENT_KIND => {
            v.get("tags").is_some()
                || v.get("refdes_locked").is_some()
                || v["refdes"].as_str().is_some_and(refdes_placeholder)
        }
        NET_KIND | RAIL_KIND => v.get("tags").is_some(),
        crate::import::record::KIND if v.get("rounded").is_some() => return 5,
        crate::import::record::KIND
            if v.get("footprints").is_some() || v.get("texts").is_some() =>
        {
            return 4;
        }
        crate::import::record::KIND if v.get("findings").is_some() => return 3,
        crate::dreview::record::KIND => crate::dreview::record::needs_2(v),
        crate::import::record::KIND => v["options"].get("scope").is_some(),
        crate::board::BOARD_KIND if crate::board::stackup::has_build_data(&v["stackup"]) => {
            return 6;
        }
        crate::board::BOARD_KIND if v["mcad"].get("thickness_nm").is_some() => return 5,
        crate::board::BOARD_KIND
            if v["stackup"].get("roughness_nm").is_some()
                || v["stackup"]["layers"]
                    .as_array()
                    .is_some_and(|l| l.iter().any(|x| x.get("er_at_hz").is_some())) =>
        {
            return 4;
        }
        crate::board::BOARD_KIND if v.get("mcad").is_some() => return 3,
        crate::board::RULES_KIND if crate::board::rules::needs_4(v) => return 4,
        crate::board::RULES_KIND if crate::board::rules::has_fanout(v) => return 3,
        crate::board::RULES_KIND
            if ["scoped", "severity"].iter().any(|k| v.get(*k).is_some())
                || std::iter::once(&v["defaults"])
                    .chain(
                        v["classes"]
                            .as_object()
                            .into_iter()
                            .flat_map(|c| c.values()),
                    )
                    .any(|s| {
                        [
                            "clearance_by",
                            "same_net",
                            "via_in_pad",
                            "mask",
                            "via_mask",
                            "paste",
                            "mask_sliver_min_nm",
                            "silk_to_mask_nm",
                            "silk_to_via_nm",
                            "silk_to_silk_nm",
                            "silk_to_edge_nm",
                            "silk_text",
                            "designator_orientation",
                        ]
                        .iter()
                        .any(|k| s.get(*k).is_some())
                    }) =>
        {
            return 3;
        }
        crate::board::RULES_KIND => {
            v["defaults"].get("pi").is_some()
                || v["classes"]
                    .as_object()
                    .is_some_and(|c| c.values().any(|x| x.get("pi").is_some()))
        }
        crate::board::BOARD_KIND => v.get("stackup").is_some(),
        crate::board::HOLE_KIND
            if v.get("tented").is_some()
                || (v.get("plated").is_some() && v.get("pad_nm").is_none()) =>
        {
            return 4;
        }
        crate::board::HOLE_KIND if v.get("plated").is_some() || v.get("unused").is_some() => {
            return 3;
        }
        crate::sim::bench::KIND => crate::sim::bench::needs_2(v),
        crate::board::lint::KIND => crate::board::lint::needs_2(v),
        crate::lint::KIND => v.get(crate::lint::BOARD).is_some(),
        crate::style::KIND => v["lint"].get("board").is_some(),
        crate::rulelang::rule::KIND => crate::rulelang::rule::needs_2(v),
        crate::board::HOLE_KIND => v.get("mcad").is_some(),
        crate::board::file::KEEPOUT_KIND => ["mcad", "max_height_nm", "side"]
            .iter()
            .any(|k| v.get(*k).is_some()),
        crate::board::PLACEMENT_KIND => ["side", "constraints", "group", "fields"]
            .iter()
            .any(|k| v.get(*k).is_some()),
        crate::board::TRACK_KIND => {
            v["layer"].as_str().is_some_and(|l| l.starts_with("in"))
                || v.get("path").is_some()
                || v.get("locked").is_some()
        }
        crate::board::VIA_KIND if v.get("backdrill").is_some() => return 4,
        crate::board::VIA_KIND if v.get("layers").is_some() || v.get("unused").is_some() => {
            return 3;
        }
        crate::board::VIA_KIND => {
            v.get("from").is_some() || v.get("to").is_some() || v.get("locked").is_some()
        }
        _ => false,
    };
    if newer { FORMAT_2 } else { FORMAT }
}

/// A design: what a board (stage 5) is made from. Flattening starts at
/// its root block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Design {
    pub name: String,
    pub root: Id,
}

/// Whether block `v` holds what format 3 brings (plan 18.C): a port with
/// a `kind`, harnesses, or a bus member that isn't a net's ID.
fn block_needs_3(v: &serde_json::Value) -> bool {
    v.get("harnesses").is_some()
        || v["ports"]
            .as_object()
            .is_some_and(|p| p.values().any(|x| x.get("kind").is_some()))
        || v["buses"].as_object().is_some_and(|b| {
            b.values().any(|x| {
                x["nets"]
                    .as_array()
                    .is_some_and(|n| n.iter().any(|m| !m.is_string()))
            })
        })
}

/// Which way a port carries what it carries, for the grammar to read
/// flow by and ERC to know what drives a net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    In,
    Out,
    Bidirectional,
    Power,
    Passive,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Port {
    pub name: String,
    pub direction: Direction,
    /// What the block expects on it (`"3.3 V"`): ERC's `intent_conflict`
    /// compares it with the net or rail its instance connects it to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    /// What it carries (format 3): one net when absent.
    #[serde(default, skip_serializing_if = "PortKind::is_net")]
    pub kind: PortKind,
    /// A bus port's bus, of this block (format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<Id>,
    /// A harness port's harness, of this block (format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<Id>,
}

impl Port {
    /// A port carrying one net, as every port did before plan 18.C.
    pub fn net(name: impl Into<String>, direction: Direction, voltage: Option<String>) -> Port {
        Port {
            name: name.into(),
            direction,
            voltage,
            kind: PortKind::Net,
            bus: None,
            harness: None,
        }
    }
}

/// What a port carries (plan 18.C): one net, a bus whose members match
/// the parent's by position, or a harness whose leaves match by name.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum PortKind {
    #[default]
    Net,
    Bus,
    Harness,
}

impl PortKind {
    pub fn is_net(&self) -> bool {
        *self == PortKind::Net
    }
}

/// Nets the grammar draws as one: membership only. A member is a net of
/// the block or a rail (a rail from format 3, plan 18.C), each once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bus {
    pub name: String,
    pub nets: Vec<Node>,
}

impl Bus {
    /// Its members that are nets of the block, by ID, in order.
    pub fn net_ids(&self) -> impl Iterator<Item = &Id> {
        self.nets.iter().filter_map(|n| match n {
            Node::Net(id) => Some(id),
            _ => None,
        })
    }

    /// Whether net `id` of the block is a member.
    pub fn has_net(&self, id: &Id) -> bool {
        self.net_ids().any(|x| x == id)
    }
}

/// The first member `nets` lists twice (plan 18.C: refused,
/// `bus_member_duplicate`).
pub fn duplicate_member(nets: &[Node]) -> Option<&Node> {
    let mut seen = std::collections::BTreeSet::new();
    nets.iter().find(|n| !seen.insert(*n))
}

/// A node as a file or a command writes it: `<net>`, `rail:<id>`,
/// `port:<id>`, `bus:<id>`, `harness:<id>`, `nc`.
pub fn node_text(n: &Node) -> String {
    match n {
        Node::Net(id) => id.to_string(),
        Node::Rail(id) => format!("rail:{id}"),
        Node::Port(id) => format!("port:{id}"),
        Node::Bus(id) => format!("bus:{id}"),
        Node::Harness(id) => format!("harness:{id}"),
        Node::Nc => NC.to_owned(),
    }
}

/// A harness of a block (plan 18.C): its type, and which block net each
/// of the type's leaf members is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HarnessUse {
    pub name: String,
    /// The type, `<id>` or `<alias>/<id>`.
    #[serde(rename = "type")]
    pub ty: String,
    /// Leaf member path (`SPI.SCK`) to block net.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bind: BTreeMap<String, Id>,
}

/// A functional block: one per sheet from stage 2.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ports: BTreeMap<Id, Port>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buses: BTreeMap<Id, Bus>,
    /// Defaults for every placement of the block (format 2).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: Properties,
    /// Its harnesses (format 3, plan 18.C).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub harnesses: BTreeMap<Id, HarnessUse>,
}

/// What a pin, or an instance's port, connects to in its block: a net of
/// the block (its ID), a rail, a port of the block, or nothing, marked so
/// (`"nc"`); for an instance's bus or harness port, a bus or harness of
/// the parent (plan 18.C). In files: `"<net>"`, `{"rail": id}`,
/// `{"port": id}`, `{"bus": id}`, `{"harness": id}`, `"nc"`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "NodeRepr", into = "NodeRepr")]
pub enum Node {
    Net(Id),
    Rail(Id),
    Port(Id),
    Bus(Id),
    Harness(Id),
    Nc,
}

/// How a node is written.
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum NodeRepr {
    Text(String),
    Rail(RailRepr),
    Port(PortRepr),
    Bus(BusRepr),
    Harness(HarnessRepr),
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct RailRepr {
    rail: Id,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortRepr {
    port: Id,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BusRepr {
    bus: Id,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HarnessRepr {
    harness: Id,
}

/// The text a file writes for a pin marked not connected. No net may
/// take it as its ID.
pub const NC: &str = "nc";

impl TryFrom<NodeRepr> for Node {
    type Error = String;

    fn try_from(r: NodeRepr) -> Result<Node, String> {
        match r {
            NodeRepr::Text(t) if t == NC => Ok(Node::Nc),
            NodeRepr::Text(t) => Id::parse(&t, "net").map(Node::Net).map_err(|e| e.message),
            NodeRepr::Rail(r) => Ok(Node::Rail(r.rail)),
            NodeRepr::Port(p) => Ok(Node::Port(p.port)),
            NodeRepr::Bus(b) => Ok(Node::Bus(b.bus)),
            NodeRepr::Harness(h) => Ok(Node::Harness(h.harness)),
        }
    }
}

impl From<Node> for NodeRepr {
    fn from(n: Node) -> NodeRepr {
        match n {
            Node::Net(id) => NodeRepr::Text(id.to_string()),
            Node::Rail(rail) => NodeRepr::Rail(RailRepr { rail }),
            Node::Port(port) => NodeRepr::Port(PortRepr { port }),
            Node::Bus(bus) => NodeRepr::Bus(BusRepr { bus }),
            Node::Harness(harness) => NodeRepr::Harness(HarnessRepr { harness }),
            Node::Nc => NodeRepr::Text(NC.to_owned()),
        }
    }
}

/// A component placed in a design: a library component, its reference
/// designator and what each of its pins connects to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Component {
    /// A library component, from this project's point of view: no
    /// `library` for its own.
    pub of: LibRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refdes: Option<String>,
    /// One of the library component's footprints, as it lists it; its
    /// first when left out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint: Option<LibRef>,
    /// Over the library component's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Merged over the library component's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parameters: BTreeMap<String, String>,
    /// By pin number. A pin left out is unconnected.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub pins: BTreeMap<String, Node>,
    /// Tags the style gives meaning (`critical`, `hv`, `dnp`; plan 2.E):
    /// a sorted set, format 2.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tags: BTreeSet<String>,
    /// Never renumbered by `annotate` (plan 2.F): format 2.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refdes_locked: bool,
    /// A jumper's state over its library component's default (ryueda
    /// 16.E): format 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jumper_state: Option<crate::libcomp::JumperState>,
}

/// Where a jumper's state comes from (ryueda 16.E).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JumperFrom {
    /// The component's own `jumper_state`.
    Component,
    /// The library component's `jumper.default`.
    Libcomp,
}

impl JumperFrom {
    pub fn as_str(self) -> &'static str {
        match self {
            JumperFrom::Component => "component",
            JumperFrom::Libcomp => "libcomp",
        }
    }
}

/// A jumper component's state, where it comes from and its library
/// component's `Jumper` (ryueda 16.E); `None` for a component that isn't
/// a jumper, or whose library component doesn't resolve.
pub fn jumper_state_of(
    p: &crate::project::Project,
    c: &Component,
) -> Option<(
    crate::libcomp::JumperState,
    JumperFrom,
    crate::libcomp::Jumper,
)> {
    let lc = p.libcomp(crate::project::SELF, &c.of).ok()?;
    let j = lc.jumper.clone()?;
    Some(match c.jumper_state {
        Some(s) => (s, JumperFrom::Component, j),
        None => (j.default, JumperFrom::Libcomp, j),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    P,
    N,
}

/// One half of a differential pair: the other net, and which half this
/// is. Both nets name each other.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pair {
    pub with: Id,
    pub polarity: Polarity,
}

/// A net of a block: its name (unique among the block's nets and ports)
/// and its intent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Net {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Id>,
    /// Quantities, as written: `"3.3 V"`, `"500 mA"`, `"90 Ohm"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair: Option<Pair>,
    /// Tags the style gives meaning (`critical`, `hv`, `dnp`; plan 2.E):
    /// a sorted set, format 2.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tags: BTreeSet<String>,
}

/// A project-wide net (`GND`, `3V3`): any component in any block connects
/// to it by ID, so power crosses the hierarchy without a port each.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rail {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voltage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub impedance: Option<String>,
    /// Tags the style gives meaning (`critical`, `hv`, `dnp`; plan 2.E):
    /// a sorted set, format 2.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub tags: BTreeSet<String>,
}

/// A net class: a label intent names. Its rules arrive in stage 7.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Class {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// Phase 0's rule for an instance's designators (format 1): read as the
/// format that gives the same designators, and taken from the CLI's
/// `--suffix` and `--offset`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "rule", content = "value", rename_all = "snake_case")]
pub enum Channel {
    Suffix(String),
    Offset(u32),
}

impl Channel {
    /// The format giving what the rule gave: `R5` with suffix `_A` is
    /// `R5_A`; with offset 100, `R105`; the rest of a designator kept.
    pub fn format(&self) -> String {
        match self {
            Channel::Suffix(s) => format!("{{refdes}}{s}"),
            Channel::Offset(n) => format!("{{prefix}}{{number + {n}}}{{rest}}"),
        }
    }
}

/// An instance's designator format, as written (a preset expanded); a
/// format 1 file's rule reads as its format.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "RefdesRepr", into = "String")]
pub struct RefdesFormat(pub String);

#[derive(Deserialize)]
#[serde(untagged)]
enum RefdesRepr {
    Text(String),
    Rule(Channel),
}

impl TryFrom<RefdesRepr> for RefdesFormat {
    type Error = String;

    fn try_from(r: RefdesRepr) -> Result<RefdesFormat, String> {
        Ok(RefdesFormat(match r {
            RefdesRepr::Text(t) => t,
            RefdesRepr::Rule(c) => c.format(),
        }))
    }
}

impl From<RefdesFormat> for String {
    fn from(f: RefdesFormat) -> String {
        f.0
    }
}

/// A block used inside another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    /// The block placed.
    pub of: Id,
    /// Each of its ports' node, in this block's terms. A port left out
    /// connects to nothing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub ports: BTreeMap<Id, Node>,
    /// How its occurrences' designators are named, from the innermost
    /// instance outward (format 2; see `props`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refdes: Option<RefdesFormat>,
    /// This placement's own properties (format 2).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub properties: Properties,
    /// By occurrence path below this instance (`<component>`, or
    /// `<instance>/…/<component>`): the reference designator this instance
    /// gives it, in place of its rule's.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, String>,
}

/// Whether `name` can name a net, a port, a rail, a bus or a class: one
/// to 128 characters, none of them space, a control or `/` (flattened
/// names join names with `/`).
pub fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.chars().count() <= 128
        && name
            .chars()
            .all(|c| !(c.is_whitespace() || c.is_control() || c == '/'))
}

/// Whether `text` is a reference designator: a letter, then letters,
/// digits and `_`, at most 32 in all.
pub fn refdes_ok(text: &str) -> bool {
    let b = text.as_bytes();
    b.first().is_some_and(u8::is_ascii_alphabetic)
        && b.len() <= 32
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

/// Whether `text` is a placeholder for a designator `annotate` will
/// number: a designator's letters and `?` (`R?`), at most 32 in all.
pub fn refdes_placeholder(text: &str) -> bool {
    text.strip_suffix('?').is_some_and(|l| {
        !l.is_empty() && l.len() < 32 && l.bytes().all(|c| c.is_ascii_alphabetic())
    })
}

/// A numbered designator's parts (`R5_A`: `R`, 5, `_A`), or `None` for
/// one with no digits after its letters (`TP_GND`), which names rather
/// than numbers, and for a placeholder.
pub fn numbered(text: &str) -> Option<(&str, u64, &str)> {
    let letters = text.find(|c: char| !c.is_ascii_alphabetic())?;
    if !text[letters..].starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (prefix, n, rest) = refdes_parts(text);
    (prefix.len() == letters && n > 0).then_some((prefix, n, rest))
}

/// A reference designator's parts: its leading letters, the number after
/// them (0 when it has none) and the rest (`R5_A` is `R`, 5, `_A`).
pub fn refdes_parts(text: &str) -> (&str, u64, &str) {
    let letters = text
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(text.len());
    let (prefix, rest) = text.split_at(letters);
    let digits = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    let (number, rest) = rest.split_at(digits);
    // More digits than a u64 holds read as none, so they stay in the rest.
    match number.parse() {
        Ok(n) => (prefix, n, rest),
        Err(_) => (prefix, 0, &text[letters..]),
    }
}

fn bad(code: Code, ptr: String, msg: String) -> Fault {
    Fault::error(code, msg).with("pointer", ptr)
}

/// Whether `t` can be a tag: 1 to 32 of `a-z`, `0-9`, `_`, `-`.
pub fn tag_ok(t: &str) -> bool {
    (1..=32).contains(&t.len())
        && t.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn tag_faults(tags: &BTreeSet<String>) -> Vec<Fault> {
    tags.iter()
        .filter(|t| !tag_ok(t))
        .map(|t| {
            bad(
                Code::InvalidDocument,
                "/tags".into(),
                format!("{t:?} isn't a tag: 1 to 32 of a-z, 0-9, _ and -"),
            )
        })
        .collect()
}

fn name_fault(name: &str, ptr: &str) -> Option<Fault> {
    (!name_ok(name)).then(|| {
        bad(
            Code::InvalidDocument,
            ptr.to_owned(),
            format!("{name:?} can't be a name: 1 to 128 characters, no spaces or /"),
        )
    })
}

/// The dimension each intent field holds.
pub const INTENT: [(&str, Dim); 3] = [
    ("voltage", Dim::VOLTAGE),
    ("current", Dim::CURRENT),
    ("impedance", Dim::RESISTANCE),
];

/// What a net's or rail's intent fields find: each a quantity of its
/// dimension.
fn intent_faults(fields: [&Option<String>; 3]) -> Vec<Fault> {
    let mut out = Vec::new();
    for ((field, dim), text) in INTENT.into_iter().zip(fields) {
        if let Some(t) = text
            && let Err(e) = Quantity::electrical(t, dim)
        {
            out.push(bad(Code::InvalidQuantity, format!("/{field}"), e.message));
        }
    }
    out
}

/// An electrical quantity's exact value, `(mantissa, power of ten)` with
/// no trailing zeros in the mantissa, so `3.3 V` and `3300 mV` compare
/// equal with no floating point. `None` for text that isn't a quantity of
/// `dim`, or holds more than 27 significant digits.
pub fn exact_value(text: &str, dim: Dim) -> Option<(i128, i32)> {
    ryueda_parts::param::quantity(text, dim).map(|d| (d.mantissa(), d.exp()))
}

impl Design {
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        if self.name.trim().is_empty() {
            out.push(bad(
                Code::InvalidDocument,
                "/name".into(),
                "a design has a name".into(),
            ));
        }
        out
    }
}

impl Block {
    /// Names well formed; ports and buses each with a name.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        if self.name.trim().is_empty() {
            out.push(bad(
                Code::InvalidDocument,
                "/name".into(),
                "a block has a name".into(),
            ));
        }
        for (id, p) in &self.ports {
            out.extend(name_fault(&p.name, &format!("/ports/{id}/name")));
            if let Some(v) = &p.voltage
                && let Err(e) = Quantity::electrical(v, Dim::VOLTAGE)
            {
                out.push(bad(
                    Code::InvalidQuantity,
                    format!("/ports/{id}/voltage"),
                    e.message,
                ));
            }
        }
        for (id, b) in &self.buses {
            out.extend(name_fault(&b.name, &format!("/buses/{id}/name")));
        }
        out.extend(crate::props::faults(&self.properties, "/properties"));
        out
    }

    /// The port called `name`, by ID or by name.
    pub fn port(&self, name: &str) -> Option<&Id> {
        self.ports
            .keys()
            .find(|id| id.as_str() == name)
            .or_else(|| {
                self.ports
                    .iter()
                    .find(|(_, p)| p.name == name)
                    .map(|(id, _)| id)
            })
    }
}

impl Component {
    /// Pin numbers that can name pins, a reference designator that is one,
    /// and no net called `nc` (the mark's own text).
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        if let Some(r) = &self.refdes
            && !refdes_ok(r)
            && !refdes_placeholder(r)
        {
            out.push(bad(
                Code::InvalidDocument,
                "/refdes".into(),
                format!("{r:?} isn't a reference designator: a letter, then letters, digits and _"),
            ));
        }
        for n in self.pins.keys() {
            if !pin_number_ok(n) {
                out.push(bad(
                    Code::InvalidDocument,
                    format!("/pins/{}", pointer_escape(n)),
                    format!("{n:?} can't number a pin"),
                ));
            }
        }
        out.extend(tag_faults(&self.tags));
        out
    }
}

impl Net {
    pub fn check(&self) -> Vec<Fault> {
        let mut out: Vec<Fault> = name_fault(&self.name, "/name").into_iter().collect();
        out.extend(intent_faults([
            &self.voltage,
            &self.current,
            &self.impedance,
        ]));
        out.extend(tag_faults(&self.tags));
        out
    }
}

impl Rail {
    pub fn check(&self) -> Vec<Fault> {
        let mut out: Vec<Fault> = name_fault(&self.name, "/name").into_iter().collect();
        out.extend(intent_faults([
            &self.voltage,
            &self.current,
            &self.impedance,
        ]));
        out.extend(tag_faults(&self.tags));
        out
    }
}

impl Class {
    pub fn check(&self) -> Vec<Fault> {
        name_fault(&self.name, "/name").into_iter().collect()
    }
}

impl Instance {
    /// Overrides keyed by occurrence paths of IDs, each a reference
    /// designator; a suffix that keeps it one.
    pub fn check(&self) -> Vec<Fault> {
        let mut out = Vec::new();
        if let Some(RefdesFormat(f)) = &self.refdes
            && let Err(e) = crate::props::Template::parse(f)
        {
            out.push(bad(Code::RefdesFormatInvalid, "/refdes".into(), e.message));
        }
        out.extend(crate::props::faults(&self.properties, "/properties"));
        for (path, r) in &self.overrides {
            let ptr = format!("/overrides/{}", pointer_escape(path));
            if path.split('/').any(|s| Id::parse(s, "occurrence").is_err()) {
                out.push(bad(
                    Code::InvalidDocument,
                    ptr.clone(),
                    format!("{path:?} isn't an occurrence path: IDs joined by /"),
                ));
            }
            if !refdes_ok(r) {
                out.push(bad(
                    Code::InvalidDocument,
                    ptr,
                    format!("{r:?} isn't a reference designator"),
                ));
            }
        }
        out
    }
}

/// Whether occurrence `o` is marked do-not-place (ryueda 18.E, the one
/// answer): its component's `dnp` tag (what `tag --add dnp` and KiCad's
/// import write), else a `dnp` parameter on the component or its library
/// component (the component's own first) with any value but `false`,
/// `no` or `0`. A DNP part is electrically absent.
pub fn dnp(p: &crate::project::Project, o: &crate::netlist::Occurrence) -> bool {
    let c = crate::erc::placed_libcomp(p, &o.of).and_then(|l| l.item.as_ref().ok());
    dnp_of(p, o, c)
}

/// [`dnp`] with the placed library component already looked up (`None`
/// when it doesn't load).
pub fn dnp_of(
    p: &crate::project::Project,
    o: &crate::netlist::Occurrence,
    c: Option<&crate::libcomp::LibComp>,
) -> bool {
    let comp = p
        .conn
        .blocks
        .get(&o.block)
        .and_then(|b| b.components.get(&o.component))
        .and_then(|c| c.item.as_ref().ok());
    if comp.is_some_and(|c| c.tags.contains("dnp")) {
        return true;
    }
    [comp.map(|c| &c.parameters), c.map(|c| &c.parameters)]
        .into_iter()
        .flatten()
        .find_map(|params| params.get("dnp"))
        .is_some_and(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "false" | "no" | "0"))
}

/// Whether occurrence `o` places a footprint-only library component
/// (ryueda 18.E): placed for its copper, never bought.
pub fn footprint_only(p: &crate::project::Project, o: &crate::netlist::Occurrence) -> bool {
    crate::erc::placed_libcomp(p, &o.of)
        .and_then(|l| l.item.as_ref().ok())
        .is_some_and(|c| c.footprint_only)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::doc;
    use serde_json::json;

    /// ryueda 18.E: DNP is the tag or the parameter, through one function;
    /// footprint-only is its own mark.
    #[test]
    fn dnp_is_the_tag_or_the_parameter_and_footprint_only_is_its_own() {
        let (dir, p) = crate::netlist::tests::project(&[]);
        let design = p.conn.designs.keys().next().unwrap().clone();
        let r1 = |p: &crate::project::Project| {
            let n = crate::netlist::flatten(p, &design).unwrap();
            n.occurrences
                .into_iter()
                .find(|o| o.component.as_str() == "r1")
                .unwrap()
        };
        let o = r1(&p);
        assert!(!dnp(&p, &o));
        assert!(!footprint_only(&p, &o));
        let p = crate::netlist::tests::tag(dir.path(), "r1", "dnp");
        let o = r1(&p);
        assert!(dnp(&p, &o), "tagged");
        let c = crate::erc::placed_libcomp(&p, &o.of).and_then(|l| l.item.as_ref().ok());
        assert_eq!(dnp_of(&p, &o, c), dnp(&p, &o));
        assert!(!footprint_only(&p, &o));
    }

    #[test]
    fn bus_and_harness_nodes_round_trip() {
        for (n, text) in [
            (Node::Bus(id("addr")), r#"{"bus":"addr"}"#),
            (Node::Harness(id("io")), r#"{"harness":"io"}"#),
        ] {
            assert_eq!(serde_json::to_string(&n).unwrap(), text);
            assert_eq!(serde_json::from_str::<Node>(text).unwrap(), n);
        }
        assert_eq!(node_text(&Node::Bus(id("addr"))), "bus:addr");
    }

    #[test]
    fn a_block_with_a_bus_port_or_harness_is_format_3() {
        let bus_port = json!({"name": "mcu", "ports": {"d": {
            "name": "D[0..3]", "direction": "bidirectional", "kind": "bus", "bus": "d"}},
            "buses": {"d": {"name": "D", "nets": ["d0", "d1", "d2", "d3"]}}});
        assert_eq!(format_of(BLOCK_KIND, &bus_port), 3);
        let b: Block = serde_json::from_value(bus_port).unwrap();
        assert_eq!(b.ports[&id("d")].kind, PortKind::Bus);
        let harness = json!({"name": "mcu", "harnesses": {"io": {"name": "IO", "type": "mcu_io"}}});
        assert_eq!(format_of(BLOCK_KIND, &harness), 3);
        let rail =
            json!({"name": "p", "buses": {"p": {"name": "P", "nets": ["a", {"rail": "gnd"}]}}});
        assert_eq!(format_of(BLOCK_KIND, &rail), 3);
        let plain = json!({"name": "mcu", "properties": {"x": "1"}});
        assert_eq!(format_of(BLOCK_KIND, &plain), 2);
        assert_eq!(format_of(BLOCK_KIND, &json!({"name": "mcu"})), 1);
        assert_eq!(newest(BLOCK_KIND), 3);
        // A net port writes as it always did.
        let p = Port::net("SDA", Direction::In, None);
        assert_eq!(
            serde_json::to_value(&p).unwrap(),
            json!({"name": "SDA", "direction": "in"})
        );
    }

    #[test]
    fn a_bus_member_may_be_a_rail_and_appears_once() {
        let b: Bus = serde_json::from_str(r#"{"name":"P","nets":["a",{"rail":"gnd"}]}"#).unwrap();
        assert_eq!(b.nets[1], Node::Rail(id("gnd")));
        assert_eq!(b.net_ids().collect::<Vec<_>>(), [&id("a")]);
        assert!(b.has_net(&id("a")) && !b.has_net(&id("gnd")));
        assert_eq!(duplicate_member(&b.nets), None);
        let twice = [Node::Net(id("a")), Node::Net(id("a"))];
        assert_eq!(duplicate_member(&twice), Some(&Node::Net(id("a"))));
    }

    fn id(s: &str) -> Id {
        Id::parse(s, "test").unwrap()
    }

    #[test]
    fn exact_values_are_the_part_vocabularys() {
        assert_eq!(exact_value("3.3 V", Dim::VOLTAGE), Some((33, -1)));
        assert_eq!(
            exact_value("3300 mV", Dim::VOLTAGE),
            exact_value("3.3 V", Dim::VOLTAGE)
        );
        assert_eq!(exact_value("0 V", Dim::VOLTAGE), Some((0, 0)));
        assert_eq!(exact_value("3.3 A", Dim::VOLTAGE), None);
    }

    #[test]
    fn nodes_read_as_written() {
        let pins: BTreeMap<String, Node> = serde_json::from_value(json!({
            "1": "sda", "2": {"rail": "gnd"}, "3": {"port": "p1"}, "4": "nc"
        }))
        .unwrap();
        assert_eq!(pins["1"], Node::Net(id("sda")));
        assert_eq!(pins["2"], Node::Rail(id("gnd")));
        assert_eq!(pins["3"], Node::Port(id("p1")));
        assert_eq!(pins["4"], Node::Nc);
        assert_eq!(
            serde_json::to_value(&pins).unwrap(),
            json!({"1": "sda", "2": {"rail": "gnd"}, "3": {"port": "p1"}, "4": "nc"})
        );
        for bad in [json!("SDA"), json!({"rial": "gnd"}), json!(3)] {
            assert!(
                serde_json::from_value::<Node>(bad.clone()).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn files_read_and_write_canonically() {
        let c: Component = doc::from_value(
            json!({"kind": COMPONENT_KIND, "format": 1, "of": {"id": "r_100k"}, "refdes": "R1",
                   "pins": {"1": "n1", "2": {"rail": "gnd"}}}),
            "c.json",
            COMPONENT_KIND,
            FORMAT,
        )
        .unwrap();
        let text = doc::to_string(&c, COMPONENT_KIND, FORMAT);
        assert_eq!(
            doc::read::<Component>(text.as_bytes(), "c.json", COMPONENT_KIND, FORMAT).unwrap(),
            c
        );
        assert!(!text.contains("parameters"));
        let i: Instance = doc::from_value(
            json!({"kind": INSTANCE_KIND, "format": 1, "of": "sensor",
                   "ports": {"sda": "n1", "vdd": {"rail": "v3v3"}},
                   "refdes": {"rule": "offset", "value": 100},
                   "overrides": {"r1": "R99"}}),
            "i.json",
            INSTANCE_KIND,
            FORMAT,
        )
        .unwrap();
        // Phase 0's rule reads as the format giving the same designators,
        // and is written as that format, at format 2.
        assert_eq!(
            i.refdes,
            Some(RefdesFormat("{prefix}{number + 100}{rest}".into()))
        );
        let v = serde_json::to_value(&i).unwrap();
        assert_eq!(format_of(INSTANCE_KIND, &v), FORMAT_2);
        assert_eq!(v["refdes"], json!("{prefix}{number + 100}{rest}"));
        assert!(i.check().is_empty());
        let plain = Instance {
            refdes: None,
            overrides: BTreeMap::new(),
            ..i.clone()
        };
        assert_eq!(
            format_of(INSTANCE_KIND, &serde_json::to_value(&plain).unwrap()),
            FORMAT
        );
        let newer = doc::to_string(&i, INSTANCE_KIND, FORMAT_2);
        assert_eq!(
            doc::read::<Instance>(newer.as_bytes(), "i.json", INSTANCE_KIND, FORMAT)
                .unwrap_err()
                .code,
            Code::FormatTooNew
        );
        assert_eq!(
            doc::read::<Instance>(
                newer.as_bytes(),
                "i.json",
                INSTANCE_KIND,
                newest(INSTANCE_KIND)
            )
            .unwrap(),
            i
        );
        let e = doc::from_value::<Net>(
            json!({"kind": NET_KIND, "format": 1, "name": "x", "colour": "red"}),
            "n.json",
            NET_KIND,
            FORMAT,
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
    }

    #[test]
    fn checks_find_bad_names_quantities_and_refdes() {
        let net = Net {
            name: "SDA 1".into(),
            class: None,
            voltage: Some("3.3 A".into()),
            current: Some("20 mA".into()),
            impedance: Some("90 Ohm".into()),
            pair: None,
            tags: BTreeSet::new(),
        };
        let found: Vec<(Code, String)> = net
            .check()
            .into_iter()
            .map(|f| {
                (
                    f.error.code,
                    f.error.details["pointer"].as_str().unwrap().to_owned(),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                (Code::InvalidDocument, "/name".to_owned()),
                (Code::InvalidQuantity, "/voltage".to_owned()),
            ]
        );
        let mut c = Component {
            of: LibRef::local(id("r")),
            refdes: Some("5R".into()),
            footprint: None,
            value: None,
            parameters: BTreeMap::new(),
            pins: BTreeMap::new(),
            tags: BTreeSet::new(),
            refdes_locked: false,
            jumper_state: None,
        };
        assert_eq!(c.check().len(), 1);
        c.refdes = Some("R5_A".into());
        assert!(c.check().is_empty());
        let i = Instance {
            of: id("b"),
            ports: BTreeMap::new(),
            refdes: Some(RefdesFormat("{refdes}{".into())),
            properties: [("Bad".to_owned(), "1".to_owned())].into(),
            overrides: [("x/Y".to_owned(), "R1".to_owned())].into(),
        };
        let codes: Vec<Code> = i.check().into_iter().map(|f| f.error.code).collect();
        assert_eq!(
            codes,
            [
                Code::RefdesFormatInvalid,
                Code::InvalidDocument,
                Code::InvalidDocument
            ]
        );
    }

    #[test]
    fn channel_rules_name_occurrences() {
        let apply = |c: Channel, r: &str| {
            let mut b = std::collections::BTreeMap::new();
            crate::props::designator(r, &mut b);
            crate::props::Template::parse(&c.format())
                .unwrap()
                .render(&|n| b.get(n).cloned())
                .unwrap()
        };
        assert_eq!(apply(Channel::Suffix("_A".into()), "R5"), "R5_A");
        assert_eq!(apply(Channel::Suffix("_B".into()), "R5_A"), "R5_A_B");
        assert_eq!(apply(Channel::Offset(100), "R5"), "R105");
        assert_eq!(apply(Channel::Offset(100), "R5_A"), "R105_A");
        assert_eq!(apply(Channel::Offset(10), "TP"), "TP10");
        assert_eq!(refdes_parts("U12"), ("U", 12, ""));
        assert_eq!(
            refdes_parts("R99999999999999999999x"),
            ("R", 0, "99999999999999999999x")
        );
        assert!(refdes_ok("SW1") && !refdes_ok("1R") && !refdes_ok("R-1") && !refdes_ok(""));
        assert!(refdes_placeholder("R?") && refdes_placeholder("SW?"));
        assert!(!refdes_placeholder("?") && !refdes_placeholder("R1?") && !refdes_placeholder("R"));
        assert_eq!(numbered("R5_A"), Some(("R", 5, "_A")));
        assert_eq!(numbered("U12"), Some(("U", 12, "")));
        assert_eq!(numbered("TP_GND"), None);
        assert_eq!(numbered("R?"), None);
        assert_eq!(numbered("R0"), None);
    }

    #[test]
    fn intent_values_compare_exactly() {
        let v = |t| exact_value(t, Dim::VOLTAGE);
        assert_eq!(v("3.3 V"), Some((33, -1)));
        assert_eq!(v("3300 mV"), v("3.3 V"));
        assert_eq!(v("3.30V"), v("3.3 V"));
        assert_eq!(v("0.0033 kV"), v("3.3 V"));
        assert_eq!(v("-5 V"), Some((-5, 0)));
        assert_eq!(v("0 V"), v("0 mV"));
        assert_ne!(v("3.3 V"), v("3.31 V"));
        assert_eq!(v("3.3 A"), None);
        assert_eq!(exact_value("90 Ohm", Dim::RESISTANCE), Some((9, 1)));
    }

    #[test]
    fn tags_are_a_sorted_set_written_at_format_2() {
        let v = json!({"name": "SDA", "tags": ["critical", "hv", "critical"]});
        let n: Net = serde_json::from_value(v).unwrap();
        assert_eq!(n.tags.iter().collect::<Vec<_>>(), ["critical", "hv"]);
        assert_eq!(
            format_of(NET_KIND, &serde_json::to_value(&n).unwrap()),
            FORMAT_2
        );
        let plain: Net = serde_json::from_value(json!({"name": "SDA"})).unwrap();
        assert_eq!(
            format_of(NET_KIND, &serde_json::to_value(&plain).unwrap()),
            FORMAT
        );
        // ryueda 16.E: a component's jumper_state is format 3.
        assert_eq!(newest(COMPONENT_KIND), FORMAT_3);
        assert_eq!(
            format_of(COMPONENT_KIND, &serde_json::json!({"jumper_state": "open"})),
            FORMAT_3
        );
        assert_eq!(newest(RAIL_KIND), FORMAT_2);
        let bad: Net =
            serde_json::from_value(json!({"name": "SDA", "tags": ["High Voltage"]})).unwrap();
        let f = bad.check();
        assert!(
            f.iter()
                .any(|f| f.error.code == Code::InvalidDocument
                    && f.error.details["pointer"] == "/tags"),
            "{f:?}"
        );
    }
}
