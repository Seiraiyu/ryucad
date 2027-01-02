//! The import model: what every reader gives and the writer takes, in
//! ryueda's units already (nanometres, millidegrees, y up). Collections
//! are ordered maps, so the same source gives the same model.

use crate::conn::{Direction, Polarity};
use crate::error::Code;
use crate::fault::Fault;
use crate::footprint::Footprint;
use crate::libcomp::LibComp;
use crate::symbol::Symbol;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Which tool a source is.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    Kicad,
    Altium,
    /// An IPC-2581 board, from any writer (Allegro's, OrCAD X's, Zuken's).
    Ipc2581,
    /// An EDIF 2 0 0 schematic (Capture's cap2edif).
    Edif,
}

/// A source item's own identity: what it is and the source's key for it
/// (a KiCad UUID path, a sheet file and a label's name).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub kind: &'static str,
    pub key: String,
}

impl Key {
    pub fn new(kind: &'static str, key: impl Into<String>) -> Key {
        Key {
            kind,
            key: key.into(),
        }
    }
}

/// Library items, keyed by the text stage 0 makes their IDs from
/// (`<library> <item>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Library {
    pub symbols: BTreeMap<String, Symbol>,
    pub footprints: BTreeMap<String, LibFootprint>,
    /// By the group key [`crate::kicad`]'s grouping makes.
    pub components: BTreeMap<String, LibCompSpec>,
    /// SPICE files the library components' bindings name, by file name
    /// (a design import's `Sim.Library` files, ryueda 22.C): the writer
    /// stores them in `library/spice/`.
    pub spice: BTreeMap<String, std::sync::Arc<[u8]>>,
}

/// A footprint and the bytes of the models it places, in the order of
/// its `models` (each entry's model is filled in by the writer).
#[derive(Clone, Debug, PartialEq)]
pub struct LibFootprint {
    pub footprint: Footprint,
    /// Each model's bytes and the path they were read from.
    pub models: Vec<(Arc<[u8]>, String)>,
}

