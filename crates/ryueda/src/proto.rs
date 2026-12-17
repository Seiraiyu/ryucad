//! The requests the CLI and the daemon share, and what `version` says:
//! one definition, so they never diverge.

use crate::error::{Code, Error, Result};
use ryu_session::live::Kind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use ryu_session::rpc::Answer;

/// The protocol version. A CLI and a daemon talk only when theirs match.
pub const PROTOCOL_VERSION: u32 = 1;

/// What `ryueda version` reports. Its `ryueda` key is how a client tells
/// a ryueda daemon from another product's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionInfo {
    pub ryueda: String,
    pub commit: String,
    pub target: String,
    pub protocol: u32,
    /// [`crate::OUTPUT_SCHEMA`]: the shape of the answers other tools
    /// read (0 from a ryueda before it was said).
    #[serde(default)]
    pub schema_outputs: u64,
    /// The agent skills this build ships (ryueda 15.F): how many, and
    /// build.rs's hash of their files (empty from a ryueda before them).
    #[serde(default)]
    pub skills: SkillsInfo,
}

/// [`VersionInfo::skills`]: the same shape as ryucad's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillsInfo {
    pub count: usize,
    pub hash: String,
}

impl VersionInfo {
    /// This binary's version information.
    pub fn current() -> Self {
        Self {
            ryueda: env!("CARGO_PKG_VERSION").to_owned(),
            commit: env!("RYUEDA_COMMIT").to_owned(),
            target: env!("RYUEDA_TARGET").to_owned(),
            protocol: PROTOCOL_VERSION,
            schema_outputs: crate::OUTPUT_SCHEMA,
            skills: {
                let s = crate::skills::shipped();
                SkillsInfo {
                    count: s
                        .files
                        .iter()
                        .filter(|(p, _)| p.ends_with("/SKILL.md"))
                        .count(),
                    hash: s.hash.to_owned(),
                }
            },
        }
    }

    /// Whether `v` (a `version` object as JSON) is the same build: the same
    /// ryueda, commit and protocol. The target may differ, as ryucad's may.
    pub fn same_build(&self, v: &Value) -> bool {
        let me = json!(self);
        ["ryueda", "commit", "protocol"]
            .iter()
            .all(|k| v.get(k) == me.get(k))
    }
}

/// One conflict settled by `merge.resolve`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resolution {
    /// The conflict's ID, as `merge.status` gives it.
    pub conflict: String,
    /// `ours`, `theirs`, `value` (with `value`) or `repair` (with `repair`).
    pub choice: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair: Option<String>,
}

