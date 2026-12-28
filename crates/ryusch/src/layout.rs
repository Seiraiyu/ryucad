//! A block's layout: what `blocks/<id>/layout.json` holds, committed
//! like a lockfile. Every number is an integer, so a write and a read
//! give the same bits. Keys are the files' IDs: a part by its key
//! (`<component>`, `<component>:<unit>`, `instance:<id>`, `port:<id>`), a
//! net by its key (`<net>`, `rail:<id>`, `port:<id>`), a sheet by its ID.

use crate::geom::{Nm, Point, Rect, Side};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    /// Each sheet's name and place on the block's canvas.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub sheets: BTreeMap<String, Sheet>,
    /// The sheets' regions, by ID (`r1`, `r2`, …): what each holds and
    /// where its frame is (format 3).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub regions: BTreeMap<String, Region>,
    /// The lasting instructions, by ID (`i1`, `i2`, … one past the
    /// largest).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub instructions: BTreeMap<String, Instruction>,
    /// For each lasting instruction a batch added, where the parts it
    /// moved stood in the layout before it: what releasing it restores
    /// (format 3).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub before: BTreeMap<String, BTreeMap<String, Placed>>,
    /// Every part's place, by part key.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub placed: BTreeMap<String, Placed>,
    /// Each net drawn by labels or power ports: its labels.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: BTreeMap<String, Vec<Label>>,
    /// Each part's text, by field (`refdes`, `value`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub text: BTreeMap<String, BTreeMap<String, Point>>,
    /// Each net's wires, by sheet: runs of points.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub routes: BTreeMap<String, BTreeMap<String, Vec<Vec<Point>>>>,
    /// Each bus drawn as a bus wire, by bus key and sheet (format 4).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub buses: BTreeMap<String, BTreeMap<String, DrawnBus>>,
    /// Harness lines drawn (plan 18.C): by harness key, by sheet.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub harnesses: BTreeMap<String, BTreeMap<String, DrawnHarness>>,
    /// Each note's place, by its instruction's ID (format 4).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub notes: BTreeMap<String, PlacedNote>,
}

/// Where a note stands.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlacedNote {
    pub sheet: String,
    /// Its box's lower left, on the sheet.
    pub at: Point,
}

/// A bus drawn on one sheet: its trunk, and each member's entry. Each
/// entry's stub, its 45° run and the spines through the entries follow
/// from `at` and `side` (`bus::entry`, `bus::spine`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawnBus {
    /// How long its stubs run from their pins (`bus::stub_len` when it
    /// was drawn).
    pub stub: Nm,
    /// The trunk's runs, joining the spines (or a spine and its
    /// connector).
    pub trunk: Vec<Vec<Point>>,
    pub entries: Vec<BusEntry>,
    /// The bus pins it ends at (plan 18.C): block symbols' bus pins, each
    /// with the bus's key as its `net`; a trunk run ends at each.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<BusEntry>,
    /// Where the members leave the sheet: the bus's off-sheet connector,
    /// at the trunk's far end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector: Option<BusConnector>,
}

/// A harness's line on one sheet (plan 18.C): runs joining the pins that
/// carry it whole, drawn wider than a bus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DrawnHarness {
    /// The runs, each joining one more pin to those before it.
    pub trunk: Vec<Vec<Point>>,
    /// The pins it joins, each with the harness's key as its `net`.
    pub pins: Vec<BusEntry>,
}

/// A member's entry into a drawn bus.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusEntry {
    /// The member's net key.
    pub net: String,
    /// The pin it serves: `<part key>/<pin number>`.
    pub on: String,
    /// The pin's end.
    pub at: Point,
    /// Which way the pin points.
    pub side: Side,
}

/// A drawn bus's off-sheet connector.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BusConnector {
    pub at: Point,
    pub side: Side,
    /// What it says: the bundle's name when it was placed.
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    pub name: String,
    /// Its lower left corner on the block's canvas.
    pub at: Point,
    /// Its paper (`a4`, `ansi_b`), where it isn't the project's (format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    /// Its paper's orientation, where it isn't the project's (format 3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orientation: Option<Orientation>,
    /// Its paper pinned by a `paper` instruction: never fitted again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
}

impl Sheet {
    /// A sheet on the project's paper.
    pub fn new(name: String, at: Point) -> Sheet {
        Sheet {
            name,
            at,
            size: None,
            orientation: None,
            pinned: false,
        }
    }
}