/// A library component: its symbol and footprints by their keys in
/// [`Library`], and the rest of its fields as written.
#[derive(Clone, Debug, PartialEq)]
pub struct LibCompSpec {
    pub symbol: String,
    pub footprints: Vec<String>,
    /// `symbol` and `footprints` are the writer's to fill.
    pub fields: LibComp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Design {
    pub name: String,
    pub root: Key,
    pub blocks: BTreeMap<Key, Block>,
    /// Project-wide nets, by name.
    pub rails: BTreeSet<String>,
    /// By name: the class's description.
    pub classes: BTreeMap<String, String>,
    /// Harness types the source defines (plan 18.C), written to the
    /// project's own library.
    pub harnesses: BTreeMap<Key, HarnessType>,
}

/// A harness type: its name and members in order.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessType {
    pub name: String,
    pub members: Vec<HarnessMember>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HarnessMember {
    /// A net's name, a bus's notation (`D[0..7]`), or a nested type's
    /// member name.
    pub name: String,
    pub kind: crate::harness::MemberKind,
    /// A harness member's type, of the design's `harnesses`.
    pub of: Option<Key>,
}

/// A harness of a block: its type and each leaf's net (`SPI.SCK` → a
/// net of the block).
#[derive(Clone, Debug, PartialEq)]
pub struct Harness {
    pub name: String,
    pub ty: Key,
    pub bind: BTreeMap<String, Key>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Block {
    pub name: String,
    pub ports: BTreeMap<Key, Port>,
    pub nets: BTreeMap<Key, Net>,
    pub buses: BTreeMap<Key, Bus>,
    /// Its harnesses (plan 18.C).
    pub harnesses: BTreeMap<Key, Harness>,
    pub components: BTreeMap<Key, Component>,
    pub instances: BTreeMap<Key, Instance>,
    pub drawing: Option<Drawing>,
    /// Properties the source's sheet sets (its title block's fields,
    /// plan 18.A): the root block's.
    pub properties: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub direction: Direction,
    /// A bus port's bus, or a harness port's harness, of the same block
    /// (plan 18.C): the key's kind (`bus`, `harness`) says which; `None`
    /// for a port of one net.
    pub bus: Option<Key>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    pub name: String,
    /// A class by name.
    pub class: Option<String>,
    /// The other half of a pair, and which half this is.
    pub pair: Option<(Key, Polarity)>,
    /// Its impedance target as ryueda writes one (`50 Ohm`; ryueda 16.J).
    pub impedance: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bus {
    pub name: String,
    pub nets: Vec<Key>,
}

/// What a pin or an instance's port meets.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum To {
    Net(Key),
    /// A rail, by name.
    Rail(String),
    Port(Key),
    /// A bus of the block, for an instance's bus port (plan 18.C).
    Bus(Key),
    /// A harness of the block, for an instance's harness port.
    Harness(Key),
    Nc,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Component {
    /// The library component's key in [`Library::components`].
    pub of: String,
    pub refdes: String,
    /// A footprint's key in [`Library::footprints`]: one of its library
    /// component's.
    pub footprint: Option<String>,
    pub value: Option<String>,
    pub parameters: BTreeMap<String, String>,
    pub tags: BTreeSet<String>,
    /// By pin number.
    pub pins: BTreeMap<String, To>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub of: Key,
    pub name: String,
    pub ports: BTreeMap<Key, To>,
    /// Designators below this instance that differ from their
    /// component's own: by the path of model keys from this instance's
    /// block down (instances, then the component).
    pub overrides: BTreeMap<Vec<Key>, String>,
}

/// The source's drawing of a block: each part's place and sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    /// Each sheet's name and paper (`a4`, `ansi_b`), in the source's order.
    pub sheets: Vec<(String, String)>,
    /// By part: a component and its unit (none for a symbol of one
    /// unit), or an instance with no unit.
    pub parts: BTreeMap<(Key, Option<u32>), Drawn>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drawn {
    /// Its sheet, by index into [`Drawing::sheets`].
    pub sheet: usize,
    /// The part's origin on its sheet, nm, y up, from the sheet's lower
    /// left.
    pub at: [i64; 2],
    /// The source's transform from the part's frame to the sheet's (rows),
    /// y up.
    pub matrix: [[i64; 2]; 2],
}

/// A board of the design.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    pub name: String,
    pub outline: crate::board::file::Contour,
    pub cutouts: Vec<crate::board::file::Contour>,
    pub stackup: Option<crate::board::stackup::Stackup>,
    /// The board's own preset: the writer names it.
    pub preset: crate::board::preset::Preset,
    /// The board's rule defaults, and each class's by its name.
    pub rules: crate::board::rules::RuleSet,
    pub class_rules: BTreeMap<String, crate::board::rules::RuleSet>,
    /// Rules scoped by query (ryueda 16.C, #1549: Altium's compound
    /// scopes), by ID; the writer turns their nets and classes into IDs.
    pub scoped: BTreeMap<String, ScopedRule>,
    /// Severities the source sets, by ryueda's codes (ryueda 16.J).
    pub severity: BTreeMap<String, crate::board::rules::Level>,
    /// The source's own checks it had turned off, by its names (ryueda
    /// 16.J): the import's answer says them.
    pub checks_off: Vec<String>,
    /// Classes of parts by ID, each the parts in it (ryueda 16.J).
    pub part_classes: BTreeMap<String, crate::query::Query>,
    /// Match groups by ID (ryueda 16.J).
    pub match_groups: BTreeMap<String, Matched>,
    /// Rooms; a scoped rule's `region` and `touching` name one by its
    /// key's text, which the writer turns into its ID (ryueda 16.J).
    pub rooms: BTreeMap<Key, crate::board::room::Room>,
    /// Where its via-in-pad rule came from (ryueda 23.C); `None` for a
    /// source that doesn't say.
    pub via_in_pad_from: Option<ViaInPadFrom>,
    /// By occurrence: the model keys of its instances from the root, then
    /// its component.
    pub placements: BTreeMap<Vec<Key>, crate::board::file::Placement>,
    pub tracks: BTreeMap<Key, (NetRef, crate::board::file::Track)>,
    pub vias: BTreeMap<Key, (NetRef, crate::board::file::Via)>,
    /// Holes, a plated one's net with it (#1383).
    pub holes: BTreeMap<Key, (Option<NetRef>, crate::board::file::Hole)>,
    pub pours: BTreeMap<Key, (NetRef, crate::board::pour::Pour)>,
    pub keepouts: BTreeMap<Key, crate::board::keepout::Keepout>,
    pub drawings: BTreeMap<Key, crate::footprint::Graphic>,
    /// The copper drawings that lie in the outline of a pour of their own
    /// net, with that net: planned only where they add to the copper
    /// there (`import::areas::add_nothing`, ryueda 27.C).
    pub in_pours: BTreeMap<Key, NetRef>,
    /// The copper texts whose outline here isn't the source's, and why
    /// (`truetype`, `barcode`, `special_string`): planned only where they
    /// lie clear (`import::areas::clear_texts`, ryueda 27.C).
    pub approximate: BTreeMap<Key, &'static str>,
    /// The copper as the source's own integers draw it, where the import
    /// rounds them (#2501): empty for a source that is read exactly.
    pub in_file: crate::altium::gap::InFile,
}

#[cfg(test)]
impl Board {
    /// A board of nothing.
    pub fn empty(name: &str) -> Board {
        Board {
            name: name.to_owned(),
            outline: crate::board::file::Contour {
                start: [0, 0],
                edges: Vec::new(),
            },
            cutouts: Vec::new(),
            stackup: None,
            preset: crate::board::preset::base_for(2),
            rules: Default::default(),
            class_rules: BTreeMap::new(),
            scoped: BTreeMap::new(),
            in_pours: BTreeMap::new(),
            approximate: BTreeMap::new(),
            in_file: Default::default(),
            severity: BTreeMap::new(),
            checks_off: Vec::new(),
            part_classes: BTreeMap::new(),
            match_groups: BTreeMap::new(),
            rooms: BTreeMap::new(),
            via_in_pad_from: None,
            placements: BTreeMap::new(),
            tracks: BTreeMap::new(),
            vias: BTreeMap::new(),
            holes: BTreeMap::new(),
            pours: BTreeMap::new(),
            keepouts: BTreeMap::new(),
            drawings: BTreeMap::new(),
        }
    }
}

/// A rule scoped by query as a source said it (ryueda 16.C): its
/// queries name nets and classes by the source's names; `nets` gives each
/// net name's reference, which the writer turns into the net's ID.
#[derive(Clone, Debug, PartialEq)]
pub struct ScopedRule {
    pub rule: crate::board::rules::Scoped,
    pub nets: BTreeMap<String, NetRef>,
}

/// Nets, and pairs by either half, matched in length (ryueda 16.J).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Matched {
    pub nets: Vec<NetRef>,
    pub pairs: Vec<NetRef>,
    pub tolerance_nm: i64,
}

/// Where a board's via-in-pad rule came from (ryueda 23.C, #1709): the
/// import's note says it, and an `Unchecked` board's vias already in
/// pads are waived (Q2109, answered by the coxswain under the owner's
/// take-the-recommended-option rule).
#[derive(Clone, Debug, PartialEq)]
pub enum ViaInPadFrom {
    /// The source's own rule: `said` names it (`ViasUnderSMD`, a
    /// `.kicad_dru` rule, the vias' protection).
    Rule { source: String, said: String },
    /// The source's DRC never judged vias in pads; `why` says so for the
    /// waivers' reason.
    Unchecked { source: String, why: String },
}

/// The net a track, via or pour is on: a pad's (by its occurrence and
/// number), or a rail's.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum NetRef {
    Pad(Vec<Key>, String),
    Rail(String),
}

