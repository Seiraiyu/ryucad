//! The requests the CLI and the daemon share, and what `version` says:
//! one definition, so they never diverge.

use crate::error::{Code, Error, Result};
use ryu_session::live::Kind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use ryu_session::rpc::Answer;

/// The protocol version. A CLI and a daemon talk only when theirs match.
/// 2: `batch` (ryueda 15.B).
pub const PROTOCOL_VERSION: u32 = 2;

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

/// One op of a `batch` (ryueda 15.B): a request by its JSON-RPC method
/// and params, as a line of `session --stdio` would send it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchOp {
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<Value>,
}

/// One conflict settled by `merge.resolve`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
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

/// A board request's board (ryueda 15.D, #1551): optional on the wire,
/// where it defaults to the project's only board, and filled by
/// `board::cmd::fill` before any handler reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(transparent)]
pub struct BoardArg(pub Option<String>);

impl BoardArg {
    /// The board, once filled.
    pub fn get(&self) -> &str {
        self.0
            .as_deref()
            .expect("board::cmd::fill fills every board request's board")
    }

    pub fn as_str(&self) -> &str {
        self.get()
    }

    pub fn is_none(&self) -> bool {
        self.0.is_none()
    }
}

impl std::ops::Deref for BoardArg {
    type Target = str;
    fn deref(&self) -> &str {
        self.get()
    }
}

impl std::fmt::Display for BoardArg {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0.as_deref().unwrap_or_default())
    }
}

impl From<String> for BoardArg {
    fn from(s: String) -> BoardArg {
        BoardArg(Some(s))
    }
}

impl From<&str> for BoardArg {
    fn from(s: &str) -> BoardArg {
        BoardArg(Some(s.to_owned()))
    }
}

impl From<Option<String>> for BoardArg {
    fn from(s: Option<String>) -> BoardArg {
        BoardArg(s)
    }
}

impl Request {
    /// The board a board request names, for `board::cmd::fill`; `None`
    /// for any other request.
    pub fn board_arg_mut(&mut self) -> Option<&mut BoardArg> {
        match self {
            Request::BoardEnvelopeApply { board, .. }
            | Request::BoardRoomAdd { board, .. }
            | Request::BoardRoomEdit { board, .. }
            | Request::BoardRoomDelete { board, .. }
            | Request::BoardEnvelopeDetach { board, .. }
            | Request::BoardEdit { board, .. }
            | Request::BoardDelete { board, .. }
            | Request::BoardPlace { board, .. }
            | Request::BoardUnplace { board, .. }
            | Request::BoardRender { board, .. }
            | Request::BoardScene { board, .. }
            | Request::BoardModel3d { board, .. }
            | Request::BoardShow { board, .. }
            | Request::BoardRoute { board, .. }
            | Request::BoardPair { board, .. }
            | Request::BoardLanes { board, .. }
            | Request::BoardTune { board, .. }
            | Request::BoardTrackDrag { board, .. }
            | Request::BoardViaMove { board, .. }
            | Request::BoardTrackAdd { board, .. }
            | Request::BoardTrackEdit { board, .. }
            | Request::BoardSwap { board, .. }
            | Request::BoardUnroute { board, .. }
            | Request::BoardFanout { board, .. }
            | Request::BoardTrackDelete { board, .. }
            | Request::BoardViaAdd { board, .. }
            | Request::BoardViaEdit { board, .. }
            | Request::BoardViaDelete { board, .. }
            | Request::BoardHoleAdd { board, .. }
            | Request::BoardHoleDelete { board, .. }
            | Request::BoardDrc { board, .. }
            | Request::BoardLint { board, .. }
            | Request::BoardLintConfigure { board, .. }
            | Request::BoardLintRuleList { board }
            | Request::BoardLintRuleTest { board, .. }
            | Request::BoardRulesShow { board, .. }
            | Request::BoardRulesSet { board, .. }
            | Request::BoardRulesUnset { board, .. }
            | Request::BoardRulesExplain { board, .. }
            | Request::BoardRulesAdd { board, .. }
            | Request::BoardRulesEdit { board, .. }
            | Request::BoardRulesRemove { board, .. }
            | Request::BoardRulesSeverity { board, .. }
            | Request::BoardTextAdd { board, .. }
            | Request::BoardDrawingAdd { board, .. }
            | Request::BoardDrawingEdit { board, .. }
            | Request::BoardDrawingDelete { board, .. }
            | Request::BoardDocumentCreate { board, .. }
            | Request::BoardDocumentList { board, .. }
            | Request::BoardDocumentShow { board, .. }
            | Request::BoardDocumentDescribe { board, .. }
            | Request::BoardDocumentLint { board, .. }
            | Request::BoardDocumentEdit { board, .. }
            | Request::BoardDocumentLayout { board, .. }
            | Request::BoardDocumentRender { board, .. }
            | Request::BoardDocumentExport { board, .. }
            | Request::BoardDocumentDelete { board, .. }
            | Request::BoardDocumentRename { board, .. }
            | Request::BoardSiChannelList { board, .. }
            | Request::BoardSiChannelShow { board, .. }
            | Request::BoardSiChannelAdd { board, .. }
            | Request::BoardSiChannelEdit { board, .. }
            | Request::BoardSiChannelDelete { board, .. }
            | Request::BoardSiRun { board, .. }
            | Request::BoardPiRun { board, .. }
            | Request::BoardKeepoutAdd { board, .. }
            | Request::BoardKeepoutEdit { board, .. }
            | Request::BoardKeepoutDelete { board, .. }
            | Request::BoardPourAdd { board, .. }
            | Request::BoardPourEdit { board, .. }
            | Request::BoardPourDelete { board, .. }
            | Request::BoardGroupList { board, .. }
            | Request::BoardGroupMove { board, .. }
            | Request::BoardGroupFlip { board, .. }
            | Request::BoardRatsnest { board, .. }
            | Request::BoardLength { board, .. }
            | Request::BoardStackup { board, .. }
            | Request::BoardImpedance { board, .. }
            | Request::BoardMeasure { board, .. }
            | Request::BoardNear { board, .. }
            | Request::BoardOverlaps { board, .. }
            | Request::BoardDescribe { board, .. }
            | Request::BoardFindSite { board, .. }
            | Request::BoardWaive { board, .. }
            | Request::BoardWaiveImport { board, .. }
            | Request::BoardStatus { board, .. }
            | Request::BoardMcad { board, .. }
            | Request::BoardExport { board, .. } => Some(board),
            _ => None,
        }
    }
}