/// Which way up a sheet's paper is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Orientation {
    Landscape,
    Portrait,
}

/// A titled rectangle on a sheet holding one function's parts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Region {
    pub sheet: String,
    /// Its origin on the sheet: set when it is made, moved only when the
    /// region moves whole. Its parts' places are relative to it in the
    /// file.
    pub at: Point,
    /// Its frame, relative to `at`: what it holds (parts, their text and
    /// labels), grown by its margin and title band.
    pub frame: Rect,
    pub title: String,
    /// Named by the agent: never proposed again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
    /// Its parts' keys, in key order.
    pub parts: Vec<String>,
}

impl Region {
    /// Its frame on the sheet.
    pub fn frame_on_sheet(&self) -> Rect {
        self.frame.shift(self.at)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Placed {
    pub sheet: String,
    /// The part's origin, on the sheet.
    pub at: Point,
    /// Degrees counterclockwise: 0, 90, 180 or 270.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub rotation: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror: bool,
    /// Put here by a one-off move: kept where it is.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
}

fn is_zero(v: &u16) -> bool {
    *v == 0
}

/// How a label draws its net.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LabelKind {
    /// A net label: the net's name in a flag.
    Net,
    /// A supply: a bar and the rail's name, pointing up.
    Power,
    /// Ground: the ground symbol, pointing down.
    Ground,
    /// An off-sheet connector: an outlined double chevron holding the
    /// net's name, for a net that continues on another sheet of the
    /// block (format 4). Last, so the kinds before it keep their order.
    OffSheet,
}

impl LabelKind {
    /// Whether it names a signal net (a net label or an off-sheet
    /// connector), not a rail.
    pub fn signal(self) -> bool {
        matches!(self, LabelKind::Net | LabelKind::OffSheet)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    pub sheet: String,
    /// Where it connects: a pin's end, or the end of its stub.
    pub at: Point,
    /// Which way it points from there.
    pub side: Side,
    pub kind: LabelKind,
    /// The pin it serves, `<part key>/<pin number>`, or for a label on a
    /// wire `wire:<sheet>@<x>,<y>` (plan 18.B).
    pub on: String,
    /// What it says: its net's name when it was placed. A rename is told
    /// by it, so labels it doesn't touch keep their places first.
    pub text: String,
}

/// What a label on a wire is anchored by: `wire:<sheet>@<x>,<y>`, its
/// own point on its sheet (plan 18.B).
pub const WIRE: &str = "wire:";

/// The anchor of a label standing at `at` on a wire of sheet `sheet`.
pub fn wire_anchor(sheet: &str, at: Point) -> String {
    format!("{WIRE}{sheet}@{},{}", at[0], at[1])
}

impl Label {
    /// Whether it stands on one of its net's wires (plan 18.B), not at a pin.
    pub fn on_wire(&self) -> bool {
        self.on.starts_with(WIRE)
    }

    /// The pin it serves, `<part key>/<number>`; `None` on a wire.
    pub fn pin(&self) -> Option<&str> {
        (!self.on_wire()).then_some(self.on.as_str())
    }

    /// The part whose pin it serves; `None` on a wire.
    pub fn part(&self) -> Option<&str> {
        self.pin()
            .map(|on| on.rsplit_once('/').map_or(on, |(p, _)| p))
    }
}

/// Which way an instruction lines parts up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    Row,
    Column,
}

/// How a net is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetStyle {
    Wire,
    Label,
    /// Power ports (a rail's).
    Port,
    /// A bus wire with entries (a bus's style, by its key; plan 2.C).
    Bus,
    /// Wired within each group of its pins (a region's, else pins within
    /// the local reach of each other), each group given one label, or a
    /// rail's port, on its wire (plan 18.B, #1586).
    Grouped,
}

/// The connectivity patterns drawn in canonical shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdiomKind {
    /// A capacitor between a pin's supply and ground.
    Decoupling,
    PullUp,
    PullDown,
    /// Two resistors in series between rails or a signal and a rail, their
    /// middle read by a pin.
    Divider,
    /// A crystal or resonator with its load capacitors.
    Crystal,
    /// An LED and its resistor.
    LedResistor,
    RcFilter,
    LcFilter,
    /// A resistor from an amplifier's output back to its inverting input.
    Feedback,
    /// A resistor in series with a driving pin.
    SeriesTermination,
    /// A connector on its sheet's edge.
    Connector,
    /// A buck converter's power stage: the inductor across the page from
    /// the switch pin, the catch diode standing under the switch node, the
    /// output capacitors standing on the inductor's far end.
    Buck,
    /// An op-amp stage: its feedback elements across the page above the
    /// amplifier, its input element across the page into the inverting
    /// input.
    OpampStage,
}