/// A notice about the source: a warning naming the file and the item.
#[derive(Clone, Debug, PartialEq)]
pub struct Note(pub Fault);

impl Note {
    pub fn warning(code: Code, source: &str, item: &str, message: &str) -> Note {
        Note(
            Fault::warning(code, format!("{source}: {item}: {message}"))
                .with("source", source)
                .with("item", item),
        )
    }

    /// Adds a detail.
    pub fn with(self, key: &str, value: impl serde::Serialize) -> Note {
        Note(self.0.with(key, value))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Import {
    pub kind: SourceKind,
    pub library: Library,
    pub design: Option<Design>,
    pub boards: BTreeMap<Key, Board>,
    pub notes: Vec<Note>,
    /// Footprints the source names that the import doesn't hold, by
    /// (block, component): each its name and the source naming it. The
    /// writer finds each by name in the project's libraries (EDIF's
    /// `PCB Footprint`, ryueda 11.E), else says it is missing.
    pub footprint_names: BTreeMap<(Key, Key), (String, String)>,
    /// An Altium design's resolved net scope (ryueda 22.B).
    pub scope: Option<crate::import::record::NetScope>,
}

impl Import {
    pub fn new(kind: SourceKind) -> Import {
        Import {
            kind,
            library: Library::default(),
            design: None,
            boards: BTreeMap::new(),
            notes: Vec::new(),
            footprint_names: BTreeMap::new(),
            scope: None,
        }
    }

    pub fn note(&mut self, n: Note) {
        self.notes.push(n);
    }

    /// Every note, sorted by source, item and code, and a count by code;
    /// one naming the checks a source had turned off comes first (ryueda
    /// 16.J).
    pub fn notes_json(&self) -> Value {
        let mut list: Vec<Fault> = self.notes.iter().map(|n| n.0.clone()).collect();
        let key = |f: &Fault| {
            (
                f.error.details.get("reason").and_then(Value::as_str) != Some("checks_off"),
                f.error.details.get("source").map(Value::to_string),
                f.error.details.get("item").map(Value::to_string),
                serde_json::to_string(&f.error.code).unwrap_or_default(),
                f.error.message.clone(),
            )
        };
        list.sort_by_key(key);
        let mut counts: BTreeMap<String, usize> = BTreeMap::new();
        for f in &list {
            let code = serde_json::to_value(f.error.code).unwrap_or(Value::Null);
            *counts
                .entry(code.as_str().unwrap_or("").to_owned())
                .or_default() += 1;
        }
        json!({"counts": counts, "list": crate::fault::list(&list)})
    }
}

/// What a netless via's hole loses of its via: the field and why.
pub type Lost = (&'static str, &'static str);
pub const RINGLESS: Lost = (
    "via.mask",
    "a via of no net with no copper past its drill: a plated hole with no ring, its mask opening not kept",
);
pub const ONE_SIDE: Lost = (
    "via.tenting",
    "a via of no net tented on one side: ryueda's hole is tented on both",
);

/// A board with blind or buried vias has a preset that offers them
/// (#2394), as KiCad's import gives it; the note says so, since its
/// fabricator must offer them too. A board of through vias keeps its
/// preset's.
pub fn offer_blind_vias(b: &mut Board, source: &str, notes: &mut Vec<Note>) {
    let count = b
        .vias
        .values()
        .filter(|(_, v)| v.from.is_some() || v.to.is_some())
        .count();
    if count == 0 || b.preset.blind_vias {
        return;
    }
    b.preset.blind_vias = true;
    notes.push(
        Note::warning(
            Code::ImportBlindVias,
            source,
            "blind_vias",
            &format!(
                "{count} blind or buried vias: the board's preset offers them, so check that its fabricator does"
            ),
        )
        .with("count", count),
    );
}

/// A uniform through via of no net as a plated hole (#2052, ryueda 25.B),
/// its ring under the mask where the via's was on either side (`tented`:
/// front, back), and what it loses. One no wider than its drill leaves no
/// copper, so its hole has no ring; it is plated all the same, as Altium's
/// own drill layer lists minimal-clean's two. `None` for a via with no
/// drill.
pub fn netless_via(
    at: [i64; 2],
    drill_nm: i64,
    diameter_nm: i64,
    unused: crate::footprint::Unused,
    tented: [bool; 2],
) -> Option<(crate::board::file::Hole, Option<Lost>)> {
    let ring = diameter_nm > drill_nm;
    let lost = match (ring, tented) {
        (false, [true, true]) => None,
        (false, _) => Some(RINGLESS),
        (true, [a, b]) => (a != b).then_some(ONE_SIDE),
    };
    let hole = crate::board::file::Hole {
        at,
        drill_nm,
        plated: true,
        pad_nm: ring.then_some(diameter_nm),
        net: None,
        unused: if ring { unused } else { Default::default() },
        tented: ring && (tented[0] || tented[1]),
        mcad: None,
    };
    (drill_nm > 0).then_some((hole, lost))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_sorts_its_notes_and_counts_them() {
        let mut m = Import::new(SourceKind::Kicad);
        m.note(Note::warning(
            Code::ImportDropped,
            "b.kicad_pcb",
            "dimension",
            "dimensions aren't held",
        ));
        m.note(Note::warning(
            Code::ImportDropped,
            "a.kicad_sch",
            "image",
            "images aren't held",
        ));
        m.note(Note::warning(
            Code::ImportRenamed,
            "a.kicad_sch",
            "net:/x y",
            "renamed",
        ));
        let v = m.notes_json();
        assert_eq!(v["counts"]["import_dropped"], 2);
        assert_eq!(v["counts"]["import_renamed"], 1);
        assert_eq!(v["list"][0]["details"]["source"], "a.kicad_sch");
        assert_eq!(v["list"][0]["code"], "import_dropped");
        assert_eq!(v["list"][2]["details"]["source"], "b.kicad_pcb");
    }
}