/// Every request a session answers, by JSON-RPC method name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
// Each method's schema is its own function, a `$ref` from the `oneOf`
// (`schema::PARAMS` follows it): derived inline, the hundreds of arms
// made one function so large that LLVM overflowed rustc's stack
// building the lib tests on Windows (#1947's review).
#[schemars(_unstable_ref_variants)]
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
        /// Pin the organisation style of the one alias in `components`
        /// (#1472).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        style: bool,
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
        /// The batch's ops (`edit::SymbolOp`): a list, or one op.
        #[serde(default, skip_serializing_if = "crate::input::Ops::is_empty")]
        ops: crate::input::Ops<crate::edit::SymbolOp>,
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
        /// The batch's ops (`edit::SymbolOp`): a list, or one op.
        #[serde(default, skip_serializing_if = "crate::input::Ops::is_empty")]
        ops: crate::input::Ops<crate::edit::SymbolOp>,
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
        /// A footprint of any library to copy before the ops (#1574).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// `smd`, `through` or `unspecified` (the default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mount: Option<String>,
        /// Its height above the board, a length (ryueda 9.C).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        height: Option<String>,
        /// The batch's ops (`fpedit::FootprintOp`): a list, or one op.
        #[serde(default, skip_serializing_if = "crate::input::Ops::is_empty")]
        ops: crate::input::Ops<crate::fpedit::FootprintOp>,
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
        /// The batch's ops (`fpedit::FootprintOp`): a list, or one op.
        #[serde(default, skip_serializing_if = "crate::input::Ops::is_empty")]
        ops: crate::input::Ops<crate::fpedit::FootprintOp>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "footprint.delete")]
    FootprintDelete {
        footprint: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A footprint of any library alone as `board.scene` answers a board
    /// (ryueda 19.E): its owners' polygons on every layer, the layers'
    /// inks and the bounds, for a preview drawn as the board is.
    #[serde(rename = "footprint.scene")]
    FootprintScene { footprint: String },
    /// A symbol of any library alone as `scene` answers a sheet (ryueda
    /// 19.E): its units laid out on one sheet, their items and owners.
    #[serde(rename = "symbol.scene")]
    SymbolScene {
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<crate::schema::foreign::Theme>")]
        theme: Option<ryusch::style::Theme>,
    },
    /// A symbol of any library alone as SVG or PNG (ryueda 19.E), cropped
    /// to what it draws.
    #[serde(rename = "symbol.render")]
    SymbolRender {
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[schemars(with = "Option<crate::schema::foreign::Theme>")]
        theme: Option<ryusch::style::Theme>,
        /// PNG's pixels a millimetre (4 by default).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
        format: crate::schemcmd::Format,
    },
    /// The datasheet to read for a library or placed component (ryueda
    /// 19.E): the maker's where given, else the distributor's.
    #[serde(rename = "libcomp.datasheet")]
    LibcompDatasheet { libcomp: String },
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
    /// A design's nets as a testbench writes them (22.E).
    #[serde(rename = "sim.nets")]
    SimNets {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        design: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A testbench of a design (`sims/<id>.json`), filled by ops.
    #[serde(rename = "sim.create")]
    SimCreate {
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
        /// The testbench's ops (`sim::ops::SimOp`): a list, or one op.
        #[serde(default, skip_serializing_if = "crate::input::Ops::is_empty")]
        ops: crate::input::Ops<crate::sim::ops::SimOp>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Ops applied to a testbench in order, all or nothing, and a new
    /// name.
    #[serde(rename = "sim.edit")]
    SimEdit {
        sim: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        /// The testbench's ops (`sim::ops::SimOp`): a list, or one op.
        #[serde(default, skip_serializing_if = "crate::input::Ops::is_empty")]
        ops: crate::input::Ops<crate::sim::ops::SimOp>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "sim.delete")]
    SimDelete {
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
        /// For each failing timing measure, the one resistor (else
        /// capacitor) on its net and the nearest E24 value that passes,
        /// verified by re-running (22.E).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        suggest: bool,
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
        /// Declarations by name; `null` removes one (ryueda 15.C: typed).
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        properties: std::collections::BTreeMap<String, Option<ryupdm::config::Declaration>>,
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
        /// A new ID, renamed everywhere (ryueda 15.B).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "rail.delete")]
    RailDelete {
        rail: String,
        /// Where everything on the rail goes first (ryueda 15.B): a rail
        /// or `<block>/<net>`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reassign: Option<String>,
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
    ClassList {
        /// Each class's nets and rails too (ryueda 19.D).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        members: bool,
    },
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
    /// The builds a preset offers (ryueda 19.D).
    #[serde(rename = "preset.stackups")]
    PresetStackups { name: String },
    /// A project preset copied from another (`presets/<name>.json`).
    #[serde(rename = "preset.create")]
    PresetCreate {
        name: String,
        from: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// `key=value` pairs set on a project preset.
    #[serde(rename = "preset.edit")]
    PresetEdit {
        name: String,
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "preset.delete")]
    PresetDelete {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board for a design (design 732), with the `jlc-2l` preset unless
    /// another is named.
    #[serde(rename = "board.create")]
    BoardCreate {
        name: String,
        /// The design, by ID or name.
        design: String,
        /// A rectangle `[w, h]` at the origin, lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<[String; 2]>,
        /// An outline: `{start, edges}`, its coordinates lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<crate::board::asks::ContourAsk>,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.edit")]
    BoardEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        outline: Option<crate::board::asks::ContourAsk>,
        /// A list of contours; `[]` clears them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutouts: Option<Vec<crate::board::asks::ContourAsk>>,
        /// Copper layers: 2 drops the stackup, more writes an even one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layers: Option<u32>,
        /// A stackup as `board::stackup::Stackup`, its thicknesses lengths,
        /// or `template:<name>` (ryueda 19.D).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stackup: Option<crate::board::asks::StackupArg>,
        /// A preset's name: the board's rules re-judged under it (#1487).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        preset: Option<String>,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.delete")]
    BoardDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Place parts: one (`ref`, `at`, `rotation`) or, with `ops`,
    /// several, all or nothing.
    #[serde(rename = "board.place")]
    BoardPlace {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// The designator's place on the board, `[x, y]` lengths, turned
        /// into the part's frame (#1488).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_at_board: Option<[String; 2]>,
        /// The designator's rotation, degrees.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_rotation: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ref_hide: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        ref_show: bool,
        /// The designator drawn mirrored in the part's frame (#1814).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ref_mirror: Option<bool>,
        /// `[{ref, at?, rotation?, side?, near?, edge?, within?, hold_side?,
        /// unconstrain?, group?, ungroup?, ref_at?, ref_at_board?, ref_rotation?,
        /// ref_hide?, ref_show?, ref_mirror?, constraints?, fields?}]`, or one alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<crate::input::Ops<crate::board::asks::PlaceAsk>>,
        /// Between places the legaliser finds as near, which it takes
        /// (ryueda 16.I): the one with the fewer lint points (`tied`, the
        /// default), the first (`nearest`), or the fewest of up to 8 no
        /// more than 1 mm farther (`lint`).
        #[serde(default, skip_serializing_if = "crate::board::cmd::Prefer::is_default")]
        prefer: crate::board::cmd::Prefer,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.unplace")]
    BoardUnplace {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        r#ref: String,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's layers as PNG or SVG.
    #[serde(rename = "board.render")]
    BoardRender {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// With `tracks`: only those on this net (ryueda 15.E).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// With `tracks`: only those with a point within this part's
        /// courtyard or pads (ryueda 15.E).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        near: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// Tracks (design 732): one (`net`, `layer`, `width`, `path`, `id`) or,
    /// with `ops`, several, all or nothing. A path point is `[x, y]`
    /// (lengths) or a pad's or via's reference.
    /// Route a connection by intent (ryueda 8.A): `ask` is `{net, from, to
    /// | connection, layer?, steps?, width?, corners?, radius?, posture?,
    /// mode?, id?, search?, candidates?, via_style?}`, or a list of exactly one.
    #[serde(rename = "board.route")]
    BoardRoute {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: crate::input::One<crate::board::asks::RouteAsk>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A differential pair routed as one coupled path (ryueda 8.C): `ask`
    /// is `{net, from, to, layer?, steps?, corners?, radius?, posture?,
    /// mode?, id?}`, or a list of exactly one; `from` and `to` are parts
    /// (or pads of them).
    #[serde(rename = "board.pair")]
    BoardPair {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: crate::input::One<crate::board::asks::PairAsk>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Nets laid as parallel lanes at one pitch, one change (ryueda
    /// 24.B): `ask` is `{nets: [{net, from?, to?}], through, ends?,
    /// order?, pitch?, layer?, width?, corners?, posture?, mode?,
    /// search_layers?, id?}`, or a list of exactly one.
    #[serde(rename = "board.lanes")]
    BoardLanes {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: crate::input::One<crate::board::asks::LanesAsk>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A segment of a track replaced by meanders to a target length
    /// (ryueda 8.C): `ask` is `{net, track?, segment?, target? | match?,
    /// amplitude?, spacing?, side?, pair?, skew?}`.
    #[serde(rename = "board.tune")]
    BoardTune {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A track's segment dragged across itself, with shove (ryueda 8.B):
    /// `ask` is `{track, segment?, by? | to?, mode?}`.
    #[serde(rename = "board.track.drag")]
    BoardTrackDrag {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A via moved, its tracks following, with shove (ryueda 8.B): `ask`
    /// is `{via, to, mode?}`.
    #[serde(rename = "board.via.move")]
    BoardViaMove {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.track.add")]
    BoardTrackAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// `[{net, layer, width?, path, id?}]`, or one alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<crate::input::Ops<crate::board::asks::TrackAsk>>,
        /// The board's revision.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.track.edit")]
    BoardTrackEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        track: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        width: Option<String>,
        /// Points (`[x, y]` or a pad's or via's reference), or a
        /// `{start, edges}` contour.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<crate::board::asks::Path>,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.track.delete")]
    BoardTrackDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        tracks: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Vias: one (`net`, `at`, `drill`, `diameter`, `id`) or `ops`.
    #[serde(rename = "board.via.add")]
    BoardViaAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// One of its net's via styles (ryueda 16.F).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        via_style: Option<String>,
        /// The layer its barrel still reaches, back-drilled from the far
        /// surface (ryueda 16.F).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backdrill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backdrill_drill: Option<String>,
        /// `[{net, at, drill?, diameter?, from?, to?, id?, diameter_on?, unused?, via_style?, backdrill?, backdrill_drill?}]`, or one alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<crate::input::Ops<crate::board::asks::ViaAsk>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A via locked against shoves, or unlocked (ryueda 8.A); its
    /// per-layer diameters and unused rule (ryueda 22.B).
    #[serde(rename = "board.via.edit")]
    BoardViaEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        via: String,
        /// Another net to move it to (ryueda 15.B).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lock: Option<bool>,
        /// `LAYER=SIZE`; an empty SIZE takes a layer's diameter out.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        diameter_on: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unused: Option<String>,
        /// Back-drilled to this layer (ryueda 16.F).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backdrill: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        backdrill_drill: Option<String>,
        /// Its back-drill taken out.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_backdrill: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.via.delete")]
    BoardViaDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        vias: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Unplated holes: one (`at`, `drill`, `id`) or `ops`.
    #[serde(rename = "board.hole.add")]
    BoardHoleAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        at: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drill: Option<String>,
        /// Plated, with a ring `pad` wide (#1383).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        plated: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pad: Option<String>,
        /// A plated hole's net (#1383).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// A plated hole's ring where nothing of its net connects (#1382).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unused: Option<String>,
        /// A plated hole's ring under the mask (ryueda 25.B).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        tented: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// `[{at, drill, plated?, pad?, net?, unused?, tented?, id?}]`, or one alone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<crate::input::Ops<crate::board::asks::HoleAsk>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.hole.delete")]
    BoardHoleDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        holes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's lint findings and score (ryueda 16.H), in a region or of
    /// codes; with `explain`, one rule.
    #[serde(rename = "board.lint")]
    BoardLint {
        /// Answer with counts and the first findings.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        region: Option<String>,
        /// Only findings of these codes.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explain: Option<String>,
        /// With `explain`, an object of the board (`R1`, `R1/2`,
        /// `net:GND`, `track/<id>`): every value offered for it, and
        /// which won (ryueda 16.I).
        #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// The board rules by layer, with each one's state and findings on a
    /// board (ryueda 16.I).
    #[serde(rename = "board.lint.rule.list")]
    BoardLintRuleList {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
    },
    /// One board rule, by its full ID or as JSON, judged on a board: its
    /// findings and the score it would give, written nowhere.
    #[serde(rename = "board.lint.rule.test")]
    BoardLintRuleTest {
        rule: Value,
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
    },
    /// Sets a board's lint preferences (`lint.json`, ryueda 16.H): weights,
    /// severities and thresholds, each `null` for its default; the answer
    /// is what that did to its lint. With `id`, those of a scoped
    /// preference, and with `layer`, the project's or the organisation's
    /// for every board (ryueda 16.I).
    #[serde(rename = "board.lint.configure")]
    BoardLintConfigure {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        weights: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        severity: serde_json::Map<String, Value>,
        /// Thresholds by `CODE.NAME`: a length (`5mm`) or a whole number.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        params: serde_json::Map<String, Value>,
        /// The parts the score's points are spread over, at the least.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        normalise_per: Option<Value>,
        /// The project's (`lint.json`) or the organisation's (its
        /// `style.json`) instead of the board's.
        #[serde(
            default,
            skip_serializing_if = "crate::board::asks::LintLayer::is_board"
        )]
        layer: crate::board::asks::LintLayer,
        /// The scoped preference the settings are of; a new one needs a
        /// scope.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// Where it holds: a query (`{"region": "power"}`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<crate::query::Query>,
        /// The highest that holds wins; one above the highest when new.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        /// Scoped preferences to take out, by ID.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove: Vec<String>,
        /// By rule, whether its findings are DRC errors (`lint_mandatory`):
        /// the project's or the organisation's to say.
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        mandatory: serde_json::Map<String, Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's DRC findings; `check_failed` when one is an error.
    #[serde(rename = "board.drc")]
    BoardDrc {
        /// Answer with counts and the first findings (ryueda 8.A).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
    BoardRulesShow {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        /// The rules ryueda adds of its own, too (ryueda 16.E).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        builtin: bool,
    },
    /// `key=value` rules set on the board's defaults, or on a class.
    #[serde(rename = "board.rules.set")]
    BoardRulesSet {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.unset")]
    BoardRulesUnset {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        keys: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.explain")]
    BoardRulesExplain {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        refs: Vec<String>,
    },
    /// The rule catalogue (ryueda 16.A).
    #[serde(rename = "board.rules.kinds")]
    BoardRulesKinds {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        only: Option<String>,
    },
    /// A scoped rule (ryueda 16.A).
    #[serde(rename = "board.rules.add")]
    BoardRulesAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        id: String,
        /// Where it applies: a query (`{"net": "GND"}`, `{"all": [...]}`).
        scope: crate::query::Query,
        /// For a pair rule, the other item's query.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope2: Option<crate::query::Query>,
        priority: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.edit")]
    BoardRulesEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<crate::query::Query>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope2: Option<crate::query::Query>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_scope2: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unset: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.remove")]
    BoardRulesRemove {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ids: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.rules.severity")]
    BoardRulesSeverity {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        set: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Text on one layer, centred on `at`, mirrored on a bottom layer.
    #[serde(rename = "board.text.add")]
    BoardTextAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// Reads mirrored (true) or not (false); absent, a bottom layer's
        /// text reads mirrored (#1814).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mirror: Option<bool>,
        /// The edge the lines of a text of several align to, as it reads:
        /// `left` or `right`; absent, each is centred (#2191).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        justify: Option<crate::footprint::Justify>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Drawings: `ops` is a list of `{layer, type, …}` as a footprint's
    /// graphics; one alone is a list of one.
    #[serde(rename = "board.drawing.add")]
    BoardDrawingAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ops: crate::input::Ops<crate::board::asks::DrawingAsk>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A drawing's keys changed: `ops` one object of them (or a list of
    /// one; design 1366).
    #[serde(rename = "board.drawing.edit")]
    BoardDrawingEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        drawing: String,
        ops: crate::input::One<crate::board::asks::DrawingEditAsk>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.drawing.delete")]
    BoardDrawingDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        drawings: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board document (ryueda 20.D): `type` fabrication or custom.
    #[serde(rename = "board.document.create")]
    BoardDocumentCreate {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
    BoardDocumentList {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
    },
    /// With `items`, each sheet's items as `ryu_draw::json` writes them,
    /// each view's and annotation's ranges into them and where each
    /// stands (ryueda 20.F: what the app's Documents tile paints).
    #[serde(rename = "board.document.show")]
    BoardDocumentShow {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        document: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        items: bool,
    },
    #[serde(rename = "board.document.describe")]
    BoardDocumentDescribe {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        document: String,
    },
    /// The drawing lint's findings and each sheet's score, for one
    /// document or every one of the board's; with `explain`, one rule
    /// (ryueda 20.E).
    #[serde(rename = "board.document.lint")]
    BoardDocumentLint {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        document: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        explain: Option<String>,
    },
    /// `ops`: a list of `{op: add|remove|set|move, …}`, all or nothing.
    /// `{op: set, id, line, text}` sets one line of a note, counted from
    /// 1 (`text: null` takes it out).
    #[serde(rename = "board.document.edit")]
    BoardDocumentEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        document: String,
        ops: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.document.layout")]
    BoardDocumentLayout {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        document: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// One sheet as `png` or `svg`.
    #[serde(rename = "board.document.render")]
    BoardDocumentRender {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        document: String,
        format: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
    },
    #[serde(rename = "board.document.delete")]
    BoardDocumentDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        documents: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.document.rename")]
    BoardDocumentRename {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        document: String,
        to: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's channels (ryueda 12.D): each's kind, net, ends and
    /// faults.
    #[serde(rename = "board.si.channel.list")]
    BoardSiChannelList {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A channel's document and faults.
    #[serde(rename = "board.si.channel.show")]
    BoardSiChannelShow {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        channel: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    /// A channel (`boards/<b>/channels/<id>.json`): a net or a pair
    /// between two ends; or, with `all_controlled`, one per controlled
    /// net and pair without one.
    #[serde(rename = "board.si.channel.add")]
    BoardSiChannelAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// `{to, points}`, or `"none"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        band: Option<crate::input::OrNone<crate::si::channel::Band>>,
        /// `{impedance_tolerance_ppm, return_loss, insertion_loss}`, or `"none"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limits: Option<crate::input::OrNone<crate::si::cmd::LimitsAsk>>,
        /// `{impedance, rise, swing, low}`, or `"none"`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drive: Option<crate::input::OrNone<crate::si::channel::Drive>>,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        band: Option<crate::input::OrNone<crate::si::channel::Band>>,
        /// The whole limits object, or `"none"` to take them off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limits: Option<crate::input::OrNone<crate::si::cmd::LimitsAsk>>,
        /// The whole drive object, or `"none"` to take it off.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drive: Option<crate::input::OrNone<crate::si::channel::Drive>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.si.channel.delete")]
    BoardSiChannelDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        channels: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's channels run (or one): each's S-parameters judged, its
    /// TDR and TDT, and the SI findings with the board's waivers.
    #[serde(rename = "board.si.run")]
    BoardSiRun {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        /// The board `near` checks measure on (ryueda 22.F).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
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
        review: String,
        /// The code; none with `from` (the adopted finding's).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        severity: Option<String>,
        /// What it is about; none with `from` (the adopted finding's).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<String>,
        /// What was found; with `from`, the adopted finding's unless given.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// A check finding's ID to adopt, its code, severity, refs and
        /// message with it (ryueda 22.F).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// The board whose findings `from` is looked for in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        board: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A recorded finding resolved (or, with `waive`, waived: a waiver
    /// gives its reason).
    #[serde(rename = "review.record.close")]
    ReviewRecordClose {
        review: String,
        finding: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waive: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A recorded finding edited in place, its ID kept (ryueda 22.F):
    /// its code, severity, message, or refs (`refs` replacing them,
    /// `add_refs` and `remove_refs` changing them). An adopted finding
    /// whose code or refs change is the reviewer's own after that.
    #[serde(rename = "review.record.edit")]
    ReviewRecordEdit {
        review: String,
        finding: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        severity: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        refs: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add_refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove_refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A review's verdict (ryueda 22.F): `ready`, `ready_with_changes`
    /// or `not_ready`, with a summary, at the revisions it names now. The
    /// design's newest `not_ready` verdict fails `check` and release.
    #[serde(rename = "review.record.verdict")]
    ReviewRecordVerdict {
        review: String,
        verdict: String,
        summary: String,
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
        suggest: Option<crate::comment::Suggested>,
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
    CommentReply { comment: String, text: String },
    /// An open comment taken on by the caller.
    #[serde(rename = "comment.claim")]
    CommentClaim { comment: String },
    /// A comment settled: what settled it (a note, the activity entry or
    /// commit of the change), and an assumption's verdict and evidence.
    #[serde(rename = "comment.resolve")]
    CommentResolve {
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
    CommentReject { comment: String, note: String },
    /// A settled or claimed comment open again.
    #[serde(rename = "comment.reopen")]
    CommentReopen { comment: String },
    /// Its author's open, unclaimed comment changed.
    #[serde(rename = "comment.edit")]
    CommentEdit {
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
    CommentDelete { comment: String },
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        /// `{start, edges}` as an outline is written.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<crate::board::asks::ContourAsk>,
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
        /// `[{contour | rect, layer?, keep, id?}]`; one alone is a list of one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<crate::input::Ops<crate::board::asks::KeepoutAsk>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A keepout's contour, layers or kinds replaced.
    #[serde(rename = "board.keepout.edit")]
    BoardKeepoutEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        keepout: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<crate::board::asks::ContourAsk>,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        keepouts: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A room (ryueda 16.E): an area holding the parts a query names, on
    /// the sides it lists, and, strict, keeping every other part out.
    #[serde(rename = "board.room.add")]
    BoardRoomAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        /// `{start, edges}` as an outline is written.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<Value>,
        /// `[x0, y0, x1, y1]` lengths.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        /// A query over parts: those that belong in the room.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parts: Option<Value>,
        /// top, bottom or both; both when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sides: Vec<String>,
        /// Keep every part the query doesn't name out.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        strict: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// `[{contour | rect, parts, sides?, strict?, id?}]`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A room's contour, sides, parts or strictness replaced.
    #[serde(rename = "board.room.edit")]
    BoardRoomEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        room: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parts: Option<Value>,
        /// top, bottom or both.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        sides: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        strict: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.room.delete")]
    BoardRoomDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        rooms: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A pour (ryueda 7.D): copper of one net over a contour, a rectangle
    /// or the whole board on one layer; or, with `ops`, several.
    #[serde(rename = "board.pour.add")]
    BoardPourAdd {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<crate::board::asks::ContourAsk>,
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
        spokes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spoke_angle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        islands: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
        /// `[{net, layer, whole | rect | contour, …}]`; one alone is a list of one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ops: Option<crate::input::Ops<crate::board::asks::PourAsk>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A pour's fields given replaced.
    #[serde(rename = "board.pour.edit")]
    BoardPourEdit {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        pour: String,
        /// Another net to move it to (ryueda 15.B).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        whole: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rect: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        contour: Option<crate::board::asks::ContourAsk>,
        /// A list of contours; `[]` clears them.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cutouts: Option<Vec<crate::board::asks::ContourAsk>>,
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
        spokes: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        spoke_angle: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        islands: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "board.pour.delete")]
    BoardPourDelete {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        pours: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Each group of a board and its members.
    #[serde(rename = "board.group.list")]
    BoardGroupList {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
    },
    /// A group's members moved `by` [dx, dy], or turned `rotate` degrees
    /// about `about` (the members' box's centre when absent).
    #[serde(rename = "board.group.move")]
    BoardGroupMove {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        group: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// The unrouted connections of a board's open nets (design 924): the
    /// nearest links that would join each net's islands.
    #[serde(rename = "board.ratsnest")]
    BoardRatsnest {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        /// More nets, each's connections (ryueda 17.D's round).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
        /// A part (its designator or occurrence): only connections with an
        /// end on it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
    },
    /// Routed lengths (ryueda 8.C): one net, a class's, or every routed
    /// net's.
    #[serde(rename = "board.length")]
    BoardLength {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        net: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
    },
    /// A board's stackup as a table, or a proposed one in its place,
    /// written nowhere (ryueda 19.D).
    #[serde(rename = "board.stackup")]
    BoardStackup {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stackup: Option<Value>,
    },
    /// A net's impedance, layer by layer, or the calculator (ryueda 8.C):
    /// `ask` is `{net?, layer?, calc?, width?, gap?}`.
    #[serde(rename = "board.impedance")]
    BoardImpedance {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: Value,
    },
    /// The exact distance between two items of a board, per copper layer.
    #[serde(rename = "board.measure")]
    BoardMeasure {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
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
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        kind: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        layer: Option<String>,
    },
    /// The board in words (ryueda 17.A): parts, nets and a summary.
    #[serde(rename = "board.describe")]
    BoardDescribe {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        nets: Vec<String>,
    },
    /// Legal places for a via, a designator or a part (ryueda 17.B):
    /// `ask` is `{kind, count?, net?, for?, near?, within?, to_layer?,
    /// designator?, part?}`. Nothing is written.
    #[serde(rename = "board.find_site")]
    BoardFindSite {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        ask: Value,
    },
    /// A finding waived with a reason, or (`remove`) its waiver removed.
    #[serde(rename = "board.waive")]
    BoardWaive {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        finding: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// Every finding an import's source carried that the board has no
    /// worse, waived (ryueda 22.C, #1552).
    #[serde(rename = "board.waive_import")]
    BoardWaiveImport {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        import: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        codes: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A board's counts: parts placed, nets routed and open, findings.
    #[serde(rename = "board.status")]
    BoardStatus {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
    },
    /// The fabrication package (design 732): Gerber X2 per layer,
    /// Excellon drills, the BOM and pick and place (and both in the
    /// preset's assembly form) and `manifest.json`, each file's `text` in
    /// the answer. `drc_failed` while the board has a DRC error, unless
    /// the call's `allow_errors` (its [`Preview`]).
    /// A board's mechanical description, its PCBA document (ryueda 9.B):
    /// the document's text and the model files it names, or with `check`
    /// (a document's absolute path) whether that file is what would be
    /// written now.
    #[serde(rename = "board.mcad")]
    BoardMcad {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        vias: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        check: Option<String>,
    },
    /// What the 3D board draws (ryueda 19.F): the stackup's heights,
    /// each part's models' keys and poses or its placeholder and why, and
    /// each mesh's state; models not yet meshed are queued. With `since`
    /// the answer's `token`, an unchanged board answers its meshes alone.
    #[serde(rename = "board.model3d")]
    BoardModel3d {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        since: Option<String>,
        /// Wait for the models queued to be meshed (each at most
        /// `mesher::CAP`) before answering: a script's way, where a
        /// window watches for `model3d.meshed` instead.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        wait: bool,
    },
    /// A model's mesh for the 3D board (ryueda 19.F), by the key
    /// `board.model3d` gives (a STEP file's BLAKE3): `ryucad.mesh.1`
    /// bytes after the answer, its colours in `looks`; `state: pending`
    /// while it is meshed.
    #[serde(rename = "board.model_mesh")]
    BoardModelMesh { key: String },
    #[serde(rename = "board.export")]
    BoardExport {
        #[serde(default, skip_serializing_if = "BoardArg::is_none")]
        board: BoardArg,
        /// `gerber`, `ipc2581`, or both; `gerber` alone when empty
        /// (ryueda 9.A).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        formats: Vec<String>,
        /// The IPC-2581 file's time, `YYYY-MM-DDTHH:MM:SSZ`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        time_stamp: Option<String>,
        /// Leave the board's documents out of the package (ryueda 20.E).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_documents: bool,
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
        /// Harnesses added and removed (plan 18.C), before the ports.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        harnesses: Vec<crate::topcmd::HarnessOp>,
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
        /// A new ID, renamed everywhere (ryueda 15.B).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<String>,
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
    /// Add a user rule (ryueda 18.D) to a layer: `project`, `org` or
    /// `lib/<alias>`; its ID must be new there.
    #[serde(rename = "lint.rule.add")]
    LintRuleAdd {
        layer: String,
        rule: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        /// Each laid-out sheet's score with and without it, written
        /// nowhere.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// What the rule starts from: a recorded review finding (`<finding>`
        /// or `<review>/<finding>`) or a comment (`comment/<id>`); `rule`'s
        /// fields over what it gives.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from_comment: Option<String>,
    },
    /// Set fields of a user rule by its full ID (`null` takes one off).
    #[serde(rename = "lint.rule.edit")]
    LintRuleEdit {
        full: String,
        set: Value,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
    },
    /// Remove a user rule's file, by its full ID.
    #[serde(rename = "lint.rule.remove")]
    LintRuleRemove {
        full: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// One user rule in effect, with its settings after the layers.
    #[serde(rename = "lint.rule.show")]
    LintRuleShow { full: String },
    /// Every rule by layer, with its state and findings.
    #[serde(rename = "lint.rule.list")]
    LintRuleList {},
    /// One rule, by its full ID or as JSON, judged over every laid-out
    /// block: its findings, or its faults where it doesn't judge.
    #[serde(rename = "lint.rule.test")]
    LintRuleTest { rule: Value },
    /// Each rule's test cases (`rules/<id>.test/<case>/`, named in its
    /// examples): all file rules', or those by full ID.
    #[serde(rename = "lint.test")]
    LintTest {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rules: Vec<String>,
    },
    /// Write a title-block template into this project's own library
    /// (plan 18.A): its JSON, and logos (PNG copied beside it; SVG
    /// converted to shapes) each into a rect of a variant.
    #[serde(rename = "title_block.put")]
    TitleBlockPut {
        id: String,
        /// The template, as `title_block::Template` reads it (ryueda 15.C).
        template: crate::title_block::Template,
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
    /// A harness type in this project's own library (plan 18.C): its
    /// members, each a net, a bus in notation or another type.
    #[serde(rename = "harness.create")]
    HarnessCreate {
        id: String,
        name: String,
        members: Vec<crate::harness::Member>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// A harness type renamed, members removed by name and added at the
    /// end.
    #[serde(rename = "harness.edit")]
    HarnessEdit {
        id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        add: Vec<crate::harness::Member>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        remove: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    /// One harness type (`<id>`, `<alias>/<id>`), its leaves and users.
    #[serde(rename = "harness.show")]
    HarnessShow { id: String },
    /// Every harness type the project's libraries hold.
    #[serde(rename = "harness.list")]
    HarnessList {},
    /// Remove a harness type nothing names.
    #[serde(rename = "harness.remove")]
    HarnessRemove {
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
        /// A JSON merge patch of the standards (ryueda 15.C: typed).
        patch: crate::standards::Patch,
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
        /// Offer the findings' fixes without trying them: the answer, and
        /// every finding with fixes, then says `fixes_checked: false`.
        /// What is written and the scores are the same.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        skip_fix_trials: bool,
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
        #[schemars(with = "Option<crate::schema::foreign::Theme>")]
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
        /// Text that isn't a thread anchor is answered with the form
        /// ryueda reads it as (ryueda 15.D, `refs::any`): `{ref, stands,
        /// canonical, kind}`. Without it, such text is refused, as the
        /// review service relies on.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        any: bool,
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
        #[schemars(with = "Option<crate::schema::foreign::Theme>")]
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
        /// Each section's counts by code with its first references, not
        /// every finding (ryueda 22.F, [`crate::erc::brief`]).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        brief: bool,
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
    /// Many writes as one change (ryueda 15.B): each op a request by
    /// method and params, run in order in one dry session, judged once on
    /// the end state, written once, one activity entry and one undo.
    /// `expect` is `batch::revision` of the project the batch was written
    /// against. `dry_run`, `brief` and `allow_errors` are the batch's
    /// preview (`Call`).
    #[serde(rename = "batch")]
    Batch {
        ops: Vec<BatchOp>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expect: Option<String>,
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
    /// name) moves them to the board instead, framing what it names. With
    /// `participant` the answer has their `view` after it. Needs the daemon.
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
        crate::input::read_request(json!({"method": method, "params": params})).map_err(|e| {
            // An unknown method is a usage fault, as it was.
            if let Some(msg) = e.message.strip_prefix("/method: ") {
                return Error::new(Code::Usage, format!("{method}: {msg}")).with("method", method);
            }
            let mut e = e.with("method", method);
            e.message = format!("{method}: {}", e.message);
            e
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
            | Request::SimNets { rev, .. }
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

    /// Whether the request writes the project's files. Each says so here, by
    /// name, so that a new one can't be left out; a debug build, and so every
    /// test, fails one that says it doesn't and does
    /// (`ryu_session::activity::ReadsOnly`).
    pub fn mutates(&self) -> bool {
        match self {
            // A dry run writes nothing.
            Request::LibUpdate { dry_run, .. }
            | Request::LibcompCreate { dry_run, .. }
            | Request::ImportAltium { dry_run, .. }
            | Request::ImportDesign { dry_run, .. }
            | Request::ImportUpdate { dry_run, .. } => !dry_run,
            Request::LibAdd { .. }
            | Request::LibPin { .. }
            | Request::DoctorRepair { .. }
            | Request::MergeResolve { .. }
            | Request::ProjectEdit { .. }
            | Request::SymbolCreate { .. }
            | Request::SymbolEdit { .. }
            | Request::SymbolDelete { .. }
            | Request::FootprintCreate { .. }
            | Request::FootprintEdit { .. }
            | Request::FootprintDelete { .. }
            | Request::LibcompEdit { .. }
            | Request::LibcompSimSet { .. }
            | Request::LibcompSimClear { .. }
            | Request::LibcompSiSet { .. }
            | Request::LibcompSiClear { .. }
            | Request::LibcompDelete { .. }
            | Request::ImportKicad { .. }
            | Request::ImportForget { .. }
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
            | Request::ReviewRecordEdit { .. }
            | Request::ReviewRecordVerdict { .. }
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
            | Request::BoardRulesAdd { .. }
            | Request::BoardRulesEdit { .. }
            | Request::BoardRulesRemove { .. }
            | Request::BoardRulesSeverity { .. }
            | Request::BoardLintConfigure { .. }
            | Request::BoardWaive { .. }
            | Request::BoardWaiveImport { .. }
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
            | Request::BoardRoomAdd { .. }
            | Request::BoardRoomEdit { .. }
            | Request::BoardRoomDelete { .. }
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
            | Request::BoardLanes { .. }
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
            | Request::HarnessCreate { .. }
            | Request::HarnessEdit { .. }
            | Request::HarnessRemove { .. }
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
            | Request::LintRuleAdd { .. }
            | Request::LintRuleEdit { .. }
            | Request::LintRuleRemove { .. }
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
            | Request::Batch { .. }
            | Request::Undo { .. }
            | Request::Redo { .. }
            | Request::TitleBlockPut { .. }
            | Request::TitleBlockRemove { .. }
            | Request::StyleTitleBlockSet { .. }
            | Request::StyleLock { .. } => true,
            // These read.
            Request::ProjectInfo { .. }
            | Request::LibFetch { .. }
            | Request::LibList { .. }
            | Request::LibOutdated { .. }
            | Request::LibUses { .. }
            | Request::LibParts { .. }
            | Request::BomGet { .. }
            | Request::BomDiff { .. }
            | Request::BomWhereUsed { .. }
            | Request::LibCheck { .. }
            | Request::SymbolShow { .. }
            | Request::SymbolList { .. }
            | Request::FootprintShow { .. }
            | Request::FootprintList { .. }
            | Request::FootprintScene { .. }
            | Request::SymbolScene { .. }
            | Request::SymbolRender { .. }
            | Request::LibcompDatasheet { .. }
            | Request::FootprintRender { .. }
            | Request::LibcompShow { .. }
            | Request::LibcompList { .. }
            | Request::SimModelCheck { .. }
            | Request::SimList { .. }
            | Request::SimShow { .. }
            | Request::SimNets { .. }
            | Request::SimRun { .. }
            | Request::SimNetlist { .. }
            | Request::LibcompSimShow { .. }
            | Request::PartsSearch { .. }
            | Request::PartsSync { .. }
            | Request::PartsSources { .. }
            | Request::PartsRefresh { .. }
            | Request::PdmConfig { .. }
            | Request::PropsGet { .. }
            | Request::ReleaseList { .. }
            | Request::ReleasePackage { .. }
            | Request::ReleasePackageVerify { .. }
            | Request::ReleaseCheck { .. }
            | Request::ReleaseSync { .. }
            | Request::PartsShow { .. }
            | Request::ImportList { .. }
            | Request::ImportShow { .. }
            | Request::ImportCheck { .. }
            | Request::RailList { .. }
            | Request::ClassList { .. }
            | Request::DesignList { .. }
            | Request::PresetList { .. }
            | Request::PresetShow { .. }
            | Request::PresetStackups { .. }
            | Request::BoardRender { .. }
            | Request::BoardScene { .. }
            | Request::BoardList { .. }
            | Request::BoardShow { .. }
            | Request::BoardLint { .. }
            | Request::BoardLintRuleList { .. }
            | Request::BoardLintRuleTest { .. }
            | Request::BoardDrc { .. }
            | Request::BoardRulesShow { .. }
            | Request::BoardRulesExplain { .. }
            | Request::BoardRulesKinds { .. }
            | Request::BoardDocumentList { .. }
            | Request::BoardDocumentShow { .. }
            | Request::BoardDocumentDescribe { .. }
            | Request::BoardDocumentLint { .. }
            | Request::BoardDocumentRender { .. }
            | Request::BoardDocumentExport { .. }
            | Request::BoardSiChannelList { .. }
            | Request::BoardSiChannelShow { .. }
            | Request::BoardSiRun { .. }
            | Request::ReviewChecklistRun { .. }
            | Request::ReviewBrief { .. }
            | Request::ReviewChecklistList { .. }
            | Request::ReviewRecordList { .. }
            | Request::ReviewRecordShow { .. }
            | Request::CommentList { .. }
            | Request::CommentShow { .. }
            | Request::BoardPiRun { .. }
            | Request::BoardSiTouchstoneCheck { .. }
            | Request::BoardGroupList { .. }
            | Request::BoardRatsnest { .. }
            | Request::BoardLength { .. }
            | Request::BoardStackup { .. }
            | Request::BoardImpedance { .. }
            | Request::BoardMeasure { .. }
            | Request::BoardNear { .. }
            | Request::BoardOverlaps { .. }
            | Request::BoardDescribe { .. }
            | Request::BoardFindSite { .. }
            | Request::BoardStatus { .. }
            | Request::BoardMcad { .. }
            | Request::BoardModel3d { .. }
            | Request::BoardModelMesh { .. }
            | Request::BoardExport { .. }
            | Request::BlockShow { .. }
            | Request::BlockList { .. }
            | Request::ComponentShow { .. }
            | Request::NetShow { .. }
            | Request::InstanceShow { .. }
            | Request::Netlist { .. }
            | Request::Erc { .. }
            | Request::LintGet { .. }
            | Request::LintRuleShow { .. }
            | Request::LintRuleList { .. }
            | Request::LintRuleTest { .. }
            | Request::LintTest { .. }
            | Request::TitleBlockShow { .. }
            | Request::TitleBlockList { .. }
            | Request::HarnessShow { .. }
            | Request::HarnessList { .. }
            | Request::StyleTitleBlock { .. }
            | Request::StyleGet { .. }
            | Request::StyleExplain { .. }
            | Request::StandardsGet { .. }
            | Request::LayoutInstructions { .. }
            | Request::Describe { .. }
            | Request::Render { .. }
            | Request::Output { .. }
            | Request::Resolve { .. }
            | Request::Query { .. }
            | Request::Scene { .. }
            | Request::Diff { .. }
            | Request::Check { .. }
            | Request::Doctor { .. }
            | Request::MergeStatus { .. }
            | Request::ActivityLog { .. }
            | Request::SessionHello { .. }
            | Request::ParticipantList { .. }
            | Request::CompareSet { .. }
            | Request::CompareGet { .. }
            | Request::HistoryLog { .. }
            | Request::SelectionGet { .. }
            | Request::SelectionSet { .. }
            | Request::HighlightSet { .. }
            | Request::HighlightClear { .. }
            | Request::ActivitySet { .. }
            | Request::ViewGet { .. }
            | Request::ViewSet { .. }
            | Request::ViewShow { .. }
            | Request::Subscribe { .. }
            | Request::DaemonStatus { .. }
            | Request::RequestCancel { .. }
            | Request::DaemonShutdown { .. } => false,
        }
    }
    /// [`Request::mutates`] whatever its own `dry_run` says: whether the
    /// request is a write (ryueda 15.A's preview). The requests with a dry
    /// run of their own say they write nothing when theirs is set.
    pub fn mutates_ignoring_dry(&self) -> bool {
        if self.mutates() {
            return true;
        }
        // A request with a dry run of its own, read again without it.
        let mut p = self.params();
        match p.as_object_mut().and_then(|o| o.remove("dry_run")) {
            Some(Value::Bool(true)) => Request::from_rpc(&self.method(), Some(p))
                .map(|r| r.mutates())
                .unwrap_or(false),
            _ => false,
        }
    }
}

/// What any request may carry beside its own params (ryueda 15.A): a dry
/// run, a brief answer, and leave to write errors. Read from and written
/// to the params' top level, so the wire is what it was for the 47
/// requests that carried `dry_run` and `brief` themselves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preview {
    pub dry_run: bool,
    pub brief: bool,
    pub allow_errors: bool,
}

/// A request and its [`Preview`]: what the daemon parses and the CLI
/// sends.
#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub req: Request,
    pub preview: Preview,
}

/// Every write's method (ryueda 15.B): what [`Request::mutates`] lists,
/// by method. `batch::batchable` reads it, since a method alone can't be
/// asked; `writes_are_the_requests_that_mutate` keeps the two the same.
pub const WRITES: &[&str] = &[
    "batch",
    "lib.add",
    "lib.pin",
    "lib.update",
    "doctor.repair",
    "merge.resolve",
    "project.edit",
    "symbol.create",
    "symbol.edit",
    "symbol.delete",
    "footprint.create",
    "footprint.edit",
    "harness.create",
    "harness.edit",
    "harness.remove",
    "footprint.delete",
    "libcomp.create",
    "libcomp.edit",
    "libcomp.sim.set",
    "libcomp.sim.clear",
    "libcomp.si.set",
    "libcomp.si.clear",
    "libcomp.delete",
    "import.kicad",
    "import.altium",
    "import.forget",
    "import.design",
    "import.update",
    "rail.add",
    "rail.edit",
    "tag",
    "annotate",
    "annotate.lock",
    "annotate.unlock",
    "style.set",
    "style.unset",
    "style.rule",
    "style.palette",
    "style.lock",
    "style.title_block.set",
    "title_block.put",
    "title_block.remove",
    "rail.delete",
    "class.add",
    "class.edit",
    "class.delete",
    "design.create",
    "design.edit",
    "design.delete",
    "preset.create",
    "preset.edit",
    "preset.delete",
    "sim.create",
    "sim.edit",
    "sim.delete",
    "review.record.add",
    "review.record.finding",
    "review.record.close",
    "review.record.edit",
    "review.record.verdict",
    "comment.add",
    "comment.reply",
    "comment.claim",
    "comment.resolve",
    "comment.reject",
    "comment.reopen",
    "comment.edit",
    "comment.delete",
    "comment.apply",
    "assuming",
    "board.create",
    "board.rules.set",
    "board.rules.unset",
    "board.rules.add",
    "board.rules.edit",
    "board.rules.remove",
    "board.rules.severity",
    "board.lint.configure",
    "board.waive",
    "board.waive_import",
    "board.group.move",
    "board.keepout.add",
    "board.si.channel.add",
    "board.si.channel.edit",
    "board.si.channel.delete",
    "board.text.add",
    "board.drawing.add",
    "board.drawing.edit",
    "board.drawing.delete",
    "board.document.create",
    "board.document.edit",
    "board.document.layout",
    "board.document.delete",
    "board.document.rename",
    "board.keepout.edit",
    "board.keepout.delete",
    "board.room.add",
    "board.room.edit",
    "board.room.delete",
    "board.pour.add",
    "board.pour.edit",
    "board.pour.delete",
    "board.group.flip",
    "board.edit",
    "board.envelope.apply",
    "board.envelope.detach",
    "board.delete",
    "board.place",
    "board.unplace",
    "board.route",
    "board.pair",
    "board.lanes",
    "board.tune",
    "board.track.drag",
    "board.via.move",
    "board.track.add",
    "board.track.edit",
    "board.track.delete",
    "board.unroute",
    "board.fanout",
    "board.swap",
    "board.via.add",
    "board.via.edit",
    "board.via.delete",
    "board.hole.add",
    "board.hole.delete",
    "block.create",
    "block.edit",
    "block.delete",
    "component.add",
    "component.edit",
    "component.delete",
    "connect",
    "disconnect",
    "nc",
    "net.add",
    "net.edit",
    "net.rename",
    "net.join",
    "net.delete",
    "instance.add",
    "instance.edit",
    "instance.delete",
    "erc.waive",
    "erc.configure",
    "lint.configure",
    "lint.rule.add",
    "lint.rule.edit",
    "lint.rule.remove",
    "standards.set",
    "parts.configure",
    "pdm.init",
    "pdm.new_id",
    "pdm.configure",
    "props.set",
    "release.propose",
    "release.obsolete",
    "layout",
    "layout.place",
    "undo",
    "redo",
];

/// Requests whose own `dry_run` field is theirs (each runs its dry run
/// itself): the key stays in their params.
pub const OWN_DRY: [&str; 13] = [
    "lib.update",
    "libcomp.create",
    "release.propose",
    "import.kicad",
    "import.altium",
    "import.design",
    "import.update",
    "lint.configure",
    "lint.rule.add",
    "lint.rule.edit",
    "layout",
    "layout.place",
    "annotate",
];

/// Reads whose own `brief` field is theirs.
const OWN_BRIEF: [&str; 4] = ["board.drc", "board.lint", "sim.run", "check"];

impl Call {
    /// Whether it writes the project's files; a dry run doesn't.
    pub fn writes(&self) -> bool {
        self.req.mutates() && !self.preview.dry_run
    }

    /// Reads a request and its preview from its method and params.
    pub fn from_rpc(method: &str, params: Option<Value>) -> Result<Call> {
        let mut params = params.unwrap_or_else(|| json!({}));
        let mut preview = Preview::default();
        if let Some(o) = params.as_object_mut() {
            let mut take = |k: &str, keep: bool| -> Result<bool> {
                let v = if keep { o.get(k).cloned() } else { o.remove(k) };
                match v {
                    None => Ok(false),
                    Some(Value::Bool(b)) => Ok(b),
                    Some(_) => Err(Error::new(
                        Code::InvalidDocument,
                        format!("{method}: {k} is a boolean"),
                    )
                    .with("method", method)
                    .with("pointer", format!("/{k}"))),
                }
            };
            preview.dry_run = take("dry_run", OWN_DRY.contains(&method))?;
            preview.brief = take("brief", OWN_BRIEF.contains(&method))?;
            preview.allow_errors = take("allow_errors", false)?;
        }
        Ok(Call {
            req: Request::from_rpc(method, Some(params))?,
            preview,
        })
    }

    pub fn method(&self) -> String {
        self.req.method()
    }

    /// The request's params with the preview's flags that are set.
    pub fn params(&self) -> Value {
        let mut p = self.req.params();
        if let Some(o) = p.as_object_mut() {
            for (k, on) in [
                ("dry_run", self.preview.dry_run),
                ("brief", self.preview.brief),
                ("allow_errors", self.preview.allow_errors),
            ] {
                if on {
                    o.insert(k.into(), json!(true));
                }
            }
        }
        p
    }

    /// Sets the preview from the CLI's global flags; refused on a request
    /// they mean nothing to: `--dry-run` and `--allow-errors` on a read
    /// (but `board export --allow-errors`), `--brief` on a read other than
    /// `board drc` and `sim run`.
    pub fn set_preview(&mut self, dry: bool, brief: bool, allow_errors: bool) -> Result<()> {
        let writes = self.req.mutates_ignoring_dry();
        let method = self.req.method();
        let own_brief = OWN_BRIEF.contains(&method.as_str());
        if dry && !writes {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{method} writes nothing: --dry-run is for writes"),
            )
            .with("flag", "--dry-run"));
        }
        if allow_errors && !writes && method != "board.export" {
            return Err(Error::new(
                Code::InvalidParam,
                format!("{method} writes nothing: --allow-errors is for writes and board export"),
            )
            .with("flag", "--allow-errors"));
        }
        if brief && !writes && !own_brief {
            return Err(Error::new(
                Code::InvalidParam,
                "--brief is for writes, board drc, board lint, sim run and check",
            )
            .with("flag", "--brief"));
        }
        // The requests with fields of their own take the flags there too:
        // read again from their params with the flag set.
        let own_dry = dry && OWN_DRY.contains(&method.as_str());
        if own_dry || (brief && own_brief) {
            let mut p = self.req.params();
            if let Some(o) = p.as_object_mut() {
                if own_dry {
                    o.insert("dry_run".into(), json!(true));
                }
                if brief && own_brief {
                    o.insert("brief".into(), json!(true));
                }
            }
            self.req = Request::from_rpc(&method, Some(p))?;
        }
        self.preview = Preview {
            dry_run: dry || self.preview.dry_run,
            brief: brief || self.preview.brief,
            allow_errors,
        };
        Ok(())
    }
}

impl From<Request> for Call {
    fn from(req: Request) -> Call {
        // A request's own flags, as its params hold them.
        let p = req.params();
        let on = |k: &str| p.get(k) == Some(&json!(true));
        let preview = Preview {
            dry_run: on("dry_run"),
            brief: on("brief"),
            ..Preview::default()
        };
        Call { req, preview }
    }
}

impl ryu_session::client::Call for Call {
    fn method(&self) -> String {
        Call::method(self)
    }

    fn params(&self) -> Value {
        Call::params(self)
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

    #[test]
    fn a_batch_is_a_long_write_of_protocol_two() {
        assert_eq!(PROTOCOL_VERSION, 2);
        let c = Call::from_rpc(
            "batch",
            Some(json!({
                "ops": [{"method": "net.add", "params": {"block": "b", "name": "N"}}],
                "expect": "abc", "dry_run": true, "allow_errors": true
            })),
        )
        .unwrap();
        assert!(c.preview.dry_run && c.preview.allow_errors);
        match &c.req {
            Request::Batch { ops, expect } => {
                assert_eq!(ops.len(), 1);
                assert_eq!(expect.as_deref(), Some("abc"));
            }
            other => panic!("{other:?}"),
        }
        assert!(c.req.mutates());
        assert!(WRITES.contains(&"batch"));
        assert!(!crate::batch::batchable("batch"));
        assert!(<crate::Eda as ryu_session::Serve>::LONG.contains(&"batch"));
    }

    /// Each variant `mutates()` lists, by its serde rename, is in
    /// [`super::WRITES`], and nothing else is.
    #[test]
    fn writes_are_the_requests_that_mutate() {
        let text = include_str!("proto.rs");
        let body = text
            .split("pub fn mutates(&self) -> bool {")
            .nth(1)
            .unwrap()
            .split("// These read.")
            .next()
            .unwrap();
        let mut want: Vec<String> = Vec::new();
        for s in body.split("Request::").skip(1) {
            let v: String = s
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            let at = [" {", ",", "{"]
                .iter()
                .find_map(|end| text.find(&format!("\n    {v}{end}")));
            let Some(at) = at else { continue };
            let head = &text[..at];
            let r = head.rfind("rename = \"").unwrap();
            want.push(head[r + 10..].split('"').next().unwrap().to_owned());
        }
        want.sort();
        want.dedup();
        let mut got: Vec<String> = super::WRITES.iter().map(|s| (*s).to_owned()).collect();
        got.sort();
        assert_eq!(got, want, "WRITES must list every method mutates() does");
    }

    use super::*;

    /// ryueda 15.C: a symbol batch's ops are typed on the wire, the JSON
    /// the walker reads unchanged.
    #[test]
    fn symbol_ops_are_typed_on_the_wire() {
        let op = serde_json::json!({"op": "set", "pin": "1", "unit": null});
        let r = Request::from_rpc(
            "symbol.edit",
            Some(serde_json::json!({"symbol": "r", "ops": op})),
        )
        .unwrap();
        let Request::SymbolEdit { ops, .. } = &r else {
            panic!("a symbol edit");
        };
        assert_eq!(crate::input::values(&ops.0), [op]);
        let empty =
            Request::from_rpc("symbol.edit", Some(serde_json::json!({"symbol": "r"}))).unwrap();
        assert_eq!(
            serde_json::to_value(&empty).unwrap()["params"].get("ops"),
            None
        );
        let e = Request::from_rpc(
            "symbol.create",
            Some(serde_json::json!({"name": "R", "ops": [{"op": "set", "pin": "1", "side": "upward"}]})),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
        assert_eq!(e.details["pointer"], "/ops/0/side", "{e:?}");
    }

    /// ryueda 15.A: `OWN_DRY` names exactly the requests with a `dry_run`
    /// field of their own, so a write main adds one to isn't missed.
    #[test]
    fn own_dry_names_every_request_with_its_own_dry_run() {
        let s = include_str!("proto.rs");
        let enum_at = s.find("pub enum Request {").unwrap();
        let body = &s[enum_at..enum_at + s[enum_at..].find("\n}\n").unwrap()];
        let mut rename = "";
        let mut current = "";
        let mut owned = std::collections::BTreeSet::new();
        for line in body.lines() {
            let l = line.trim();
            if let Some(r) = l.strip_prefix("#[serde(rename = \"") {
                rename = r.trim_end_matches("\")]");
            } else if line.starts_with("    ") && !line.starts_with("     ") && l.ends_with('{') {
                current = rename;
            } else if l == "dry_run: bool," {
                owned.insert(current.to_owned());
            }
        }
        let listed: std::collections::BTreeSet<String> =
            OWN_DRY.iter().map(|m| (*m).to_owned()).collect();
        assert_eq!(owned, listed);
    }

    /// ryueda 15.A: dry_run, brief and allow_errors ride beside any
    /// request's params, and a request's own params are what they were.
    #[test]
    fn preview_rides_beside_every_request() {
        let c = Call::from_rpc(
            "net.add",
            Some(json!({"block": "b", "name": "N", "dry_run": true, "brief": true})),
        )
        .unwrap();
        assert_eq!(
            c.preview,
            Preview {
                dry_run: true,
                brief: true,
                allow_errors: false
            }
        );
        assert_eq!(c.req.method(), "net.add");
        assert_eq!(c.params()["dry_run"], json!(true));
        assert!(c.req.params().get("dry_run").is_none());
        let back = Call::from_rpc(&c.method(), Some(c.params())).unwrap();
        assert_eq!(back, c);
        // A request with a dry run of its own keeps its field.
        let l = Call::from_rpc("lib.update", Some(json!({"dry_run": true}))).unwrap();
        assert!(l.preview.dry_run);
        assert!(matches!(l.req, Request::LibUpdate { dry_run: true, .. }));
        // So do the reads with a brief of their own.
        let d = Call::from_rpc("board.drc", Some(json!({"board": "b", "brief": true}))).unwrap();
        assert!(matches!(d.req, Request::BoardDrc { brief: true, .. }));
        // A flag that isn't a boolean points at itself.
        let e = Call::from_rpc(
            "net.add",
            Some(json!({"block": "b", "name": "N", "dry_run": 1})),
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], json!("/dry_run"));
        // The CLI's flags: refused on a read, and taken on any write.
        let mut read = Call::from(Request::ProjectInfo {});
        assert_eq!(
            read.set_preview(true, false, false).unwrap_err().code,
            Code::InvalidParam
        );
        let mut w = Call::from_rpc("net.add", Some(json!({"block": "b", "name": "N"}))).unwrap();
        w.set_preview(true, true, true).unwrap();
        assert_eq!(
            w.preview,
            Preview {
                dry_run: true,
                brief: true,
                allow_errors: true
            }
        );
    }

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
                "sim.run",
                "batch"
            ]
        );
        let r = Request::from_rpc(
            "request.cancel",
            Some(json!({"token": "t1", "as": "agent"})),
        )
        .unwrap();
        assert!(!r.mutates());
        assert!(matches!(
            <crate::Eda as Serve>::control(&Call::from(r.clone())),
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
            },
            Request::BoardShow {
                board: "main".into(),
                pads: true,
                pours: true,
                tracks: true,
                vias: true,
                at: None,
                net: None,
                near: None,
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
                style: false,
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
                properties: [("finish".to_owned(), None)].into_iter().collect(),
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

    /// ryueda 15.C: every request's params have a schema, one `oneOf` arm a
    /// method, each naming its method as a constant.
    #[test]
    fn every_method_has_a_params_schema() {
        let root = schemars::generate::SchemaSettings::draft2020_12()
            .into_generator()
            .into_root_schema_for::<Request>()
            .to_value();
        let arms = root["oneOf"].as_array().expect("one arm a method");
        // Each arm is a `$ref` to its own definition (ref variants).
        let methods: Vec<&str> = arms
            .iter()
            .map(|a| {
                let name = a["$ref"]
                    .as_str()
                    .and_then(|r| r.strip_prefix("#/$defs/"))
                    .expect("an arm refers to its definition");
                root["$defs"][name]["properties"]["method"]["const"]
                    .as_str()
                    .expect("a method's name")
            })
            .collect();
        assert!(methods.contains(&"board.route"), "{methods:?}");
        assert!(methods.contains(&"symbol.edit"), "{methods:?}");
        assert_eq!(methods.len(), arms.len());
    }

    /// ryueda 15.C: a request's param at fault is pointed at below the
    /// params, with what was wanted or the names known; an unknown method
    /// stays a usage fault.
    #[test]
    fn a_wire_fault_points_below_the_params() {
        use crate::error::Code;
        let e = Request::from_rpc("project.edit", Some(json!({"sheet_size": "a9"}))).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
        assert_eq!(e.details["pointer"], "/sheet_size", "{e:?}");
        // The message names the place the details do (the review of #1947).
        assert!(
            e.message.starts_with("project.edit: /sheet_size: "),
            "{e:?}"
        );
        assert!(!e.message.contains("/params"), "{e:?}");
        assert_eq!(e.details["method"], "project.edit");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k == "a4"),
            "{e:?}"
        );
        let e = Request::from_rpc("project.edit", Some(json!({"sheet_sise": "a4"}))).unwrap_err();
        assert_eq!(e.details["pointer"], "/sheet_sise", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .iter()
                .any(|k| k == "sheet_size"),
            "{e:?}"
        );
        let e = Request::from_rpc("project.edit", Some(json!({"fit": 3}))).unwrap_err();
        assert_eq!(e.details["pointer"], "/fit", "{e:?}");
        assert_eq!(e.details["wanted"], "a boolean", "{e:?}");
        let e = Request::from_rpc("project.edits", None).unwrap_err();
        assert_eq!(e.code, Code::Usage, "{e:?}");
        assert!(
            e.message.starts_with("project.edits: unknown variant"),
            "{}",
            e.message
        );
    }

    #[test]
    fn board_outlines_and_cutouts_are_typed_on_the_wire() {
        use crate::error::Code;
        let outline = json!({"start": ["0", "0"], "edges": [{"type": "line", "to": ["16.5", "0"]}, {"type": "arc", "mid": [1, 2], "to": [0, 0]}]});
        let r = Request::from_rpc(
            "board.create",
            Some(json!({"name": "B", "design": "d", "outline": outline})),
        )
        .unwrap();
        assert_eq!(r.params()["outline"], outline);
        let e = Request::from_rpc(
            "board.create",
            Some(json!({"name": "B", "design": "d", "outline": {"start": [0, 0], "edges": [{"type": "line", "too": [1, 0]}]}})),
        )
        .unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument, "{e:?}");
        assert_eq!(e.details["pointer"], "/outline/edges/0/too", "{e:?}");
        assert_eq!(e.details["known"], json!(["to"]), "{e:?}");
        let e = Request::from_rpc(
            "board.edit",
            Some(json!({"board": "b", "cutouts": [{"start": [0, 0], "edges": []}, {"start": [0], "edges": []}]})),
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/cutouts/1/start", "{e:?}");
    }

    #[test]
    fn pour_edits_cutouts_and_contour_are_typed_on_the_wire() {
        let cut = json!([{"start":["26mm","7mm"],"edges":[{"type":"line","to":["31.8mm","7mm"]},{"type":"line","to":["26mm","7mm"]}]}]);
        let r = Request::from_rpc(
            "board.pour.edit",
            Some(json!({"board": "b", "pour": "p", "cutouts": cut})),
        )
        .unwrap();
        assert_eq!(r.params()["cutouts"], cut);
        let e = Request::from_rpc(
            "board.pour.edit",
            Some(json!({"board": "b", "pour": "p", "contour": {"start": [0, 0], "edges": [{"type": "arc", "to": [1, 1]}]}})),
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/contour/edges/0/mid", "{e:?}");
    }

    #[test]
    fn rule_scopes_are_typed_on_the_wire() {
        use serde_json::json;
        let r = Request::from_rpc(
            "board.rules.add",
            Some(json!({"board": "b", "id": "r", "scope": {"part": "R1"}, "scope2": {"net": "GND"}, "priority": 1, "set": ["clearance=0.2mm"]})),
        )
        .unwrap();
        assert_eq!(r.params()["scope2"], json!({"net": "GND"}));
        let e = Request::from_rpc(
            "board.rules.edit",
            Some(json!({"board": "b", "id": "r", "scope": {"any": [{"prt": "R1"}]}})),
        )
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/scope/any/0", "{e:?}");
        assert!(
            e.details["known"]
                .as_array()
                .unwrap()
                .contains(&json!("part")),
            "{e:?}"
        );
    }
}