impl IdiomKind {
    pub const ALL: [IdiomKind; 13] = [
        IdiomKind::Decoupling,
        IdiomKind::PullUp,
        IdiomKind::PullDown,
        IdiomKind::Divider,
        IdiomKind::Crystal,
        IdiomKind::LedResistor,
        IdiomKind::RcFilter,
        IdiomKind::LcFilter,
        IdiomKind::Feedback,
        IdiomKind::SeriesTermination,
        IdiomKind::Connector,
        IdiomKind::Buck,
        IdiomKind::OpampStage,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            IdiomKind::Decoupling => "decoupling",
            IdiomKind::PullUp => "pull_up",
            IdiomKind::PullDown => "pull_down",
            IdiomKind::Divider => "divider",
            IdiomKind::Crystal => "crystal",
            IdiomKind::LedResistor => "led_resistor",
            IdiomKind::RcFilter => "rc_filter",
            IdiomKind::LcFilter => "lc_filter",
            IdiomKind::Feedback => "feedback",
            IdiomKind::SeriesTermination => "series_termination",
            IdiomKind::Connector => "connector",
            IdiomKind::Buck => "buck",
            IdiomKind::OpampStage => "opamp_stage",
        }
    }
}

/// An idiom an instruction asks for, or `none`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdiomChoice {
    None,
    #[serde(untagged)]
    Kind(IdiomKind),
}

/// What an agent says about the drawing. Subjects are part keys (a
/// component's key names all its units); nets are net keys.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Instruction {
    /// Put the parts on the sheet so named, made if new.
    Sheet { parts: Vec<String>, sheet: String },
    /// The parts to that side of `of`.
    Beside {
        parts: Vec<String>,
        of: String,
        side: Side,
    },
    /// The parts close to a pin (`<part key>/<pin>`) or a part.
    Near { parts: Vec<String>, to: String },
    /// The parts lined up: by their bodies, or where a subject is a pin
    /// (`<part key>/<number>`), by those pins' ends.
    Align { parts: Vec<String>, axis: Axis },
    /// The parts kept together as one cluster.
    Group { parts: Vec<String> },
    /// The parts on that edge of their sheet.
    Edge { parts: Vec<String>, side: Side },
    /// The parts' rotation and mirror.
    Orient {
        parts: Vec<String>,
        rotation: u16,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        mirror: bool,
    },
    /// How a net is drawn; with `bus` (plan 18.C: `net N bus BUS`), the
    /// bus it is drawn in, where it is a member of more than one.
    Net {
        net: String,
        style: NetStyle,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bus: Option<String>,
        /// Wires drawn past the crowding and length limits (`net N wire
        /// force`, ryueda 15.E); never through a part (no way is still
        /// refused).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
    },
    /// The parts drawn as an idiom, or never as one.
    Idiom {
        parts: Vec<String>,
        kind: IdiomChoice,
    },
    /// The parts may run against the default flow.
    Flow { parts: Vec<String> },
    /// The parts nudged by whole grid steps from where they stand: a move
    /// only (lasting, it would nudge them again on every layout). Each
    /// takes the cluster it leads along, unless `alone`: then exactly the
    /// parts named go exactly there, or the move is refused (ryueda 25.D).
    Shift {
        parts: Vec<String>,
        side: Side,
        steps: u16,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        alone: bool,
    },
    /// The parts drawn as one region so titled; the agent's, never
    /// proposed again.
    Region { title: String, parts: Vec<String> },
    /// The parts in no region the agent named: proposed again.
    RegionNone { parts: Vec<String> },
    /// A region's title, by the region's ID: applied once the layout's
    /// regions are made, so a region made in the same batch can be titled
    /// (format 5, plan 3.A).
    Title { region: String, title: String },
    /// A sheet's paper, pinned: never fitted again.
    Paper {
        sheet: String,
        size: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        orientation: Option<Orientation>,
    },
    /// The parts' text field (or both) on that side of the body: the
    /// first free place there (lasting).
    Text {
        parts: Vec<String>,
        field: TextField,
        side: Side,
    },
    /// A note: one line of text in a region (`region:<id>`) or on a sheet
    /// (its ID), placed by the engine (format 4).
    Note { on: String, text: String },
    /// A label of `net` on its wiring (plan 18.B, #1586): at a pin
    /// (`at`, `<part key>/<number>`: at its end, or on the wire leaving
    /// it), pointing `side` where it can; or within a region
    /// (`region:<id>`) or a sheet (its ID) (`in`). A net may take any
    /// number; format 6.
    Label {
        net: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<Side>,
        #[serde(default, rename = "in", skip_serializing_if = "Option::is_none")]
        within: Option<String>,
    },
}