/// Every request a session answers, by JSON-RPC method name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum Request {
    /// The project, its libraries and their revisions.
    #[serde(rename = "project.info")]
    ProjectInfo {},
    /// The project's properties (text sets, `null` removes) and its
    /// schematic settings: the sheet's paper size and orientation.
    #[serde(rename = "project.edit")]
    ProjectEdit {
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        properties: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet_size: Option<crate::project::PaperSize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        orientation: Option<crate::project::Orientation>,
        /// Paper fit on or off (plan 2.A).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        fit: Option<bool>,
        /// The papers paper fit takes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sizes: Option<Vec<crate::project::PaperSize>>,
        /// The library alias whose style.json is the organisation's
        /// style; "" for none (plan 2.E).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style_from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Names a library project by alias, at a path relative to this one;
    /// or, with `url`, at `path` (`""` for its root) in another
    /// repository, fetched into the dependency cache.
    #[serde(rename = "lib.add")]
    LibAdd {
        alias: String,
        #[serde(default)]
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        url: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Fetches the repositories of libraries in other repositories (all,
    /// or the aliases named) into the dependency cache; writes nothing.
    #[serde(rename = "lib.fetch")]
    LibFetch {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        aliases: Vec<String>,
    },
    /// Moves pins (of the aliases named, or all) to `to` or each
    /// component's latest official label, and writes the lock again.
    #[serde(rename = "lib.update")]
    LibUpdate {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        aliases: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        /// From the cache as fetched, fetching nothing.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offline: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Every library with its revision, what it holds and its faults.
    #[serde(rename = "lib.list")]
    LibList {},
    /// Each pin older than its component's latest official label.
    #[serde(rename = "lib.outdated")]
    LibOutdated {},
    /// What each design places from other projects, at a revision and in
    /// each official release of it.
    #[serde(rename = "lib.uses")]
    LibUses {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// What a library alias's project has released, by component, with
    /// each one's labels latest first.
    #[serde(rename = "lib.parts")]
    LibParts { alias: String },
    /// A design's BOM: lines by component, label, value and footprint
    /// (design 629), flat or by block occurrence, as JSON or CSV.
    #[serde(rename = "bom.get")]
    BomGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        build: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        by_block: bool,
    },
    /// What changed in a design's BOM between two revisions.
    #[serde(rename = "bom.diff")]
    BomDiff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// Where a library project's component is used: by designs in this
    /// repository, in other checkouts, and in their releases.
    #[serde(rename = "bom.where_used")]
    BomWhereUsed {
        part: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        working: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        direct: bool,
        #[serde(default, rename = "in", skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_dependents: bool,
    },
    /// Pins components of library aliases (`<alias>/<component>`) at a
    /// release label, each one's latest official label (`latest`), or
    /// unpins them (`working`, a library in this repository only).
    #[serde(rename = "lib.pin")]
    LibPin {
        components: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        latest: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        working: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A library's symbols judged by the standards that apply to it (this
    /// project's own library by default, or one symbol).
    #[serde(rename = "lib.check")]
    LibCheck {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        symbol: Option<String>,
        /// One footprint (ryueda 7.F): only it is judged.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        footprint: Option<String>,
        /// Counts by code, no findings (#711).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        summary: bool,
        /// Only these codes' findings, and the symbols holding them.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codes: Vec<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A symbol called `name`, its ID from the name unless given, with
    /// `units` (1 by default) and a batch of ops applied.
    #[serde(rename = "symbol.create")]
    SymbolCreate {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        units: Option<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ops: Vec<Value>,
        /// The symbol's class (`resistor`, `ic`, …); on an edit `none`
        /// takes it off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        /// Draw it from the standards' template for this class first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        template: Option<String>,
        /// The pins a box template places (`number`, `name`, `type`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pins: Vec<crate::template::PinSpec>,
        /// A pin table drawn as a box (`--from-pins`, #1593); not with a
        /// template or its pins.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pin_table: Vec<crate::template::PinSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A batch of `add`, `remove`, `set` and `move` ops on a symbol's
    /// pins and graphics, and its name and unit count.
    #[serde(rename = "symbol.edit")]
    SymbolEdit {
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        units: Option<u32>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ops: Vec<Value>,
        /// The symbol's class (`resistor`, `ic`, …); on an edit `none`
        /// takes it off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "symbol.show")]
    SymbolShow {
        symbol: String,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "symbol.list")]
    SymbolList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
    },
    #[serde(rename = "symbol.delete")]
    SymbolDelete {
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "footprint.show")]
    FootprintShow { footprint: String },
    #[serde(rename = "footprint.list")]
    FootprintList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
    },
    /// A footprint called `name` in this project's library, its ID from
    /// the name unless given, with a batch of ops applied (ryueda 7.F).
    #[serde(rename = "footprint.create")]
    FootprintCreate {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// `smd`, `through` or `unspecified` (the default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mount: Option<String>,
        /// Its height above the board, a length (ryueda 9.C).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ops: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A footprint's fields and a batch of `add`, `remove`, `set` and
    /// `move` ops on its pads, graphics, keepouts, fields and models.
    #[serde(rename = "footprint.edit")]
    FootprintEdit {
        footprint: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        /// The whole list.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tags: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mount: Option<String>,
        /// The whole list (`board_only`, `exclude_from_pos`, …).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        flags: Option<Vec<String>>,
        /// Its height above the board, a length, or `none` (ryueda 9.C).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ops: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "footprint.delete")]
    FootprintDelete {
        footprint: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A footprint alone as PNG or SVG, drawn as a board draws it.
    #[serde(rename = "footprint.render")]
    FootprintRender {
        footprint: String,
        /// Layers bottom first; the side's copper, mask, silk, then drill
        /// and outline by default.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layers: Vec<String>,
        /// `top` (the default) or `bottom`, seen from below.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        /// The long side in pixels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        /// `png` or `svg`.
        format: String,
    },
    /// A library component, its ID made from `name` unless given.
    #[serde(rename = "libcomp.create")]
    LibcompCreate {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, flatten)]
        fields: crate::libcmd::CompFields,
        /// With `from`, make the symbol, footprint and model too, from
        /// this machine's KiCad (#1593).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        make: Option<crate::libcmd::Make>,
        /// Show what would be made, writing nothing.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The fields given replace the component's; its parameters merge.
    #[serde(rename = "libcomp.edit")]
    LibcompEdit {
        libcomp: String,
        #[serde(default, flatten)]
        fields: crate::libcmd::CompFields,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "libcomp.show")]
    LibcompShow {
        libcomp: String,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "libcomp.list")]
    LibcompList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
    },
    #[serde(rename = "libcomp.delete")]
    LibcompDelete {
        libcomp: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A library component's simulation model: a built-in, a model in
    /// `library/spice/` (`FILE:NAME`), or excluded (ryueda 12.A).
    #[serde(rename = "libcomp.sim.set")]
    LibcompSimSet {
        libcomp: String,
        #[serde(default, flatten)]
        fields: crate::libcmd::SimFields,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A component's Touchstone binding (ryueda 12.D): a file in
    /// library/touchstone/ and its ports in order, each `PIN:a` or `PIN:b`.
    #[serde(rename = "libcomp.si.set")]
    LibcompSiSet {
        libcomp: String,
        file: String,
        ports: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "libcomp.si.clear")]
    LibcompSiClear {
        libcomp: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "libcomp.sim.clear")]
    LibcompSimClear {
        libcomp: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// What a library's SPICE files define, include and lack (12.A).
    #[serde(rename = "sim.model.check")]
    SimModelCheck {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A design project's testbenches (12.C).
    #[serde(rename = "sim.list")]
    SimList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A testbench's document and faults, by ID or name.
    #[serde(rename = "sim.show")]
    SimShow {
        sim: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A testbench of a design (`sims/<id>.json`), filled by ops.
    #[serde(rename = "sim.create")]
    SimCreate {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        name: String,
        /// By ID or name; the only design when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        /// The net that is SPICE's ground.
        ground: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ops: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Ops applied to a testbench in order, all or nothing, and a new
    /// name.
    #[serde(rename = "sim.edit")]
    SimEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        sim: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ops: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "sim.delete")]
    SimDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        sim: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A testbench run in the working files: each analysis's points and
    /// probes, each measure's value and verdict, the findings, the parts
    /// inferred, excluded and left out, the warnings.
    #[serde(rename = "sim.run")]
    SimRun {
        sim: String,
        /// Measures, verdicts and findings only: no sweep values or
        /// probes' vectors.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        /// Each analysis's CSV, JSON and plot's SVG as text in `files`,
        /// for the CLI's `--out` to write.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        files: bool,
    },
    /// The SPICE text a testbench's run runs, its includes absolute.
    #[serde(rename = "sim.netlist")]
    SimNetlist {
        sim: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "libcomp.sim.show")]
    LibcompSimShow {
        libcomp: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// Parts by category and typed conditions: the project's libraries
    /// (6.A); outside sources come with later plans behind `in`.
    #[serde(rename = "parts.search")]
    PartsSearch {
        #[serde(default, flatten)]
        search: crate::parts::Search,
    },
    /// Downloads a catalogue into this machine's parts cache: long, in
    /// phase `fetch`, cancelled between files.
    #[serde(rename = "parts.sync")]
    PartsSync { source: String },
    /// Every source of parts, and each catalogue's state on this machine.
    #[serde(rename = "parts.sources")]
    PartsSources {},
    /// Syncs each catalogue the placed parts' offers draw on that is
    /// missing or past `parts.max_age`, or every one with `force`: long,
    /// as `parts.sync` is.
    #[serde(rename = "parts.refresh")]
    PartsRefresh {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
    },
    /// Sets the project's sourcing in `parts.json`: `assembly` (`jlcpcb`,
    /// `null` for none), `build_quantity` (`null` for 1), `sources` (the
    /// whole list, `[]` for none), severities by supply code (`null` for
    /// the default). Nothing given answers it as it is.
    #[serde(rename = "parts.configure")]
    PartsConfigure {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assembly: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        build_quantity: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sources: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        severity: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Writes ryupdm's default settings, keeping any the project has.
    #[serde(rename = "pdm.init")]
    PdmInit {},
    /// Gives a copied project an ID of its own (`forked_from`).
    #[serde(rename = "pdm.new_id")]
    PdmNewId {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// ryupdm's settings, with their defaults filled in.
    #[serde(rename = "pdm.config")]
    PdmConfig {},
    /// Changes ryupdm's settings; what isn't given stays.
    #[serde(rename = "pdm.configure")]
    PdmConfigure {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        revisions: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        release_branch: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pattern: Option<String>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        properties: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        approvals: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bump: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        force: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A part's PDM properties: every core and declared one, with where
    /// each value comes from, and its release state.
    #[serde(rename = "props.get")]
    PropsGet { part: String },
    /// Sets a part's PDM properties; `null` clears one.
    #[serde(rename = "props.set")]
    PropsSet {
        part: String,
        properties: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Writes the record of each named part's next revision (or every part
    /// in work or modified, with `all`), as proposals, in one change.
    #[serde(rename = "release.propose")]
    ReleasePropose {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
    },
    /// Writes an obsolete record for a part's latest official revision.
    #[serde(rename = "release.obsolete")]
    ReleaseObsolete {
        part: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Release records (or one part's), where each became official, their
    /// tags and approvals, and each part's state.
    #[serde(rename = "release.list")]
    ReleaseList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        part: Option<String>,
    },
    /// The package of a board's or a design's official release (design
    /// 1035): built from its official commit, answered as a zip's bytes.
    #[serde(rename = "release.package")]
    ReleasePackage {
        part: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        formats: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        with_children: bool,
    },
    /// A package someone was sent, judged against this clone; `file` is
    /// an absolute path.
    #[serde(rename = "release.package.verify")]
    ReleasePackageVerify {
        file: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rebuild: bool,
    },
    /// The release checks; with `results`, official releases' netlists
    /// and ERC are worked out again.
    #[serde(rename = "release.check")]
    ReleaseCheck {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        results: bool,
    },
    /// Creates the local `ryupdm/` tag of every official release that has
    /// none and moves those that point elsewhere.
    #[serde(rename = "release.sync")]
    ReleaseSync {},
    /// The records a key names (`lcsc:C1525`, `mpn:<part number>`,
    /// `library:<reference>`). Catalogues never fetch per part, so
    /// `refresh` says how to refresh one and `offline` changes nothing.
    #[serde(rename = "parts.show")]
    PartsShow {
        key: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        refresh: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offline: bool,
    },
    /// KiCad 6 to 9 libraries (`.kicad_sym` files, `.pretty` and
    /// `.3dshapes` folders, by absolute path) into this project's
    /// library, or with `into` a library project's it names.
    #[serde(rename = "import.kicad")]
    ImportKicad {
        paths: Vec<String>,
        /// Where to look for footprints symbols name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        footprints: Vec<String>,
        /// What KiCad's model path variables stand for.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<String>,
        /// What `Sim.Library` paths' variables stand for (ryueda 12.A).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        spice: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Altium Designer libraries (`.SchLib`, `.PcbLib`, `.IntLib`, by
    /// absolute path; design 1145, ryueda 11.C) into this project's
    /// library, or with `into` a library project's it names.
    /// `mechanical` names Altium's mechanical layers (`"15": "courtyard"`;
    /// question 1675): each else becomes `user.<n>`.
    #[serde(rename = "import.altium")]
    ImportAltium {
        paths: Vec<String>,
        /// A `.SchDot`'s title-block ID (its stem by default; plan 18.A).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// A second `.SchDot` for the continuation sheets (plan 18.A).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        continuation: Option<String>,
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        mechanical: std::collections::BTreeMap<String, String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        into: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Another tool's design (design 1145: a KiCad project, schematic or
    /// board, by absolute path) imported: its library, connectivity,
    /// drawing and boards, as one logged change, recorded in
    /// `imports/<name>.json`.
    #[serde(rename = "import.design")]
    ImportDesign {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(
            default,
            skip_serializing_if = "crate::import::record::Layout::is_keep"
        )]
        layout: crate::import::record::Layout,
        /// The design's ID, in place of the derived one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        /// The board's ID, in place of the derived one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        /// An EDIF design's IPC-2581 board, joined by designator (an
        /// absolute path).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pcb: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The project's design imports (design 1145), each with whether its
    /// source has moved since.
    #[serde(rename = "import.list")]
    ImportList {},
    /// One design import's record; with `check`, `check_failed` when its
    /// source has moved.
    #[serde(rename = "import.show")]
    ImportShow {
        /// Left out: the project's one import.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        check: bool,
    },
    /// A design import's source read again (design 1145, ryueda 11.B):
    /// files untouched here take the source's; files edited here and not
    /// in the source stay; files changed on both sides are
    /// `import_conflict`, kept unless `take_all` or `take_source` names
    /// them. One logged change with the new record; nothing written when
    /// nothing moved.
    #[serde(rename = "import.update")]
    ImportUpdate {
        name: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        take_all: bool,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        take_source: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A design import's project against its source as ryueda reads it
    /// (design 1145, ryueda 11.B): the same pins on the same nets, and no
    /// copper open or joined that the source has whole; `check_failed`
    /// with the report when they differ.
    #[serde(rename = "import.check")]
    ImportCheck {
        /// Left out: the project's one import.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    /// A design import's record deleted; the files it wrote stay, as the
    /// project's own.
    #[serde(rename = "import.forget")]
    ImportForget {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A project-wide net, its ID random unless given.
    #[serde(rename = "rail.add")]
    RailAdd {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, flatten)]
        intent: crate::topcmd::IntentArgs,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Adds and removes tags on a component, a net or a rail (plan 2.E).
    #[serde(rename = "tag")]
    Tag {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A rail's name, class or intent; an empty text clears a field.
    #[serde(rename = "rail.edit")]
    RailEdit {
        rail: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, flatten)]
        intent: crate::topcmd::IntentArgs,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "rail.delete")]
    RailDelete {
        rail: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "rail.list")]
    RailList {},
    #[serde(rename = "class.add")]
    ClassAdd {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "class.edit")]
    ClassEdit {
        class: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "class.delete")]
    ClassDelete {
        class: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "class.list")]
    ClassList {},
    /// A design: a name and its root block.
    #[serde(rename = "design.create")]
    DesignCreate {
        name: String,
        root: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "design.edit")]
    DesignEdit {
        design: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        root: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "design.delete")]
    DesignDelete {
        design: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "design.list")]
    DesignList {},
    #[serde(rename = "preset.list")]
    PresetList {},
    #[serde(rename = "preset.show")]
    PresetShow { name: String },
    /// A project preset copied from another (`presets/<name>.json`).
    #[serde(rename = "preset.create")]
    PresetCreate {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        name: String,
        from: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// `key=value` pairs set on a project preset.
    #[serde(rename = "preset.edit")]
    PresetEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        name: String,
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "preset.delete")]
    PresetDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board for a design (design 732), with the `jlc-2l` preset unless
    /// another is named.
    #[serde(rename = "board.create")]
    BoardCreate {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        name: String,
        /// The design, by ID or name.
        design: String,
        /// A rectangle `[w, h]` at the origin, lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<[String; 2]>,
        /// An outline as `board::file::Contour`, its coordinates lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<Value>,
        /// An envelope's file: the board's shape from MCAD (ryueda 9.C).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        envelope: Option<String>,
        /// Copper layers: 2 (the default) or an even stackup of `n`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<u32>,
        /// The fab preset: built in (`jlc-2l`, the default; `jlc-4l`) or
        /// the project's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// The project's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Apply an envelope `ryucad envelope` wrote to a board (ryueda 9.C):
    /// its outline, cutouts, holes and keepouts, marked as MCAD's; with
    /// `check`, whether it already is (`envelope_unapplied`).
    #[serde(rename = "board.envelope.apply")]
    BoardEnvelopeApply {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        /// The envelope's file.
        file: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        check: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Take an envelope's marks off a board, keeping its shapes (ryueda 9.C).
    #[serde(rename = "board.envelope.detach")]
    BoardEnvelopeDetach {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.edit")]
    BoardEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<Value>,
        /// A list of contours; `[]` clears them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutouts: Option<Value>,
        /// Copper layers: 2 drops the stackup, more writes an even one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<u32>,
        /// A stackup as `board::stackup::Stackup`, its thicknesses lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stackup: Option<Value>,
        /// A preset's name: the board's rules re-judged under it (#1487).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<String>,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.delete")]
    BoardDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Place parts: one (`ref`, `at`, `rotation`) or, with `ops`,
    /// several, all or nothing.
    #[serde(rename = "board.place")]
    BoardPlace {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        r#ref: Option<String>,
        /// `[x, y]`, lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<[String; 2]>,
        /// Degrees counterclockwise.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation: Option<String>,
        /// `top` (the default) or `bottom`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        /// A pad or part to be within `within` of; the legaliser places
        /// the part when `at` is absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        near: Option<String>,
        /// left, right, top, bottom or any: a side of the outline to be
        /// within `within` of.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        edge: Option<String>,
        /// The constraint's distance, a length.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        within: Option<String>,
        /// Add a constraint keeping the part on its side.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        hold_side: bool,
        /// Remove every constraint.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        unconstrain: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ungroup: bool,
        /// The designator's place relative to the part, `[dx, dy]` lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_at: Option<[String; 2]>,
        /// The designator's rotation, degrees.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_rotation: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ref_hide: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ref_show: bool,
        /// `[{ref, at?, rotation?, side?, near?, edge?, within?, hold_side?,
        /// unconstrain?, group?, ungroup?, ref_at?, ref_rotation?,
        /// ref_hide?, ref_show?, constraints?, fields?}]`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.unplace")]
    BoardUnplace {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        r#ref: String,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's layers as PNG or SVG.
    #[serde(rename = "board.render")]
    BoardRender {
        board: String,
        /// Layers bottom first; the side's copper, mask, silk, then drill
        /// and outline by default.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layers: Vec<String>,
        /// `top` (the default) or `bottom`, seen from below.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        /// A net to highlight (`sda`, `rail:gnd`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// `[x0, y0, x1, y1]`, lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        window: Option<[String; 4]>,
        /// The long side in pixels.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        /// `png` or `svg`.
        format: String,
        /// The open nets' unrouted connections drawn over the layers.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ratsnest: bool,
        /// Each finding's place marked.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        findings: bool,
        /// Each open comment's and assumption's pins marked, numbered
        /// as `comments` numbers them (ryueda 19.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        comments: bool,
        /// The working board marked against this Git revision (plan
        /// 14.B): what changed in the diff colours, gone and old places
        /// dashed, each owner's group keyed by `data-ref` (SVG).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<String>,
        /// Fit the board at these revisions too (`working` for the files
        /// on disk): a before and an after drawn in one window (ryupdm
        /// 9.A). Not with `window`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frame: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A board as the window draws it (design 1035): each owner's
    /// polygons by layer, the ratsnest and findings. Owners whose hash is
    /// in `have` are sent without their polygons.
    #[serde(rename = "board.scene")]
    BoardScene {
        board: String,
        /// Only these layers; every layer by default.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layers: Vec<String>,
        /// Owner hashes the caller already holds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        have: Vec<String>,
        /// A token an earlier answer gave: only the owners changed since
        /// are sent, those gone in `removed` (never with `have`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<String>,
        /// `json` (the default) or `binary`: the polygons as
        /// `ryueda.board-planes.1` bytes after the answer.
        #[serde(default, skip_serializing_if = "crate::board::scene::Planes::is_json")]
        planes: crate::board::scene::Planes,
        /// The working board marked against this Git revision (plan
        /// 14.B): `marks`, the revision's `ghosts`, moved parts' `leaders`,
        /// `counts`, `against` and the `diff` colours.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "board.list")]
    BoardList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "board.show")]
    BoardShow {
        board: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pads: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pours: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tracks: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        vias: bool,
        /// With `tracks`: only those with an end on this part's (`C4`) or
        /// pad's (`C4/1`) copper.
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        at: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// Tracks (design 732): one (`net`, `layer`, `width`, `path`, `id`) or,
    /// with `ops`, several, all or nothing. A path point is `[x, y]`
    /// (lengths) or a pad's or via's reference.
    /// Route a connection by intent (ryueda 8.A): `ask` is `{net, from, to
    /// | connection, layer?, steps?, width?, corners?, radius?, posture?,
    /// mode?, id?}`.
    #[serde(rename = "board.route")]
    BoardRoute {
        board: String,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
    },
    /// A differential pair routed as one coupled path (ryueda 8.C): `ask`
    /// is `{net, from, to, layer?, steps?, corners?, radius?, posture?,
    /// mode?, id?}`; `from` and `to` are parts (or pads of them).
    #[serde(rename = "board.pair")]
    BoardPair {
        board: String,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
    },
    /// A segment of a track replaced by meanders to a target length
    /// (ryueda 8.C): `ask` is `{net, track?, segment?, target? | match?,
    /// amplitude?, spacing?, side?, pair?, skew?}`.
    #[serde(rename = "board.tune")]
    BoardTune {
        board: String,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
    },
    /// A track's segment dragged across itself, with shove (ryueda 8.B):
    /// `ask` is `{track, segment?, by? | to?, mode?}`.
    #[serde(rename = "board.track.drag")]
    BoardTrackDrag {
        board: String,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
    },
    /// A via moved, its tracks following, with shove (ryueda 8.B): `ask`
    /// is `{via, to, mode?}`.
    #[serde(rename = "board.via.move")]
    BoardViaMove {
        board: String,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
    },
    #[serde(rename = "board.track.add")]
    BoardTrackAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        /// Write even when the write adds DRC errors (#1565); refused
        /// with `route_blocked` otherwise.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_errors: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        path: Vec<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.track.edit")]
    BoardTrackEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        /// Write even when the write adds DRC errors (#1565); refused
        /// with `route_blocked` otherwise.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_errors: bool,
        board: String,
        track: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<Value>,
        /// Lock (true) or unlock (false) it against shoves (ryueda 8.A).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lock: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A placed part's library component or footprint swapped; copper
    /// that no longer reaches its pads removed to its junctions (ryueda
    /// 17.A, #1546).
    #[serde(rename = "board.swap")]
    BoardSwap {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        reference: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        of: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        footprint: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Copper back to its junctions, its connections left as ratsnest
    /// (ryueda 17.A).
    #[serde(rename = "board.unroute")]
    BoardUnroute {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        what: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Pads escaped to vias under the fanout rule (ryueda 17.C): the
    /// parts' pads on plane nets, or the nets' and classes' pads; one
    /// via and stub each; what DRC passes written as one change, the
    /// rest answered under `left`.
    #[serde(rename = "board.fanout")]
    BoardFanout {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        classes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        via_in_pad: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.track.delete")]
    BoardTrackDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        tracks: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Vias: one (`net`, `at`, `drill`, `diameter`, `id`) or `ops`.
    #[serde(rename = "board.via.add")]
    BoardViaAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        /// Write even when the write adds DRC errors (#1565); refused
        /// with `route_blocked` otherwise.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_errors: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        diameter: Option<String>,
        /// The first and last copper layers it joins (top and bottom when
        /// absent).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Diameters on given copper layers, `LAYER=SIZE` (ryueda 22.B).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        diameter_on: Vec<String>,
        /// Its copper where nothing of its net connects: `keep`,
        /// `remove` or `remove_keep_ends` (ryueda 22.B).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unused: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A via locked against shoves, or unlocked (ryueda 8.A); its
    /// per-layer diameters and unused rule (ryueda 22.B).
    #[serde(rename = "board.via.edit")]
    BoardViaEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        via: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lock: Option<bool>,
        /// `LAYER=SIZE`; an empty SIZE takes a layer's diameter out.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        diameter_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unused: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.via.delete")]
    BoardViaDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        vias: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Unplated holes: one (`at`, `drill`, `id`) or `ops`.
    #[serde(rename = "board.hole.add")]
    BoardHoleAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        /// Write even when the write adds DRC errors (#1565); refused
        /// with `route_blocked` otherwise.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_errors: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.hole.delete")]
    BoardHoleDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        holes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's DRC findings; `check_failed` when one is an error.
    #[serde(rename = "board.drc")]
    BoardDrc {
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        /// Only findings of these codes.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codes: Vec<String>,
        /// The `si` group too (ryueda 12.D): every channel run, its
        /// findings beside DRC's; the working files only.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        si: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "board.rules.show")]
    BoardRulesShow { board: String },
    /// `key=value` rules set on the board's defaults, or on a class.
    #[serde(rename = "board.rules.set")]
    BoardRulesSet {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.unset")]
    BoardRulesUnset {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        keys: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.explain")]
    BoardRulesExplain { board: String, refs: Vec<String> },
    /// Text on a non-copper layer, centred on `at`, mirrored on a bottom layer.
    #[serde(rename = "board.text.add")]
    BoardTextAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        layer: String,
        at: [String; 2],
        text: String,
        /// Its character height and width (1 mm by default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        /// Its stroke (a seventh of the size by default, at least 0.1 mm).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thickness: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotation: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Drawings: `ops` is a list of `{layer, type, …}` as a footprint's graphics.
    #[serde(rename = "board.drawing.add")]
    BoardDrawingAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        ops: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A drawing's keys changed: `ops` an object of them.
    #[serde(rename = "board.drawing.edit")]
    BoardDrawingEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        drawing: String,
        ops: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.drawing.delete")]
    BoardDrawingDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        drawings: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board document (ryueda 20.D): `type` fabrication or custom.
    #[serde(rename = "board.document.create")]
    BoardDocumentCreate {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(rename = "type")]
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        size: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        orientation: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        standard: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.document.list")]
    BoardDocumentList { board: String },
    #[serde(rename = "board.document.show")]
    BoardDocumentShow { board: String, document: String },
    #[serde(rename = "board.document.describe")]
    BoardDocumentDescribe { board: String, document: String },
    /// `ops`: a list of `{op: add|remove|set|move, …}`, all or nothing.
    #[serde(rename = "board.document.edit")]
    BoardDocumentEdit {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        document: String,
        ops: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.document.layout")]
    BoardDocumentLayout {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        document: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// One sheet as `png` or `svg`.
    #[serde(rename = "board.document.render")]
    BoardDocumentRender {
        board: String,
        document: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
    },
    /// The document as `pdf`, or one sheet as `svg` or `dxf`.
    #[serde(rename = "board.document.export")]
    BoardDocumentExport {
        board: String,
        document: String,
        format: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
    },
    #[serde(rename = "board.document.delete")]
    BoardDocumentDelete {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        documents: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.document.rename")]
    BoardDocumentRename {
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        document: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's channels (ryueda 12.D): each's kind, net, ends and
    /// faults.
    #[serde(rename = "board.si.channel.list")]
    BoardSiChannelList {
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A channel's document and faults.
    #[serde(rename = "board.si.channel.show")]
    BoardSiChannelShow {
        board: String,
        channel: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A channel (`boards/<b>/channels/<id>.json`): a net or a pair
    /// between two ends; or, with `all_controlled`, one per controlled
    /// net and pair without one.
    #[serde(rename = "board.si.channel.add")]
    BoardSiChannelAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair: Option<String>,
        /// The first end's pads (a pair's `p` then `n`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        to: Vec<String>,
        /// The part at that end sits there as its Touchstone file.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        from_model: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        to_model: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_termination: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_termination: Option<String>,
        /// `{to, points}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        band: Option<Value>,
        /// `{impedance_tolerance_ppm, return_loss, insertion_loss}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limits: Option<Value>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all_controlled: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A channel's fields replaced: each given one.
    #[serde(rename = "board.si.channel.edit")]
    BoardSiChannelEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        channel: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        from: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        to: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_model: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_model: Option<bool>,
        /// An impedance, or `none`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_termination: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to_termination: Option<String>,
        /// `{to, points}`, or `"none"` to take it off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        band: Option<Value>,
        /// The whole limits object, or `"none"` to take them off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limits: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.si.channel.delete")]
    BoardSiChannelDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        channels: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's channels run (or one): each's S-parameters judged, its
    /// TDR and TDT, and the SI findings with the board's waivers.
    #[serde(rename = "board.si.run")]
    BoardSiRun {
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        channel: Option<String>,
        /// Each channel's Touchstone, CSV and SVG files as text in
        /// `files`, for the CLI's `--out` to write.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        files: bool,
    },
    /// A design's built-in review checks and checklists (ryueda 12.F):
    /// their findings and what each judged and skipped.
    #[serde(rename = "review.checklist.run")]
    ReviewChecklistRun {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
    },
    /// A design's review brief (ryueda 12.F): its blocks, components with
    /// their part data, nets with their intent, every finding (ERC,
    /// testbenches, and with `board` DRC, channels and rails), the
    /// checklists and recorded reviews; with `files`, each block's canvas
    /// and the board as SVG text in `files`.
    #[serde(rename = "review.brief")]
    ReviewBrief {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        files: bool,
    },
    /// The built-in checks' codes and the project's checklist files.
    #[serde(rename = "review.checklist.list")]
    ReviewChecklistList {},
    /// A recorded review opened (ryueda 12.F): its author the caller, the
    /// project's revision noted (and the board's when named).
    #[serde(rename = "review.record.add")]
    ReviewRecordAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A finding recorded in a review, open.
    #[serde(rename = "review.record.finding")]
    ReviewRecordFinding {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        review: String,
        code: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        severity: Option<String>,
        refs: Vec<String>,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A recorded finding resolved (or, with `waive`, waived: a waiver
    /// gives its reason).
    #[serde(rename = "review.record.close")]
    ReviewRecordClose {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        review: String,
        finding: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waive: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Each recorded review and its findings' counts.
    #[serde(rename = "review.record.list")]
    ReviewRecordList {},
    /// A recorded review whole.
    #[serde(rename = "review.record.show")]
    ReviewRecordShow { review: String },
    /// A comment, a request to the agent, or an assumption pinned to
    /// what a sheet or board draws, or to an area of one (ryueda 19.A):
    /// its author the caller, its pins resolved now. A request may carry
    /// one write it suggests, checked as a dry run.
    #[serde(rename = "comment.add")]
    CommentAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        /// `comment` (the default), `request` or `assumption`.
        #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
        kind: Option<crate::comment::Type>,
        text: String,
        /// An assumption's: what would confirm it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        pins: Vec<crate::comment::Asked>,
        /// The view it was made from, as `view.set` takes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<Value>,
        /// A request's suggested write: `{method, params}`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        suggest: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
    },
    /// The comments, open first, each with where its pins are drawn now
    /// and whether it is outdated, moved or stale.
    #[serde(rename = "comment.list")]
    CommentList {
        /// Open and claimed ones only.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        open: bool,
        #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
        kind: Option<crate::comment::Type>,
        /// One author's only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<String>,
        /// Those pinned to this reference only.
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// One comment whole.
    #[serde(rename = "comment.show")]
    CommentShow { comment: String },
    /// A reply in a comment's thread.
    #[serde(rename = "comment.reply")]
    CommentReply {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
        text: String,
    },
    /// An open comment taken on by the caller.
    #[serde(rename = "comment.claim")]
    CommentClaim {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
    },
    /// A comment settled: what settled it (a note, the activity entry or
    /// commit of the change), and an assumption's verdict and evidence.
    #[serde(rename = "comment.resolve")]
    CommentResolve {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        activity: Option<u64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commit: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        verdict: Option<crate::comment::Verdict>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        evidence: Option<String>,
    },
    /// A comment rejected, saying why.
    #[serde(rename = "comment.reject")]
    CommentReject {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
        note: String,
    },
    /// A settled or claimed comment open again.
    #[serde(rename = "comment.reopen")]
    CommentReopen {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
    },
    /// Its author's open, unclaimed comment changed.
    #[serde(rename = "comment.edit")]
    CommentEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirm: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pins: Option<Vec<crate::comment::Asked>>,
    },
    /// Its author's open, unclaimed comment deleted.
    #[serde(rename = "comment.delete")]
    CommentDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        comment: String,
    },
    /// A request's suggested write made, guarded by the revisions it was
    /// suggested at, and the request resolved, in one change.
    #[serde(rename = "comment.apply")]
    CommentApply { comment: String },
    /// A write with assumptions marked on it (ryueda 19.A): the write
    /// and its assumptions are one logged, undoable change.
    #[serde(rename = "assuming")]
    Assuming {
        /// Each assumption: `{text, confirm, pins}`.
        assume: Vec<Value>,
        /// The write: `{method, params}`.
        request: Value,
    },
    /// A board's rails (or one) solved for their DC drop, their items'
    /// currents against capacity, and its decoupling loops (ryueda 12.E).
    #[serde(rename = "board.pi.run")]
    BoardPiRun {
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rail: Option<String>,
        /// Each rail's CSV and drop maps as text in `files`, for the CLI's
        /// `--out` to write.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        files: bool,
    },
    /// A library's Touchstone file read and checked: ports, references,
    /// band, passivity and causality.
    #[serde(rename = "board.si.touchstone.check")]
    BoardSiTouchstoneCheck {
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A keepout: an area on copper layers keeping kinds of item out.
    #[serde(rename = "board.keepout.add")]
    BoardKeepoutAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        /// `{start, edges}` as an outline is written.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<Value>,
        /// `[x0, y0, x1, y1]` lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        /// top, in1 …, bottom, all; all when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layer: Vec<String>,
        /// copper, tracks, vias, pads, pours, placements, holes.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep: Vec<String>,
        /// Parts taller than this length are kept out (ryueda 9.C).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height: Option<String>,
        /// The side a height keepout judges parts on: top or bottom.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// `[{contour | rect, layer?, keep, id?}]`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A keepout's contour, layers or kinds replaced.
    #[serde(rename = "board.keepout.edit")]
    BoardKeepoutEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        keepout: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layer: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keep: Vec<String>,
        /// A length, or `none` (ryueda 9.C).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_height: Option<String>,
        /// top, bottom, or `both`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        side: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.keepout.delete")]
    BoardKeepoutDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        keepouts: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A pour (ryueda 7.D): copper of one net over a contour, a rectangle
    /// or the whole board on one layer; or, with `ops`, several.
    #[serde(rename = "board.pour.add")]
    BoardPourAdd {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearance: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_width: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connect: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thermal_gap: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thermal_spoke: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        islands: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A pour's fields given replaced.
    #[serde(rename = "board.pour.edit")]
    BoardPourEdit {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        pour: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutouts: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearance: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_width: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        connect: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thermal_gap: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        thermal_spoke: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        islands: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.pour.delete")]
    BoardPourDelete {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        pours: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Each group of a board and its members.
    #[serde(rename = "board.group.list")]
    BoardGroupList { board: String },
    /// A group's members moved `by` [dx, dy], or turned `rotate` degrees
    /// about `about` (the members' box's centre when absent).
    #[serde(rename = "board.group.move")]
    BoardGroupMove {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<[String; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rotate: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        about: Option<[String; 2]>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A group's members turned over about its box's vertical centre line.
    #[serde(rename = "board.group.flip")]
    BoardGroupFlip {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The unrouted connections of a board's open nets (design 924): the
    /// nearest links that would join each net's islands.
    #[serde(rename = "board.ratsnest")]
    BoardRatsnest {
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// A part (its designator or occurrence): only connections with an
        /// end on it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// Routed lengths (ryueda 8.C): one net, a class's, or every routed
    /// net's.
    #[serde(rename = "board.length")]
    BoardLength {
        board: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// A net's impedance, layer by layer, or the calculator (ryueda 8.C):
    /// `ask` is `{net?, layer?, calc?, width?, gap?}`.
    #[serde(rename = "board.impedance")]
    BoardImpedance { board: String, ask: Value },
    /// The exact distance between two items of a board, per copper layer.
    #[serde(rename = "board.measure")]
    BoardMeasure {
        board: String,
        a: String,
        b: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
    },
    /// What lies within a distance of a point or a reference (ryueda
    /// 17.A): copper, holes, courtyards, designators, silk, keepouts and
    /// mask openings, nearest first.
    #[serde(rename = "board.near")]
    BoardNear {
        board: String,
        /// `[x, y]`, or a reference as `board.measure` takes it.
        at: Value,
        within: Value,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        kinds: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        layers: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
    },
    /// Overlaps by kind (ryueda 17.A): silk-mask, track-courtyard,
    /// via-pad, track-split.
    #[serde(rename = "board.overlaps")]
    BoardOverlaps {
        board: String,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
    },
    /// The board in words (ryueda 17.A): parts, nets and a summary.
    #[serde(rename = "board.describe")]
    BoardDescribe {
        board: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
    },
    /// Legal places for a via, a designator or a part (ryueda 17.B):
    /// `ask` is `{kind, count?, net?, for?, near?, within?, to_layer?,
    /// designator?, part?}`. Nothing is written.
    #[serde(rename = "board.find_site")]
    BoardFindSite { board: String, ask: Value },
    /// A finding waived with a reason, or (`remove`) its waiver removed.
    #[serde(rename = "board.waive")]
    BoardWaive {
        /// Judge and check the write without writing it (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        board: String,
        finding: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's counts: parts placed, nets routed and open, findings.
    #[serde(rename = "board.status")]
    BoardStatus { board: String },
    /// The fabrication package (design 732): Gerber X2 per layer,
    /// Excellon drills, the BOM and pick and place (and both in the
    /// preset's assembly form) and `manifest.json`, each file's `text` in
    /// the answer. `drc_failed` while the board has a DRC error, unless
    /// `allow_errors`.
    /// A board's mechanical description, its PCBA document (ryueda 9.B):
    /// the document's text and the model files it names, or with `check`
    /// (a document's absolute path) whether that file is what would be
    /// written now.
    #[serde(rename = "board.mcad")]
    BoardMcad {
        board: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        vias: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check: Option<String>,
    },
    #[serde(rename = "board.export")]
    BoardExport {
        board: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        allow_errors: bool,
        /// `gerber`, `ipc2581`, or both; `gerber` alone when empty
        /// (ryueda 9.A).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        formats: Vec<String>,
        /// The IPC-2581 file's time, `YYYY-MM-DDTHH:MM:SSZ`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time_stamp: Option<String>,
    },
    /// A functional block, its ID random unless given.
    #[serde(rename = "block.create")]
    BlockCreate {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A block's name and description, and ops on its ports and buses.
    #[serde(rename = "block.edit")]
    BlockEdit {
        block: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ports: Vec<crate::topcmd::PortOp>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        buses: Vec<crate::topcmd::BusOp>,
        /// Defaults for every placement: text sets, `null` removes.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        properties: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A block with what it holds, its faults and revision.
    #[serde(rename = "block.show")]
    BlockShow {
        block: String,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "block.list")]
    BlockList {},
    /// A block's folder, refused while instanced or a design's root.
    #[serde(rename = "block.delete")]
    BlockDelete {
        block: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A library component placed in a block; its refdes the prefix and
    /// the project's next free number unless given.
    #[serde(rename = "component.add")]
    ComponentAdd {
        block: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, flatten)]
        fields: crate::partcmd::ComponentFields,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The fields given replace the component's; its parameters merge.
    #[serde(rename = "component.edit")]
    ComponentEdit {
        component: String,
        #[serde(default, flatten)]
        fields: crate::partcmd::ComponentFields,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "component.delete")]
    ComponentDelete {
        component: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "component.show")]
    ComponentShow {
        component: String,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A pin (`<block>/<component>/<pin>`) onto a net, `rail:<name>`,
    /// `port:<name>`, or with `new` a new net of the block by that name.
    #[serde(rename = "connect")]
    Connect {
        pin: String,
        net: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        new: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A pin off its net, unconnected.
    #[serde(rename = "disconnect")]
    Disconnect {
        pin: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A pin marked not connected.
    #[serde(rename = "nc")]
    Nc {
        pin: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A net of a block, with its class and intent.
    #[serde(rename = "net.add")]
    NetAdd {
        block: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, flatten)]
        intent: crate::topcmd::IntentArgs,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A net's class, intent and pair (`pair_with` empty for none).
    #[serde(rename = "net.edit")]
    NetEdit {
        net: String,
        #[serde(default, flatten)]
        intent: crate::topcmd::IntentArgs,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pair_with: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        polarity: Option<crate::conn::Polarity>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "net.rename")]
    NetRename {
        net: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Two nets become one: every pin on `net` moves `into` another net
    /// of its block or a rail, in one change.
    #[serde(rename = "net.join")]
    NetJoin {
        net: String,
        into: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A net nothing names.
    #[serde(rename = "net.delete")]
    NetDelete {
        net: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A net with the pins and ports on it.
    #[serde(rename = "net.show")]
    NetShow {
        net: String,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A block placed in another, its ports connected there.
    #[serde(rename = "instance.add")]
    InstanceAdd {
        block: String,
        of: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        ports: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refdes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// An instance's ports, channel rule and overrides.
    #[serde(rename = "instance.edit")]
    InstanceEdit {
        instance: String,
        #[serde(default, flatten)]
        fields: crate::partcmd::InstanceFields,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "instance.delete")]
    InstanceDelete {
        instance: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "instance.show")]
    InstanceShow { instance: String },
    /// A design's flattened netlist: the project's one design when none
    /// is named.
    #[serde(rename = "netlist")]
    Netlist {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// ERC over every design, or the one named.
    #[serde(rename = "erc")]
    Erc {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// Accepts a finding with a reason (in `erc.json`), or with `remove`
    /// withdraws a waiver.
    #[serde(rename = "erc.waive")]
    ErcWaive {
        finding: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Each ERC code's severity: `error`, `warning`, `off`, or `null` for
    /// its default; and whether `check` runs every testbench (12.C).
    #[serde(rename = "erc.configure")]
    ErcConfigure {
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        severity: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check_sims: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The schematic lint's preferences (`lint.json`) and its rules; with
    /// `explain`, one rule and the project's weight and severity for it.
    #[serde(rename = "lint.get")]
    LintGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explain: Option<String>,
    },
    /// Sets the lint's preferences: weights and severities by rule, and
    /// preferred styles; `null` for a default.
    #[serde(rename = "lint.configure")]
    LintConfigure {
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        weights: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        severity: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        prefer: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// What the preferences would change, written nowhere.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
    },
    /// Write a title-block template into this project's own library
    /// (plan 18.A): its JSON, and logos (PNG copied beside it; SVG
    /// converted to shapes) each into a rect of a variant.
    #[serde(rename = "title_block.put")]
    TitleBlockPut {
        id: String,
        template: serde_json::Value,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        logos: Vec<crate::title_cmd::Logo>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// One title-block template, and whether the style draws it.
    #[serde(rename = "title_block.show")]
    TitleBlockShow { id: String },
    /// Every title-block template the project's libraries hold.
    #[serde(rename = "title_block.list")]
    TitleBlockList {},
    /// Remove a title-block template and its logos.
    #[serde(rename = "title_block.remove")]
    TitleBlockRemove {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The title block's fields and template, each with where it came
    /// from (plan 18.A).
    #[serde(rename = "style.title_block")]
    StyleTitleBlock {},
    /// Set and unset title-block fields (and the template) in this
    /// project's style.
    #[serde(rename = "style.title_block.set")]
    StyleTitleBlockSet {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        set: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unset: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Locks added to and removed from an organisation's style (a library
    /// project's own).
    #[serde(rename = "style.lock")]
    StyleLock {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The style: the project's, the organisation's, the built-in one.
    #[serde(rename = "style.get")]
    StyleGet {},
    /// One object's properties and where each came from.
    #[serde(rename = "style.explain")]
    StyleExplain {
        target: String,
        block: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
    },
    /// Properties on an object's override, or on a selector's rule.
    #[serde(rename = "style.set")]
    StyleSet {
        /// The agent's name for an object (with `block`), `rail:NAME`, or
        /// a selector `key=value,…` (a rule).
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        /// Property to its text, in order.
        set: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Properties off an object's override or a selector's rule.
    #[serde(rename = "style.unset")]
    StyleUnset {
        target: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        names: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// `add` a rule (`select`, `set`) at the end, or `remove` the one at
    /// `index`.
    #[serde(rename = "style.rule")]
    StyleRule {
        op: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        select: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        set: Vec<(String, String)>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A palette entry: `#light/#dark`, or `default` to remove it.
    #[serde(rename = "style.palette")]
    StylePalette {
        name: String,
        value: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The standards that judge a library's symbols (this project's own by
    /// default), whole, and where they come from.
    #[serde(rename = "standards.get")]
    StandardsGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        library: Option<String>,
    },
    /// A JSON merge patch on this project's own standards
    /// (`library/standards.json`): `null` puts a field back.
    #[serde(rename = "standards.set")]
    StandardsSet {
        patch: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Lays out a design's blocks (or one block) over their layout files,
    /// writing those that change; `relayout` (`<block>` or
    /// `<block>/<sheet>`) lays out from nothing what it names.
    #[serde(rename = "layout")]
    Layout {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        relayout: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// A dry run's picture of one block, its bytes after the answer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        render: Option<crate::schemcmd::RenderAsk>,
    },
    /// A batch of instructions as text (`beside C1 U1 left`, `release
    /// C1`), lasting, and moves applied once and held, all or nothing.
    #[serde(rename = "layout.place")]
    LayoutPlace {
        block: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        instructions: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        moves: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// A dry run's picture, its bytes after the answer.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        render: Option<crate::schemcmd::RenderAsk>,
    },
    /// A block's lasting instructions as text, each with whether it holds.
    #[serde(rename = "layout.instructions")]
    LayoutInstructions { block: String },
    /// A design's blocks (or one block, or one sheet) in relative terms:
    /// neighbours, idioms, nets, instructions, lint and scores.
    #[serde(rename = "describe")]
    Describe {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A block's canvas (a design's root by default) or one sheet, as SVG
    /// or PNG, its bytes after the answer.
    #[serde(rename = "render")]
    Render {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        /// Which occurrence's designators to draw: an instance path
        /// (`ch_b`) or a stack path (`B`), else the first.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        format: Option<crate::schemcmd::Format>,
        /// Pixels per millimetre (PNG; 4 by default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
        /// Crop the view to what is drawn.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fit: bool,
        /// Each open comment's and assumption's pins marked, numbered
        /// as `comments` numbers them (ryueda 19.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        comments: bool,
        /// light (the default) or dark (plan 2.E).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        theme: Option<ryusch::style::Theme>,
        /// Draw the working sheet marked against this Git revision: new
        /// and changed items in the diff colours, gone ones ghosted, moved
        /// parts with a leader, each item keyed by `data-ref` (SVG).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<String>,
        /// Crop a fitted sheet to what it draws here and at each of these
        /// revisions (`working` for the files on disk), so a before and
        /// an after line up (design 667). Needs `fit` and `sheet`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        frame: Vec<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        /// Each sheet on its paper with its title block (plan 18.A): the
        /// default unless `fit`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        paper: Option<bool>,
    },
    /// A design's canvases paged into a PDF, its bytes after the answer:
    /// a page per sheet, a stack's sheets per layer (`all`) or once
    /// (`first`).
    #[serde(rename = "output")]
    Output {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<crate::output::Layers>,
        /// Page only the sheets that changed since this Git revision, each
        /// marked as `render`'s compare marks it; none changed answers
        /// `unchanged` with no bytes.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        /// The title block's `{output_date}`: `YYYY-MM-DD` or `today`
        /// (plan 18.A); without it the PDF reads no clock.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        date: Option<String>,
    },
    /// Whether each thread anchor (`<design>:<block>/<object>`, or a
    /// sheet `<design>:<block>/sheet:<id>`) stands at a revision: its
    /// sheet and box, or what took it away (design 667).
    #[serde(rename = "resolve")]
    Resolve {
        refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// What a query selects (ryueda 19.C, #1584): `query` the text form
    /// or the JSON form; over `board`'s owners or `block`'s sheet items
    /// (exactly one), or with `parse_only` neither, parsed and answered
    /// in both forms only. Read only.
    #[serde(rename = "query")]
    Query {
        query: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        parse_only: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// One sheet as a window draws it (design 519): its items with their
    /// owners' reference paths, boxes and hashes, the paper, pins and the
    /// sheet's findings; a design's root block and its first sheet unless
    /// named. Answered as JSON text.
    #[serde(rename = "scene")]
    Scene {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        theme: Option<ryusch::style::Theme>,
        /// The working sheet marked against this Git revision (plan
        /// 13.A): each owner's `mark`, the revision's `ghosts`, moved
        /// parts' `leaders`, the `counts` and each sheet's, decided as
        /// `render --compare` decides them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compare: Option<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression (plan 13.A). The answer
        /// names its `commit`; a window shows it read only.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A design's designators numbered in canvas order (plan 2.F): the
    /// unannotated ones (`unannotated`, by default) or every unlocked one
    /// (`all`), down each column (`down`, by default) or across each row.
    #[serde(rename = "annotate")]
    Annotate {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        order: Option<crate::annotate::Order>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reset: Option<crate::annotate::Reset>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Components `annotate` never renumbers, by designator or
    /// `<block>/<component>`.
    #[serde(rename = "annotate.lock")]
    AnnotateLock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Components `annotate` may renumber again.
    #[serde(rename = "annotate.unlock")]
    AnnotateUnlock {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// What changed between two revisions (`HEAD` and the working files
    /// by default), as values: the root files, each block by object and
    /// reference path, its layout's counts (by key with `layout`), the
    /// library's counts (by member with `library`), with `netlist`
    /// each design flattened and compared, each board's objects counted
    /// (by key with `boards`), and with `drc` its findings and open nets
    /// compared.
    #[serde(rename = "diff")]
    Diff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        netlist: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        layout: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        library: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all: bool,
        /// Each board's objects by key, not only their counts (plan 14.B).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        boards: bool,
        /// Only this board (by ID or name), its objects listed.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        /// Each board's DRC on both sides: findings appeared and gone, nets
        /// opened and closed.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drc: bool,
    },
    /// The project loaded from nothing: every file's faults and every
    /// design's ERC; `check_failed` on any error.
    #[serde(rename = "check")]
    Check {
        /// Stay off the network: check never fetches (its supply findings
        /// read the catalogues this machine holds), so it changes nothing
        /// yet.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        offline: bool,
        /// Add `diff --netlist` from this revision to the working files,
        /// and each board's DRC diff when the project has boards (`against`
        /// in the report).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        against: Option<String>,
        /// The revision to read (`working`, the files on disk, by
        /// default): any Git revision expression.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        /// Run every testbench too (12.C), as `erc.json`'s `check.sims`
        /// asks always: a `sims` section, its unwaived errors failing.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        sims: bool,
    },
    /// What the project folder needs that no one file says, with repairs.
    #[serde(rename = "doctor")]
    Doctor {},
    /// Applies doctor's repairs by ID, in order, as one change.
    #[serde(rename = "doctor.repair")]
    DoctorRepair { repairs: Vec<String> },
    /// What the merge in progress leaves to settle: conflict records, paths
    /// Git left unmerged, and layouts to merge (design 518).
    #[serde(rename = "merge.status")]
    MergeStatus {
        /// `already_failing`'s every entry beside its groups (#861).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        full: bool,
    },
    /// Settles conflicts as asked, in order, as one logged change; guarded
    /// by block revisions (`<block>`) and the project's (`project`).
    #[serde(rename = "merge.resolve")]
    MergeResolve {
        resolutions: Vec<Resolution>,
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        expected_revisions: std::collections::BTreeMap<String, String>,
    },
    #[serde(rename = "activity.log")]
    ActivityLog {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        before: Option<u64>,
    },
    #[serde(rename = "undo")]
    Undo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry: Option<u64>,
    },
    #[serde(rename = "redo")]
    Redo {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry: Option<u64>,
    },
    #[serde(rename = "session.hello")]
    SessionHello {
        kind: Kind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    #[serde(rename = "participant.list")]
    ParticipantList {},
    /// What a participant compares the working files against: `participant`,
    /// else the one human (an agent shows a person what it did), else the
    /// caller; `off` stops it.
    #[serde(rename = "compare.set")]
    CompareSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        off: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// What a participant compares against, and the commit it names now.
    #[serde(rename = "compare.get")]
    CompareGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// The project's Git commits, newest first (those that changed its
    /// folder), and the working files that differ from `HEAD` (plan
    /// 13.A); `not_a_git_repo` outside a repository.
    #[serde(rename = "history.log")]
    HistoryLog {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    /// A participant's selection by reference path, and what each names:
    /// `participant`, else the one human (an agent asks what the person
    /// points at). Needs the daemon.
    #[serde(rename = "selection.get")]
    SelectionGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// The caller's selection: `refs` replace it, or with `mode` are added
    /// or taken out; none clears it. Needs the daemon.
    #[serde(rename = "selection.set")]
    SelectionSet {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<String>,
        #[serde(default)]
        mode: ryu_session::live::SelectMode,
        /// A query (ryueda 19.C): its matches on `board`, or in `block`'s
        /// sheets, join `refs` under `mode`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        query: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
    },
    /// Paints references in every window, in the caller's colour and
    /// `style` (`pending`, `changed`, `note`), replacing its highlight of
    /// the same style and label. Needs the daemon.
    #[serde(rename = "highlight.set")]
    HighlightSet {
        refs: Vec<String>,
        #[serde(default)]
        style: ryu_session::live::Style,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    /// Takes away the caller's highlights of `style`, or all of them.
    #[serde(rename = "highlight.clear")]
    HighlightClear {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<ryu_session::live::Style>,
    },
    /// The caller's one-line status (at most 200 characters; empty clears
    /// it) and the references it is working on, shown under every
    /// window's People strip. Needs the daemon.
    #[serde(rename = "activity.set")]
    ActivitySet {
        status: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<String>,
    },
    /// What a participant's window shows (`design`, `block`, `sheet`,
    /// `layer`, `camera`, `shown_by`): `participant`, else the one human.
    /// Needs the daemon.
    #[serde(rename = "view.get")]
    ViewGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// The caller's window's view as it navigates: a block (a design's
    /// root unless named), its sheet (the first unless named), the layer
    /// and the camera; or, with `board`, the board shown (its sheet kept).
    /// Sheet params without `board` stop showing a board. Needs the
    /// daemon.
    #[serde(rename = "view.set")]
    ViewSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        block: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        camera: Option<crate::view::Camera>,
        /// The board shown, by ID or name.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<crate::view::BoardView>,
    },
    /// Shows a reference to `participant`, else to every person attached:
    /// their views move to its sheet and frame it, and their selection
    /// becomes it. A board reference (`<board>:U1/1`, the board by ID or
    /// name) moves them to the board instead, framing what it names.
    /// Needs the daemon.
    #[serde(rename = "view.show")]
    ViewShow {
        #[serde(rename = "ref")]
        reference: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    #[serde(rename = "subscribe")]
    Subscribe {
        #[serde(default)]
        topics: Vec<String>,
    },
    #[serde(rename = "daemon.status")]
    DaemonStatus {
        /// What the daemon spent by method (#981, as ryucad's #849):
        /// `timings` in the answer.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        timings: bool,
    },
    /// Cancels the caller's running long request named `token` (the
    /// connection's participant's, or on a connection that said no hello
    /// the agent `as`'s). Answered without waiting for the request.
    #[serde(rename = "request.cancel")]
    RequestCancel {
        token: String,
        #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    #[serde(rename = "daemon.shutdown")]
    DaemonShutdown {},
}

impl Request {
    fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("requests serialize")
    }

    /// Reads a request from its method and params.
    pub fn from_rpc(method: &str, params: Option<Value>) -> Result<Request> {
        let params = params.unwrap_or_else(|| json!({}));
        serde_json::from_value(json!({"method": method, "params": params})).map_err(|e| {
            let msg = e.to_string();
            let code = if msg.starts_with("unknown variant") {
                Code::Usage
            } else {
                Code::InvalidDocument
            };
            Error::new(code, format!("{method}: {msg}")).with("method", method)
        })
    }

    pub fn method(&self) -> String {
        self.to_value()["method"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    pub fn params(&self) -> Value {
        self.to_value()["params"].take()
    }

    /// The revision a read asks for, unless it is the working files.
    pub fn rev(&self) -> Option<&str> {
        let rev = match self {
            Request::Netlist { rev, .. }
            | Request::Erc { rev, .. }
            | Request::Check { rev, .. }
            | Request::Describe { rev, .. }
            | Request::Render { rev, .. }
            | Request::Resolve { rev, .. }
            | Request::Query { rev, .. }
            | Request::Output { rev, .. }
            | Request::BlockShow { rev, .. }
            | Request::ComponentShow { rev, .. }
            | Request::NetShow { rev, .. }
            | Request::BoardList { rev }
            | Request::BoardShow { rev, .. }
            | Request::BoardScene { rev, .. }
            | Request::BoardDrc { rev, .. }
            | Request::BoardRender { rev, .. }
            | Request::SymbolShow { rev, .. }
            | Request::LibcompShow { rev, .. }
            | Request::LibcompSimShow { rev, .. }
            | Request::SimModelCheck { rev, .. }
            | Request::SimList { rev }
            | Request::SimShow { rev, .. }
            | Request::SimNetlist { rev, .. }
            | Request::BoardSiChannelList { rev, .. }
            | Request::BoardSiChannelShow { rev, .. }
            | Request::BoardSiTouchstoneCheck { rev, .. }
            | Request::LibCheck { rev, .. }
            | Request::Scene { rev, .. } => rev.as_deref(),
            _ => None,
        };
        rev.filter(|r| *r != "working")
    }

    /// Whether the request writes the project's files.
    /// A board write's `dry_run` and `brief` (ryueda 8.A); `board drc`'s
    /// `brief`; both false for every other request.
    pub fn preview(&self) -> (bool, bool) {
        match self {
            Request::BoardCreate { dry_run, brief, .. }
            | Request::BoardDelete { dry_run, brief, .. }
            | Request::BoardDrawingAdd { dry_run, brief, .. }
            | Request::BoardDocumentCreate { dry_run, brief, .. }
            | Request::BoardDocumentEdit { dry_run, brief, .. }
            | Request::BoardDocumentLayout { dry_run, brief, .. }
            | Request::BoardDocumentDelete { dry_run, brief, .. }
            | Request::BoardDocumentRename { dry_run, brief, .. }
            | Request::BoardDrawingDelete { dry_run, brief, .. }
            | Request::BoardDrawingEdit { dry_run, brief, .. }
            | Request::BoardEdit { dry_run, brief, .. }
            | Request::BoardEnvelopeApply { dry_run, brief, .. }
            | Request::BoardEnvelopeDetach { dry_run, brief, .. }
            | Request::BoardGroupFlip { dry_run, brief, .. }
            | Request::BoardGroupMove { dry_run, brief, .. }
            | Request::BoardHoleAdd { dry_run, brief, .. }
            | Request::BoardHoleDelete { dry_run, brief, .. }
            | Request::BoardKeepoutAdd { dry_run, brief, .. }
            | Request::BoardKeepoutDelete { dry_run, brief, .. }
            | Request::BoardKeepoutEdit { dry_run, brief, .. }
            | Request::BoardPlace { dry_run, brief, .. }
            | Request::BoardPourAdd { dry_run, brief, .. }
            | Request::BoardPourDelete { dry_run, brief, .. }
            | Request::BoardPourEdit { dry_run, brief, .. }
            | Request::BoardRulesSet { dry_run, brief, .. }
            | Request::BoardRulesUnset { dry_run, brief, .. }
            | Request::BoardTextAdd { dry_run, brief, .. }
            | Request::BoardTrackAdd { dry_run, brief, .. }
            | Request::BoardRoute { dry_run, brief, .. }
            | Request::BoardPair { dry_run, brief, .. }
            | Request::BoardTune { dry_run, brief, .. }
            | Request::BoardTrackDrag { dry_run, brief, .. }
            | Request::BoardViaMove { dry_run, brief, .. }
            | Request::BoardTrackDelete { dry_run, brief, .. }
            | Request::BoardUnroute { dry_run, brief, .. }
            | Request::BoardFanout { dry_run, brief, .. }
            | Request::BoardSwap { dry_run, brief, .. }
            | Request::BoardTrackEdit { dry_run, brief, .. }
            | Request::BoardUnplace { dry_run, brief, .. }
            | Request::BoardViaAdd { dry_run, brief, .. }
            | Request::BoardViaDelete { dry_run, brief, .. }
            | Request::BoardViaEdit { dry_run, brief, .. }
            | Request::BoardWaive { dry_run, brief, .. }
            | Request::PresetCreate { dry_run, brief, .. }
            | Request::PresetDelete { dry_run, brief, .. }
            | Request::PresetEdit { dry_run, brief, .. }
            | Request::SimCreate { dry_run, brief, .. }
            | Request::SimEdit { dry_run, brief, .. }
            | Request::ReviewRecordAdd { dry_run, brief, .. }
            | Request::ReviewRecordFinding { dry_run, brief, .. }
            | Request::ReviewRecordClose { dry_run, brief, .. }
            | Request::CommentAdd { dry_run, brief, .. }
            | Request::CommentReply { dry_run, brief, .. }
            | Request::CommentClaim { dry_run, brief, .. }
            | Request::CommentResolve { dry_run, brief, .. }
            | Request::CommentReject { dry_run, brief, .. }
            | Request::CommentReopen { dry_run, brief, .. }
            | Request::CommentEdit { dry_run, brief, .. }
            | Request::CommentDelete { dry_run, brief, .. }
            | Request::SimDelete { dry_run, brief, .. }
            | Request::BoardSiChannelAdd { dry_run, brief, .. }
            | Request::BoardSiChannelEdit { dry_run, brief, .. }
            | Request::BoardSiChannelDelete { dry_run, brief, .. } => (*dry_run, *brief),
            Request::BoardDrc { brief, .. } | Request::SimRun { brief, .. } => (false, *brief),
            _ => (false, false),
        }
    }

    /// Sets [`Request::preview`]'s flags from the command line's global
    /// `--dry-run` and `--brief`; refused on a request that has none.
    pub fn set_preview(&mut self, dry: bool, short: bool) -> crate::error::Result<()> {
        if !dry && !short {
            return Ok(());
        }
        match self {
            Request::BoardCreate { dry_run, brief, .. }
            | Request::BoardDelete { dry_run, brief, .. }
            | Request::BoardDrawingAdd { dry_run, brief, .. }
            | Request::BoardDocumentCreate { dry_run, brief, .. }
            | Request::BoardDocumentEdit { dry_run, brief, .. }
            | Request::BoardDocumentLayout { dry_run, brief, .. }
            | Request::BoardDocumentDelete { dry_run, brief, .. }
            | Request::BoardDocumentRename { dry_run, brief, .. }
            | Request::BoardDrawingDelete { dry_run, brief, .. }
            | Request::BoardDrawingEdit { dry_run, brief, .. }
            | Request::BoardEdit { dry_run, brief, .. }
            | Request::BoardEnvelopeApply { dry_run, brief, .. }
            | Request::BoardEnvelopeDetach { dry_run, brief, .. }
            | Request::BoardGroupFlip { dry_run, brief, .. }
            | Request::BoardGroupMove { dry_run, brief, .. }
            | Request::BoardHoleAdd { dry_run, brief, .. }
            | Request::BoardHoleDelete { dry_run, brief, .. }
            | Request::BoardKeepoutAdd { dry_run, brief, .. }
            | Request::BoardKeepoutDelete { dry_run, brief, .. }
            | Request::BoardKeepoutEdit { dry_run, brief, .. }
            | Request::BoardPlace { dry_run, brief, .. }
            | Request::BoardPourAdd { dry_run, brief, .. }
            | Request::BoardPourDelete { dry_run, brief, .. }
            | Request::BoardPourEdit { dry_run, brief, .. }
            | Request::BoardRulesSet { dry_run, brief, .. }
            | Request::BoardRulesUnset { dry_run, brief, .. }
            | Request::BoardTextAdd { dry_run, brief, .. }
            | Request::BoardTrackAdd { dry_run, brief, .. }
            | Request::BoardRoute { dry_run, brief, .. }
            | Request::BoardPair { dry_run, brief, .. }
            | Request::BoardTune { dry_run, brief, .. }
            | Request::BoardTrackDrag { dry_run, brief, .. }
            | Request::BoardViaMove { dry_run, brief, .. }
            | Request::BoardTrackDelete { dry_run, brief, .. }
            | Request::BoardUnroute { dry_run, brief, .. }
            | Request::BoardFanout { dry_run, brief, .. }
            | Request::BoardSwap { dry_run, brief, .. }
            | Request::BoardTrackEdit { dry_run, brief, .. }
            | Request::BoardUnplace { dry_run, brief, .. }
            | Request::BoardViaAdd { dry_run, brief, .. }
            | Request::BoardViaDelete { dry_run, brief, .. }
            | Request::BoardViaEdit { dry_run, brief, .. }
            | Request::BoardWaive { dry_run, brief, .. }
            | Request::PresetCreate { dry_run, brief, .. }
            | Request::PresetDelete { dry_run, brief, .. }
            | Request::PresetEdit { dry_run, brief, .. }
            | Request::SimCreate { dry_run, brief, .. }
            | Request::SimEdit { dry_run, brief, .. }
            | Request::ReviewRecordAdd { dry_run, brief, .. }
            | Request::ReviewRecordFinding { dry_run, brief, .. }
            | Request::ReviewRecordClose { dry_run, brief, .. }
            | Request::CommentAdd { dry_run, brief, .. }
            | Request::CommentReply { dry_run, brief, .. }
            | Request::CommentClaim { dry_run, brief, .. }
            | Request::CommentResolve { dry_run, brief, .. }
            | Request::CommentReject { dry_run, brief, .. }
            | Request::CommentReopen { dry_run, brief, .. }
            | Request::CommentEdit { dry_run, brief, .. }
            | Request::CommentDelete { dry_run, brief, .. }
            | Request::SimDelete { dry_run, brief, .. }
            | Request::BoardSiChannelAdd { dry_run, brief, .. }
            | Request::BoardSiChannelEdit { dry_run, brief, .. }
            | Request::BoardSiChannelDelete { dry_run, brief, .. } => {
                *dry_run = dry;
                *brief = short;
                Ok(())
            }
            // Requests with a --dry-run of their own: the global flag is
            // the same clap argument, so theirs is set already.
            Request::LibUpdate { .. }
            | Request::LibcompCreate { .. }
            | Request::ReleasePropose { .. }
            | Request::ImportKicad { .. }
            | Request::ImportAltium { .. }
            | Request::ImportDesign { .. }
            | Request::ImportUpdate { .. }
            | Request::LintConfigure { .. }
            | Request::Layout { .. }
            | Request::LayoutPlace { .. }
            | Request::Annotate { .. }
                if !short =>
            {
                Ok(())
            }
            Request::BoardDrc { brief, .. } | Request::SimRun { brief, .. } if !dry => {
                *brief = short;
                Ok(())
            }
            _ => Err(crate::error::Error::new(
                crate::error::Code::InvalidParam,
                "--dry-run and --brief are for board, testbench, review record and comment writes (and --brief for board drc and sim run)",
            )
            .with("flag", if dry { "--dry-run" } else { "--brief" })),
        }
    }

    pub fn mutates(&self) -> bool {
        matches!(
            self,
            Request::LibAdd { .. }
                | Request::LibPin { .. }
                | Request::LibUpdate { dry_run: false, .. }
                | Request::DoctorRepair { .. }
                | Request::MergeResolve { .. }
                | Request::ProjectEdit { .. }
                | Request::SymbolCreate { .. }
                | Request::SymbolEdit { .. }
                | Request::SymbolDelete { .. }
                | Request::FootprintCreate { .. }
                | Request::FootprintEdit { .. }
                | Request::FootprintDelete { .. }
                | Request::LibcompCreate { dry_run: false, .. }
                | Request::LibcompEdit { .. }
                | Request::LibcompSimSet { .. }
                | Request::LibcompSimClear { .. }
                | Request::LibcompSiSet { .. }
                | Request::LibcompSiClear { .. }
                | Request::LibcompDelete { .. }
                | Request::ImportKicad { .. }
                | Request::ImportAltium { dry_run: false, .. }
                | Request::ImportForget { .. }
                | Request::ImportDesign { dry_run: false, .. }
                | Request::ImportUpdate { dry_run: false, .. }
                | Request::RailAdd { .. }
                | Request::RailEdit { .. }
                | Request::Tag { .. }
                | Request::Annotate { .. }
                | Request::AnnotateLock { .. }
                | Request::AnnotateUnlock { .. }
                | Request::StyleSet { .. }
                | Request::StyleUnset { .. }
                | Request::StyleRule { .. }
                | Request::StylePalette { .. }
                | Request::RailDelete { .. }
                | Request::ClassAdd { .. }
                | Request::ClassEdit { .. }
                | Request::ClassDelete { .. }
                | Request::DesignCreate { .. }
                | Request::DesignEdit { .. }
                | Request::DesignDelete { .. }
                | Request::PresetCreate { .. }
                | Request::PresetEdit { .. }
                | Request::PresetDelete { .. }
                | Request::SimCreate { .. }
                | Request::SimEdit { .. }
                | Request::SimDelete { .. }
                | Request::ReviewRecordAdd { .. }
                | Request::ReviewRecordFinding { .. }
                | Request::ReviewRecordClose { .. }
                | Request::CommentAdd { .. }
                | Request::CommentReply { .. }
                | Request::CommentClaim { .. }
                | Request::CommentResolve { .. }
                | Request::CommentReject { .. }
                | Request::CommentReopen { .. }
                | Request::CommentEdit { .. }
                | Request::CommentDelete { .. }
                | Request::CommentApply { .. }
                | Request::Assuming { .. }
                | Request::BoardCreate { .. }
                | Request::BoardRulesSet { .. }
                | Request::BoardRulesUnset { .. }
                | Request::BoardWaive { .. }
                | Request::BoardGroupMove { .. }
                | Request::BoardKeepoutAdd { .. }
                | Request::BoardSiChannelAdd { .. }
                | Request::BoardSiChannelEdit { .. }
                | Request::BoardSiChannelDelete { .. }
                | Request::BoardTextAdd { .. }
                | Request::BoardDrawingAdd { .. }
                | Request::BoardDocumentCreate { .. }
                | Request::BoardDocumentEdit { .. }
                | Request::BoardDocumentLayout { .. }
                | Request::BoardDocumentDelete { .. }
                | Request::BoardDocumentRename { .. }
                | Request::BoardDrawingEdit { .. }
                | Request::BoardDrawingDelete { .. }
                | Request::BoardKeepoutEdit { .. }
                | Request::BoardKeepoutDelete { .. }
                | Request::BoardPourAdd { .. }
                | Request::BoardPourEdit { .. }
                | Request::BoardPourDelete { .. }
                | Request::BoardGroupFlip { .. }
                | Request::BoardEdit { .. }
                | Request::BoardEnvelopeApply { .. }
                | Request::BoardEnvelopeDetach { .. }
                | Request::BoardDelete { .. }
                | Request::BoardPlace { .. }
                | Request::BoardUnplace { .. }
                | Request::BoardRoute { .. }
                | Request::BoardPair { .. }
                | Request::BoardTune { .. }
                | Request::BoardTrackDrag { .. }
                | Request::BoardViaMove { .. }
                | Request::BoardTrackAdd { .. }
                | Request::BoardTrackEdit { .. }
                | Request::BoardTrackDelete { .. }
                | Request::BoardUnroute { .. }
                | Request::BoardFanout { .. }
                | Request::BoardSwap { .. }
                | Request::BoardViaAdd { .. }
                | Request::BoardViaEdit { .. }
                | Request::BoardViaDelete { .. }
                | Request::BoardHoleAdd { .. }
                | Request::BoardHoleDelete { .. }
                | Request::BlockCreate { .. }
                | Request::BlockEdit { .. }
                | Request::BlockDelete { .. }
                | Request::ComponentAdd { .. }
                | Request::ComponentEdit { .. }
                | Request::ComponentDelete { .. }
                | Request::Connect { .. }
                | Request::Disconnect { .. }
                | Request::Nc { .. }
                | Request::NetAdd { .. }
                | Request::NetEdit { .. }
                | Request::NetRename { .. }
                | Request::NetJoin { .. }
                | Request::NetDelete { .. }
                | Request::InstanceAdd { .. }
                | Request::InstanceEdit { .. }
                | Request::InstanceDelete { .. }
                | Request::ErcWaive { .. }
                | Request::ErcConfigure { .. }
                | Request::LintConfigure { .. }
                | Request::StandardsSet { .. }
                | Request::PartsConfigure { .. }
                | Request::PdmInit { .. }
                | Request::PdmNewId { .. }
                | Request::PdmConfigure { .. }
                | Request::PropsSet { .. }
                | Request::ReleasePropose { .. }
                | Request::ReleaseObsolete { .. }
                | Request::Layout { .. }
                | Request::LayoutPlace { .. }
                | Request::Undo { .. }
                | Request::Redo { .. }
        )
    }
}

impl ryu_session::client::Call for Request {
    fn method(&self) -> String {
        Request::method(self)
    }

    fn params(&self) -> Value {
        Request::params(self)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn board_document_requests_read_and_writes_mutate() {
        let r = Request::from_rpc(
            "board.document.create",
            Some(serde_json::json!({"board": "b", "type": "fabrication"})),
        )
        .unwrap();
        assert!(r.mutates());
        let r = Request::from_rpc(
            "board.document.edit",
            Some(serde_json::json!({"board": "b", "document": "fab", "ops": []})),
        )
        .unwrap();
        assert!(r.mutates());
        let r = Request::from_rpc(
            "board.document.show",
            Some(serde_json::json!({"board": "b", "document": "fab"})),
        )
        .unwrap();
        assert!(!r.mutates());
        let r = Request::from_rpc(
            "board.document.export",
            Some(serde_json::json!({"board": "b", "document": "fab", "format": "pdf"})),
        )
        .unwrap();
        assert!(!r.mutates());
        assert!(
            Request::from_rpc(
                "board.document.show",
                Some(serde_json::json!({"board": "b"}))
            )
            .is_err()
        );
    }
    use super::*;

    #[test]
    fn libcomp_create_carries_its_making() {
        let r = Request::from_rpc(
            "libcomp.create",
            Some(
                json!({"name": "ldo", "from": "lcsc:C5446", "make": {"symbol": true,
                "footprint": true, "model": false, "footprint_name": "Package_TO_SOT_SMD:SOT-23-5",
                "allow_findings": true}, "dry_run": true}),
            ),
        )
        .unwrap();
        let Request::LibcompCreate {
            make: Some(m),
            dry_run,
            fields,
            ..
        } = &r
        else {
            panic!("{r:?}")
        };
        assert!(m.allow_findings && !m.ask.model && *dry_run);
        assert_eq!(fields.from.as_deref(), Some("lcsc:C5446"));
        assert!(!r.mutates());
        // A plain create still mutates and takes no making.
        let r =
            Request::from_rpc("libcomp.create", Some(json!({"name": "c", "symbol": "r"}))).unwrap();
        assert!(r.mutates());
    }

    #[test]
    fn long_requests_are_named_and_cancelled_by_token() {
        use ryu_session::Serve;
        assert_eq!(
            crate::Eda::LONG,
            [
                "parts.sync",
                "parts.refresh",
                "parts.search",
                "parts.show",
                "libcomp.create",
                "lib.add",
                "lib.fetch",
                "lib.update",
                "import.design",
                "import.update",
                "import.check",
                "release.package",
                "release.package.verify",
                "sim.run"
            ]
        );
        let r = Request::from_rpc(
            "request.cancel",
            Some(json!({"token": "t1", "as": "agent"})),
        )
        .unwrap();
        assert!(!r.mutates());
        assert!(matches!(
            <crate::Eda as Serve>::control(&r),
            ryu_session::daemon::Control::Cancel { ref token, ref name }
                if token == "t1" && name.as_deref() == Some("agent")
        ));
        let topics =
            ryu_session::notify::topics::<crate::notify::Topic>(&["progress".to_owned()]).unwrap();
        assert_eq!(topics, [crate::notify::Topic::Progress]);
        let topics =
            ryu_session::notify::topics::<crate::notify::Topic>(&["sims".to_owned()]).unwrap();
        assert_eq!(topics, [crate::notify::Topic::Sims]);
    }

    #[test]
    fn the_same_build_may_have_another_target() {
        let me = VersionInfo::current();
        let mut v = json!(me);
        assert!(me.same_build(&v));
        v["target"] = json!("x86_64-unknown-linux-musl");
        assert!(me.same_build(&v));
        v["commit"] = json!("0123456789ab");
        assert!(!me.same_build(&v));
    }

    #[test]
    fn requests_round_trip_through_rpc() {
        let reqs = [
            Request::ProjectInfo {},
            Request::Diff {
                from: Some("HEAD~1".into()),
                to: None,
                design: None,
                block: None,
                netlist: false,
                layout: false,
                library: false,
                all: false,
                boards: true,
                board: Some("buck".into()),
                drc: true,
            },
            Request::BoardCreate {
                envelope: None,
                name: "Main".into(),
                design: "board".into(),
                rect: Some(["30 mm".into(), "20 mm".into()]),
                outline: None,
                layers: Some(4),
                preset: None,
                id: Some("main".into()),
                expected_revision: None,
                dry_run: true,
                brief: false,
            },
            Request::BoardShow {
                board: "main".into(),
                pads: true,
                pours: true,
                tracks: true,
                vias: true,
                at: None,
                rev: None,
            },
            Request::BoardTrackAdd {
                board: "main".into(),
                net: Some("sda".into()),
                layer: Some("top".into()),
                width: None,
                path: vec![json!(["1", "2"]), json!("R1/1")],
                id: None,
                ops: None,
                expected_revision: None,
                dry_run: false,
                brief: true,
                allow_errors: false,
            },
            Request::LibAdd {
                alias: "passives".into(),
                path: "../passives".into(),
                url: None,
                expected_revision: Some("r".into()),
            },
            Request::LibPin {
                components: vec!["passives/r_4k7".into()],
                label: Some("B".into()),
                latest: false,
                working: false,
                expected_revision: None,
            },
            Request::LibUpdate {
                aliases: vec![],
                to: None,
                offline: true,
                dry_run: true,
                expected_revision: None,
            },
            Request::Undo { entry: None },
            Request::PdmInit {},
            Request::PdmNewId {
                expected_revision: Some("r".into()),
            },
            Request::PdmConfig {},
            Request::PdmConfigure {
                revisions: Some("numeric".into()),
                release_branch: None,
                pattern: Some("".into()),
                properties: [("finish".to_owned(), Value::Null)].into_iter().collect(),
                approvals: Some(Value::Bool(false)),
                bump: None,
                force: true,
                expected_revision: None,
            },
            Request::PropsGet { part: "d".into() },
            Request::ReleasePropose {
                parts: vec!["d".into()],
                all: false,
                note: Some("first".into()),
                expected_revision: None,
                dry_run: true,
            },
            Request::ReleaseObsolete {
                part: "d".into(),
                label: "A".into(),
                note: None,
                expected_revision: Some("r".into()),
            },
            Request::ReleaseList { part: None },
            Request::ReleaseCheck { results: true },
            Request::ReleasePackage {
                part: "d".into(),
                label: Some("A".into()),
                formats: Some(vec!["fab".into()]),
                with_children: true,
            },
            Request::ReleasePackageVerify {
                file: "/tmp/p.zip".into(),
                rebuild: true,
            },
            Request::ReleaseSync {},
            Request::PropsSet {
                part: "d".into(),
                properties: [("number".to_owned(), json!("100-0001"))]
                    .into_iter()
                    .collect(),
                expected_revision: Some("r".into()),
            },
            Request::Subscribe {
                topics: vec!["project".into()],
            },
            Request::LibcompSimSet {
                libcomp: "r".into(),
                fields: crate::libcmd::SimFields {
                    builtin: Some("r".into()),
                    ..Default::default()
                },
                expected_revision: Some("r".into()),
            },
            Request::LibcompSimClear {
                libcomp: "r".into(),
                expected_revision: None,
            },
            Request::LibcompSimShow {
                libcomp: "r".into(),
                rev: None,
            },
            Request::SimModelCheck {
                file: Some("a.lib".into()),
                library: None,
                rev: None,
            },
        ];
        for r in reqs {
            assert_eq!(Request::from_rpc(&r.method(), Some(r.params())).unwrap(), r);
        }
        assert_eq!(Request::Undo { entry: None }.method(), "undo");
        assert_eq!(
            Request::from_rpc("nope", None).unwrap_err().code,
            Code::Usage
        );
        let e = Request::from_rpc("lib.add", Some(json!({"alias": 1}))).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        // A library component's fields are flattened into the params, and
        // a misspelt one is still refused.
        let e = Request::from_rpc(
            "libcomp.create",
            Some(json!({"name": "x", "colour": "red"})),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert!(e.message.contains("colour"), "{}", e.message);
    }

    #[test]
    fn a_ryucad_version_is_never_ryuedas() {
        let me = VersionInfo::current();
        let ryucad = json!({"ryucad": me.ryueda, "ryukei": "0.0.0", "commit": me.commit, "target": me.target, "protocol": 2});
        assert!(!me.same_build(&ryucad));
        assert!(json!(me).get("ryucad").is_none());
    }
}