/// The longest a region's title may be, in characters (plan 3.A).
pub const TITLE_MAX: usize = 60;

/// The longest a note may be, in characters.
pub const NOTE_MAX: usize = 120;

/// Which of a part's text fields an instruction places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TextField {
    Refdes,
    Value,
    /// Both, as one block.
    Both,
}

impl TextField {
    pub fn as_str(self) -> &'static str {
        match self {
            TextField::Refdes => "refdes",
            TextField::Value => "value",
            TextField::Both => "both",
        }
    }

    /// Whether it places field `name` (`refdes`, `value`).
    pub fn covers(self, name: &str) -> bool {
        self == TextField::Both || self.as_str() == name
    }
}

impl Instruction {
    /// The parts it names (a net's instruction names none).
    pub fn parts(&self) -> &[String] {
        match self {
            Instruction::Sheet { parts, .. }
            | Instruction::Beside { parts, .. }
            | Instruction::Near { parts, .. }
            | Instruction::Align { parts, .. }
            | Instruction::Group { parts }
            | Instruction::Edge { parts, .. }
            | Instruction::Orient { parts, .. }
            | Instruction::Idiom { parts, .. }
            | Instruction::Flow { parts }
            | Instruction::Shift { parts, .. }
            | Instruction::Region { parts, .. }
            | Instruction::RegionNone { parts }
            | Instruction::Text { parts, .. } => parts,
            Instruction::Net { .. }
            | Instruction::Paper { .. }
            | Instruction::Note { .. }
            | Instruction::Label { .. }
            | Instruction::Title { .. } => &[],
        }
    }

    /// Everything it names: its parts, and the part, pin or net it is
    /// relative to.
    pub fn subjects(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self.parts().iter().map(String::as_str).collect();
        match self {
            Instruction::Beside { of, .. } => out.push(of),
            Instruction::Near { to, .. } => out.push(to),
            Instruction::Net { net, .. } => out.push(net),
            Instruction::Paper { sheet, .. } => out.push(sheet),
            Instruction::Note { on, .. } => out.push(on),
            Instruction::Label {
                net, at, within, ..
            } => {
                out.push(net);
                out.extend(at.as_deref());
                out.extend(within.as_deref());
            }
            _ => {}
        }
        out
    }

    /// Its verb, as `place` takes it.
    pub fn verb(&self) -> &'static str {
        match self {
            Instruction::Sheet { .. } => "sheet",
            Instruction::Beside { .. } => "beside",
            Instruction::Near { .. } => "near",
            Instruction::Align { .. } => "align",
            Instruction::Group { .. } => "group",
            Instruction::Edge { .. } => "edge",
            Instruction::Orient { .. } => "orient",
            Instruction::Net { .. } => "net",
            Instruction::Idiom { .. } => "idiom",
            Instruction::Flow { .. } => "flow",
            Instruction::Shift { .. } => "shift",
            Instruction::Region { .. }
            | Instruction::RegionNone { .. }
            | Instruction::Title { .. } => "region",
            Instruction::Paper { .. } => "paper",
            Instruction::Text { .. } => "text",
            Instruction::Note { .. } => "note",
            Instruction::Label { .. } => "label",
        }
    }
}

impl Layout {
    /// The layout less the parts and nets `named` names: their places,
    /// text, places in regions, labels and wires (ryueda 21.A, #802). A
    /// stored layout that breaks a rule seeds the next lay-out without
    /// what the rule names, which the engine then places and draws again
    /// as new; everything else keeps its place. A region left with no
    /// part, unless named by the agent, goes too.
    pub fn without(&self, named: &std::collections::BTreeSet<String>) -> Layout {
        let mut l = self.clone();
        l.placed.retain(|k, _| !named.contains(k));
        l.text.retain(|k, _| !named.contains(k));
        for r in l.regions.values_mut() {
            r.parts.retain(|k| !named.contains(k));
        }
        l.regions.retain(|_, r| !r.parts.is_empty() || r.named);
        l.labels.retain(|k, _| !named.contains(k));
        l.routes.retain(|k, _| !named.contains(k));
        l
    }

    /// Whether a lasting instruction names a pin (a pin-level `align`),
    /// which an older reader would take for a part that isn't there.
    pub fn names_pins(&self) -> bool {
        self.instructions
            .values()
            .any(|i| matches!(i, Instruction::Align { parts, .. } if parts.iter().any(|p| p.contains('/'))))
    }

    /// The lowest layout format that holds it: 6 for a label on a wire, a
    /// `label` instruction or a grouped net (plan 18.B); 5 for a region title by
    /// ID (plan 3.A); 4 for an off-sheet connector, a drawn bus, a note or
    /// an instruction format 4 brings (plan 2.C); 3 for regions, a sheet's
    /// own paper or an instruction format 3 brings; 2 for a lasting
    /// pin-level `align`; else 1.
    pub fn format(&self) -> u64 {
        // Plan 18.C: a bus of more than two ends (more than one trunk
        // run), or ending at a bus pin.
        if self
            .buses
            .values()
            .flat_map(|by| by.values())
            .any(|b| !b.pins.is_empty() || b.trunk.len() > 1)
            || !self.harnesses.is_empty()
            || self
                .instructions
                .values()
                .any(|i| matches!(i, Instruction::Net { bus: Some(_), .. }))
        {
            return 7;
        }
        let six = self.labels.values().flatten().any(Label::on_wire)
            || self.instructions.values().any(|i| {
                matches!(
                    i,
                    Instruction::Label { .. }
                        | Instruction::Net {
                            style: NetStyle::Grouped,
                            ..
                        }
                )
            });
        if six {
            return 6;
        }
        if self
            .instructions
            .values()
            .any(|i| matches!(i, Instruction::Title { .. }))
        {
            return 5;
        }
        let four = self
            .labels
            .values()
            .flatten()
            .any(|l| l.kind == LabelKind::OffSheet)
            || !self.buses.is_empty()
            || !self.notes.is_empty()
            || self.instructions.values().any(|i| {
                matches!(
                    i,
                    Instruction::Note { .. }
                        | Instruction::Net {
                            style: NetStyle::Bus,
                            ..
                        }
                )
            });
        if four {
            return 4;
        }
        let three = !self.regions.is_empty()
            || !self.before.is_empty()
            || self
                .sheets
                .values()
                .any(|s| s.size.is_some() || s.orientation.is_some() || s.pinned)
            || self.instructions.values().any(|i| {
                matches!(
                    i,
                    Instruction::Region { .. }
                        | Instruction::RegionNone { .. }
                        | Instruction::Paper { .. }
                        | Instruction::Text { .. }
                )
            });
        if three {
            3
        } else if self.names_pins() {
            2
        } else {
            1
        }
    }

    /// The region each part is in, by part key.
    pub fn region_of(&self) -> BTreeMap<&str, &str> {
        self.regions
            .iter()
            .flat_map(|(id, r)| r.parts.iter().map(move |k| (k.as_str(), id.as_str())))
            .collect()
    }

    /// The layout as its file holds it: each part in a region placed
    /// relative to the region's origin.
    pub fn relative(&self) -> Layout {
        self.shifted(-1)
    }

    /// The layout in sheet coordinates, from its file's form.
    pub fn absolute(&self) -> Layout {
        self.shifted(1)
    }

    fn shifted(&self, sign: Nm) -> Layout {
        let mut out = self.clone();
        for r in self.regions.values() {
            for k in &r.parts {
                if let Some(p) = out.placed.get_mut(k) {
                    p.at = [p.at[0] + sign * r.at[0], p.at[1] + sign * r.at[1]];
                }
                // Where it stood before an instruction, in its region now.
                for list in out.before.values_mut() {
                    if let Some(p) = list.get_mut(k) {
                        p.at = [p.at[0] + sign * r.at[0], p.at[1] + sign * r.at[1]];
                    }
                }
            }
        }
        // A note on a region stands in it as its parts do (plan 2.C).
        for (id, n) in &mut out.notes {
            let Some(Instruction::Note { on, .. }) = self.instructions.get(id) else {
                continue;
            };
            let Some(r) = on.strip_prefix("region:").and_then(|r| self.regions.get(r)) else {
                continue;
            };
            n.at = [n.at[0] + sign * r.at[0], n.at[1] + sign * r.at[1]];
        }
        out
    }
}

/// The next instruction ID: one past the largest `i<n>`.
pub fn next_id(ids: impl IntoIterator<Item = impl AsRef<str>>) -> String {
    let n = ids
        .into_iter()
        .filter_map(|id| id.as_ref().strip_prefix('i')?.parse::<u64>().ok())
        .max()
        .unwrap_or(0);
    format!("i{}", n + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `before` round-trips and makes the file format 3.
    #[test]
    fn before_is_format_3() {
        let mut l = Layout::default();
        l.before.insert(
            "i1".into(),
            [(
                "r1".to_owned(),
                Placed {
                    sheet: "s1".into(),
                    at: [0, 0],
                    rotation: 0,
                    mirror: false,
                    held: false,
                },
            )]
            .into(),
        );
        assert_eq!(l.format(), 3);
        let text = serde_json::to_string(&l).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&text).unwrap(), l);
    }

    /// `text` reads and writes as JSON, and a layout holding one is format 3.
    #[test]
    fn a_text_instruction_round_trips_at_format_3() {
        let ins = Instruction::Text {
            parts: vec!["r1".into()],
            field: TextField::Both,
            side: Side::Left,
        };
        let json = serde_json::to_value(&ins).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"op": "text", "parts": ["r1"], "field": "both", "side": "left"})
        );
        assert_eq!(serde_json::from_value::<Instruction>(json).unwrap(), ins);
        let mut l = Layout::default();
        l.instructions.insert("i1".into(), ins);
        assert_eq!(l.format(), 3);
        assert_eq!(l.instructions["i1"].verb(), "text");
    }
    use serde_json::json;

    /// A label instruction and a label on a wire round-trip, and either,
    /// or a grouped net, makes the layout format 6 (plan 18.B).
    #[test]
    fn labels_on_wires_and_grouped_nets_are_format_6() {
        let at: Instruction = serde_json::from_value(json!({
            "op": "label", "net": "rail:gnd", "at": "u1/4", "side": "left"
        }))
        .unwrap();
        assert_eq!(at.verb(), "label");
        assert_eq!(at.subjects(), ["rail:gnd", "u1/4"]);
        assert!(at.parts().is_empty());
        let within: Instruction =
            serde_json::from_value(json!({"op": "label", "net": "n1", "in": "region:r2"})).unwrap();
        assert_eq!(within.subjects(), ["n1", "region:r2"]);
        assert_eq!(
            serde_json::to_value(&within).unwrap(),
            json!({"op": "label", "net": "n1", "in": "region:r2"})
        );
        let grouped: Instruction =
            serde_json::from_value(json!({"op": "net", "net": "rail:gnd", "style": "grouped"}))
                .unwrap();
        for ins in [at, within, grouped] {
            let mut l = Layout::default();
            l.instructions.insert("i1".into(), ins);
            assert_eq!(l.format(), 6);
        }
        let mut l = Layout::default();
        let on = wire_anchor("s1", [2_540_000, -1_270_000]);
        assert_eq!(on, "wire:s1@2540000,-1270000");
        let label = Label {
            sheet: "s1".into(),
            at: [2_540_000, -1_270_000],
            side: Side::Right,
            kind: LabelKind::Net,
            on,
            text: "SDA".into(),
        };
        assert!(label.on_wire());
        assert_eq!(label.pin(), None);
        assert_eq!(label.part(), None);
        l.labels.insert("n1".into(), vec![label]);
        assert_eq!(l.format(), 6);
        let back: Layout = serde_json::from_value(serde_json::to_value(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        let pin = Label {
            on: "u1/4".into(),
            ..l.labels["n1"][0].clone()
        };
        assert_eq!((pin.pin(), pin.part()), (Some("u1/4"), Some("u1")));
    }

    #[test]
    fn instructions_read_and_write_by_op() {
        let i: Instruction = serde_json::from_value(
            json!({"op": "beside", "parts": ["c1"], "of": "u1", "side": "left"}),
        )
        .unwrap();
        assert_eq!(i.subjects(), ["c1", "u1"]);
        let idiom: Instruction =
            serde_json::from_value(json!({"op": "idiom", "parts": ["r1"], "kind": "none"}))
                .unwrap();
        assert_eq!(
            idiom,
            Instruction::Idiom {
                parts: vec!["r1".into()],
                kind: IdiomChoice::None
            }
        );
        let pull: Instruction =
            serde_json::from_value(json!({"op": "idiom", "parts": ["r1"], "kind": "pull_up"}))
                .unwrap();
        assert_eq!(
            serde_json::to_value(&pull).unwrap(),
            json!({"op": "idiom", "parts": ["r1"], "kind": "pull_up"})
        );
        assert!(
            serde_json::from_value::<Instruction>(json!({"op": "sheet", "parts": [], "x": 1}))
                .is_err()
        );
        assert_eq!(next_id(["i1", "i9", "x"]), "i10");
        assert_eq!(next_id(Vec::<String>::new()), "i1");
    }

    #[test]
    fn regions_place_their_parts_relative_to_their_origin() {
        let mut l = Layout::default();
        l.sheets
            .insert("s1".into(), Sheet::new("Sheet 1".into(), [0, 0]));
        let placed = |at| Placed {
            sheet: "s1".into(),
            at,
            rotation: 0,
            mirror: false,
            held: false,
        };
        l.placed.insert("u1".into(), placed([30, 40]));
        l.placed.insert("port:a".into(), placed([5, 5]));
        l.regions.insert(
            "r1".into(),
            Region {
                sheet: "s1".into(),
                at: [10, 20],
                frame: crate::geom::Rect::new([0, 0], [50, 60]),
                title: "U1 LAN8710A".into(),
                named: false,
                parts: vec!["u1".into()],
            },
        );
        let rel = l.relative();
        assert_eq!(rel.placed["u1"].at, [20, 20]);
        assert_eq!(rel.placed["port:a"].at, [5, 5], "a port is in no region");
        assert_eq!(rel.absolute(), l);
        assert_eq!(l.format(), 3);
        let mut plain = l.clone();
        plain.regions.clear();
        assert_eq!(plain.format(), 1);
        let paper: Instruction = serde_json::from_value(
            json!({"op": "paper", "sheet": "s2", "size": "a3", "orientation": "portrait"}),
        )
        .unwrap();
        assert_eq!(paper.subjects(), ["s2"]);
        plain.instructions.insert("i1".into(), paper);
        assert_eq!(plain.format(), 3);
        let none: Instruction =
            serde_json::from_value(json!({"op": "region_none", "parts": ["r1"]})).unwrap();
        assert_eq!(none.verb(), "region");
        let mut sized = Layout::default();
        let mut s = Sheet::new("Sheet 1".into(), [0, 0]);
        s.size = Some("a4".into());
        sized.sheets.insert("s1".into(), s);
        assert_eq!(sized.format(), 3);
        assert_eq!(
            serde_json::to_value(&sized.sheets["s1"]).unwrap(),
            json!({"name": "Sheet 1", "at": [0, 0], "size": "a4"})
        );
    }

    #[test]
    fn layouts_leave_out_what_is_empty() {
        let mut l = Layout::default();
        assert_eq!(serde_json::to_value(&l).unwrap(), json!({}));
        l.placed.insert(
            "r1".into(),
            Placed {
                sheet: "s1".into(),
                at: [0, 0],
                rotation: 0,
                mirror: false,
                held: false,
            },
        );
        assert_eq!(
            serde_json::to_value(&l).unwrap(),
            json!({"placed": {"r1": {"sheet": "s1", "at": [0, 0]}}})
        );
    }

    #[test]
    fn an_off_sheet_connector_makes_a_layout_format_4_and_reads_back() {
        let mut l = Layout::default();
        l.sheets
            .insert("s1".into(), Sheet::new("Sheet 1".into(), [0, 0]));
        assert_eq!(l.format(), 1);
        l.labels.insert(
            "n1".into(),
            vec![Label {
                sheet: "s1".into(),
                at: [0, 0],
                side: Side::Right,
                kind: LabelKind::OffSheet,
                on: "u1/3".into(),
                text: "SDA".into(),
            }],
        );
        assert_eq!(l.format(), 4);
        let json = serde_json::to_value(&l).unwrap();
        assert_eq!(json["labels"]["n1"][0]["kind"], "off_sheet");
        assert_eq!(serde_json::from_value::<Layout>(json).unwrap(), l);
    }

    #[test]
    fn a_drawn_bus_makes_format_4_and_reads_back() {
        let mut l = Layout::default();
        l.buses.insert(
            "bus:d".into(),
            BTreeMap::from([(
                "s1".into(),
                DrawnBus {
                    stub: 2_540_000,
                    trunk: vec![vec![[0, 0], [10 * 1_270_000, 0]]],
                    entries: vec![BusEntry {
                        net: "d0".into(),
                        on: "u1/3".into(),
                        at: [-2_540_000, 0],
                        side: Side::Right,
                    }],
                    pins: vec![],
                    connector: None,
                },
            )]),
        );
        assert_eq!(l.format(), 4);
        let json = serde_json::to_value(&l).unwrap();
        assert_eq!(serde_json::from_value::<Layout>(json).unwrap(), l);
        // Plan 18.C: a bus ending at a bus pin, or of more than two ends,
        // is format 7.
        let mut seven = l.clone();
        let d = seven.buses.get_mut("bus:d").unwrap().get_mut("s1").unwrap();
        d.trunk.push(vec![[0, 0], [0, 1_270_000]]);
        assert_eq!(seven.format(), 7);
        let json = serde_json::to_value(&seven).unwrap();
        assert_eq!(serde_json::from_value::<Layout>(json).unwrap(), seven);
    }

    #[test]
    fn a_note_round_trips_and_makes_format_4() {
        let note: Instruction = serde_json::from_value(serde_json::json!({
            "op": "note", "on": "region:r2", "text": "Keep C4 within 2 mm of U1"
        }))
        .unwrap();
        assert_eq!(note.verb(), "note");
        assert_eq!(note.subjects(), vec!["region:r2"]);
        let mut l = Layout::default();
        l.instructions.insert("i1".into(), note);
        assert_eq!(l.format(), 4);
        l.notes.insert(
            "i1".into(),
            PlacedNote {
                sheet: "s1".into(),
                at: [0, 0],
            },
        );
        let back: Layout = serde_json::from_value(serde_json::to_value(&l).unwrap()).unwrap();
        assert_eq!(back, l);
    }
    /// A note on a region is kept relative to the region's origin in the
    /// file, as its parts are, so the region's move is one key; a note on
    /// a sheet stays where it is.
    #[test]
    fn a_regions_note_is_relative_to_it_in_the_file() {
        let mut l = Layout::default();
        l.regions.insert(
            "r2".into(),
            Region {
                sheet: "s1".into(),
                at: [100, 200],
                frame: Rect::new([0, 0], [500, 500]),
                title: "F".into(),
                named: false,
                parts: Vec::new(),
            },
        );
        for (id, on) in [("i1", "region:r2"), ("i2", "s1")] {
            l.instructions.insert(
                id.into(),
                Instruction::Note {
                    on: on.into(),
                    text: "x".into(),
                },
            );
            l.notes.insert(
                id.into(),
                PlacedNote {
                    sheet: "s1".into(),
                    at: [150, 260],
                },
            );
        }
        let rel = l.relative();
        assert_eq!(rel.notes["i1"].at, [50, 60]);
        assert_eq!(rel.notes["i2"].at, [150, 260]);
        assert_eq!(rel.absolute(), l);
        // The region moved in the file: its note with it.
        let mut moved = rel.clone();
        moved.regions.get_mut("r2").unwrap().at = [300, 0];
        assert_eq!(moved.absolute().notes["i1"].at, [350, 60]);
    }
}

#[cfg(test)]
mod without_tests {
    #[test]
    fn without_drops_what_it_names_and_keeps_the_rest() {
        let b = crate::testing::seeded(3, 4);
        let l = crate::engine::lay_out(&b).unwrap().layout;
        let part = l.placed.keys().next().unwrap().clone();
        let net = l.routes.keys().next().unwrap().clone();
        let named: std::collections::BTreeSet<String> = [part.clone(), net.clone()].into();
        let w = l.without(&named);
        assert!(!w.placed.contains_key(&part) && !w.text.contains_key(&part));
        assert!(!w.routes.contains_key(&net) && !w.labels.contains_key(&net));
        assert!(w.regions.values().all(|r| !r.parts.contains(&part)));
        for (k, p) in &l.placed {
            if *k != part {
                assert_eq!(w.placed.get(k), Some(p), "{k}");
            }
        }
        assert_eq!(w.sheets, l.sheets);
        assert_eq!(w.instructions, l.instructions);
        // Nothing named, nothing gone.
        assert_eq!(l.without(&Default::default()), l);
    }
}
