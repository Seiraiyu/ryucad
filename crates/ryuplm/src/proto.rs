//! The requests the CLI and the daemon share, and what `version` says:
//! one definition, so they never diverge.

use crate::error::{Code, Error, Result};
use ryu_session::live::Kind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use ryu_session::rpc::Answer;

/// The protocol version. A CLI and a daemon talk only when theirs match.
pub const PROTOCOL_VERSION: u32 = 1;

/// What `ryuplm version` reports. Its `ryuplm` key is how a client tells
/// a ryuplm daemon from another product's.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VersionInfo {
    pub ryuplm: String,
    pub commit: String,
    pub target: String,
    pub protocol: u32,
    /// [`crate::OUTPUT_SCHEMA`]: the shape of the answers other tools
    /// read (0 from a ryuplm before it was said).
    #[serde(default)]
    pub schema_outputs: u64,
}

impl VersionInfo {
    /// This binary's version information.
    pub fn current() -> Self {
        Self {
            ryuplm: env!("CARGO_PKG_VERSION").to_owned(),
            commit: env!("RYUPLM_COMMIT").to_owned(),
            target: env!("RYUPLM_TARGET").to_owned(),
            protocol: PROTOCOL_VERSION,
            schema_outputs: crate::OUTPUT_SCHEMA,
        }
    }

    /// Whether `v` (a `version` object as JSON) is the same build: the same
    /// ryuplm, commit and protocol. The target may differ, as ryucad's may.
    pub fn same_build(&self, v: &Value) -> bool {
        let me = json!(self);
        ["ryuplm", "commit", "protocol"]
            .iter()
            .all(|k| v.get(k) == me.get(k))
    }
}

/// Every request a session answers, by JSON-RPC method name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", deny_unknown_fields)]
pub enum Request {
    #[serde(rename = "project.info")]
    ProjectInfo {},
    #[serde(rename = "item.create")]
    ItemCreate {
        #[serde(default, flatten)]
        fields: crate::items::Fields,
        /// The number, or the scheme whose next number to take ("" for
        /// the one that applies).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "item.show")]
    ItemShow { item: String },
    #[serde(rename = "item.list")]
    ItemList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        /// Found in the number, a previous number, the name or the
        /// description, whatever the case.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        /// A lifecycle state: `in_work`, `released`, `modified`,
        /// `obsolete`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
        /// `make` or `buy`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        make_buy: Option<String>,
        /// `errors` or `warnings`: items with at least one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        faults: Option<String>,
        /// An import mapping's name: items whose provenance names it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        /// `REG` or `REG:STATUS`: items by effective status (design 1028).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        compliance: Option<String>,
        /// Also count every item by class, state, findings and import,
        /// in the same pass (the window's Navigator).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        counts: bool,
        /// `id` (the default), `number`, `name`, `class`, `cost` (by
        /// currency, then unit cost; none last) or `compliance` (worst
        /// first, by regulation in order).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sort: Option<String>,
        /// Rows skipped before the first returned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<usize>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    #[serde(rename = "item.edit")]
    ItemEdit {
        item: String,
        #[serde(default, flatten)]
        fields: crate::items::Fields,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unset: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "item.renumber")]
    ItemRenumber {
        item: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "item.delete")]
    ItemDelete {
        item: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "item.link")]
    ItemLink {
        item: String,
        product: String,
        /// A project ID, or the project's folder (absolute, or relative
        /// to the catalogue).
        project: String,
        part: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "item.unlink")]
    ItemUnlink {
        item: String,
        product: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.add")]
    DocumentAdd {
        /// The file to add: an absolute path the session reads. Exactly one
        /// of `file` and `drive`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        /// The document scheme whose next number to take ("" for the one
        /// there is).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        #[serde(default, flatten)]
        fields: crate::documents::New,
        /// `git` or `service`; the catalogue's default when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        storage: Option<String>,
        /// A Drive revision the CLI pinned.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        drive: Option<crate::docstore::DrivePin>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.show")]
    DocumentShow { document: String },
    #[serde(rename = "document.list")]
    DocumentList {
        #[serde(default, rename = "type", skip_serializing_if = "Option::is_none")]
        doc_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        /// A Git revision of the catalogue: the working files by default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
    },
    #[serde(rename = "document.edit")]
    DocumentEdit {
        document: String,
        #[serde(default, flatten)]
        fields: crate::documents::New,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unset: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.renumber")]
    DocumentRenumber {
        document: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.replace")]
    DocumentReplace {
        document: String,
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        media_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.move")]
    DocumentMove {
        document: String,
        /// `git` or `service`.
        storage: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.sync")]
    DocumentSync {
        document: String,
        /// The Drive revision the CLI pinned.
        pin: crate::docstore::DrivePin,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.remove")]
    DocumentRemove {
        document: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        detach: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.get")]
    DocumentGet {
        document: String,
        /// A Git revision, or `label:<L>`; the working files by default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        /// Where to write the bytes: an absolute path.
        out: String,
    },
    #[serde(rename = "document.attach")]
    DocumentAttach {
        /// A document of this catalogue (ID or number), or
        /// `<catalogue project ID>:<document ID>`.
        document: String,
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.detach")]
    DocumentDetach {
        document: String,
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "document.where_used")]
    DocumentWhereUsed {
        document: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_dependents: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        working: bool,
    },
    /// Where documents' bytes are (read only): the CLI asks before it
    /// fetches or uploads.
    #[serde(rename = "document.locate")]
    DocumentLocate {
        /// IDs or numbers; every document when empty.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        documents: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        /// Only documents of this storage (`git`, `service`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        storage: Option<String>,
        /// Only documents with a Drive pin.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        pinned: bool,
    },
    #[serde(rename = "eco.create")]
    EcoCreate {
        #[serde(default, flatten)]
        fields: crate::ecos::New,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        number: Option<String>,
        /// The ECO scheme whose next number to take ("" for the one there
        /// is, or the built-in ECO-{seq:5}).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        /// A change request to start from (design 1063): gh's issue JSON,
        /// `request read`'s answer or `review request`'s. Its title,
        /// reason and priority fill what `fields` leaves, and its issue
        /// goes in `closes`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        request: Option<Value>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.edit")]
    EcoEdit {
        eco: String,
        #[serde(default, flatten)]
        fields: crate::ecos::New,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unset: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.affect")]
    EcoAffect {
        eco: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        parts: Vec<String>,
        /// Every controlled part the change leaves uncovered (Task 19).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        uncovered: bool,
        /// With `uncovered`: the base, as `check --against` takes it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        against: Option<String>,
        #[serde(default, flatten)]
        dispositions: crate::ecos::Dispositions,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.row")]
    EcoRow {
        eco: String,
        item: String,
        row: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
        #[serde(default, flatten)]
        dispositions: crate::ecos::Dispositions,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.unaffect")]
    EcoUnaffect {
        eco: String,
        parts: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.documents")]
    EcoDocuments {
        eco: String,
        documents: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        detach: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.closes")]
    EcoCloses {
        eco: String,
        issues: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        remove: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.resolve")]
    EcoResolve {
        eco: String,
        /// `rejected` or `cancelled`; none clears the resolution.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.remove")]
    EcoRemove {
        eco: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "eco.list")]
    EcoList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        state: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
    },
    #[serde(rename = "eco.show")]
    EcoShow { eco: String },
    #[serde(rename = "eco.check")]
    EcoCheck {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        against: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    #[serde(rename = "eco.impact")]
    EcoImpact {
        eco: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_dependents: bool,
    },
    #[serde(rename = "item.history")]
    ItemHistory { item: String },
    /// A change request read (design 1063): gh's issue JSON, or with
    /// `bare` a body, its references resolved in this catalogue and
    /// those `within` names. Named `change_request.*`: `request.cancel`
    /// is a protocol request's.
    #[serde(rename = "change_request.read")]
    ChangeRequestRead {
        input: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        bare: bool,
        /// Other catalogues' folders, looked in after this one.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    /// A change request's body as the form writes it.
    #[serde(rename = "change_request.write")]
    ChangeRequestWrite {
        parts: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        priority: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    #[serde(rename = "bom.add")]
    BomAdd {
        item: String,
        #[serde(default, flatten)]
        fields: crate::bom::LineFields,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "bom.edit")]
    BomEdit {
        item: String,
        line: String,
        #[serde(default, flatten)]
        fields: crate::bom::LineFields,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        unset: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "bom.remove")]
    BomRemove {
        item: String,
        line: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "bom.get")]
    BomGet {
        item: String,
        /// A Git revision, or label:<L> (label:<item>/<L>); the working files by default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<usize>,
        /// Folders searched for representations besides the work tree
        /// and `pdm.dependents`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        /// Each line's unit and extended cost, and the sum per currency
        /// (design 1028).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cost: bool,
        /// Costs rolled: a child with lines and no recorded cost costed by
        /// its own BOM's sum, at every depth. Implies `cost`.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        rolled: bool,
    },
    #[serde(rename = "bom.diff")]
    BomDiff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
        /// A Git revision, or label:<L> (label:<item>/<L>); the working files by default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        /// Each changed line's extended cost before and after, and each
        /// item's sum (design 1028).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        cost: bool,
    },
    #[serde(rename = "bom.where_used")]
    BomWhereUsed {
        item: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        no_dependents: bool,
        /// Working files only, no releases.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        working: bool,
    },
    #[serde(rename = "reps.list")]
    RepsList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        /// Folders searched besides the work tree and `pdm.dependents`.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    #[serde(rename = "index")]
    Index {
        /// The file to write, an absolute path: the CLI makes it one.
        out: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    #[serde(rename = "import.guess")]
    ImportGuess {
        /// An absolute path: the CLI makes it one.
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sheet: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        delimiter: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        encoding: Option<String>,
        /// JSON and XML: where the records are, instead of the proposal.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        records: Option<String>,
        /// CSV and XLSX: the row the column names are on (from 1), instead
        /// of the guess.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        header_row: Option<u64>,
        /// Save the proposal as `imports/<save>.json`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        save: Option<String>,
    },
    #[serde(rename = "import.check")]
    ImportCheck {
        name: String,
        file: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
    },
    #[serde(rename = "import.run")]
    ImportRun {
        name: String,
        file: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        /// `source` or `catalogue`: how a conflict is settled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        prefer: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        /// Numbers the ledger handed out, by scheme, taken in order by the
        /// items an `assign` import creates (the CLI fills it, ryuplm 2.B).
        #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
        numbers: std::collections::BTreeMap<String, Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "import.list")]
    ImportList {},
    /// What the CLI reads before it asks the ledger (ryuplm 2.B): see
    /// `numbers::local`. Reads only.
    #[serde(rename = "number.local")]
    NumberLocal {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
        /// `eco` for an ECO scheme's next number; else items'.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        kind: Option<String>,
    },
    #[serde(rename = "compliance.declare")]
    ComplianceDeclare {
        items: Vec<String>,
        regulation: String,
        #[serde(flatten)]
        declaration: crate::complying::Declare,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aml: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "compliance.show")]
    ComplianceShow {
        item: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regulation: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        as_of: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    #[serde(rename = "compliance.list")]
    ComplianceList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regulation: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        status: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        declared: Option<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        expiring: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        fresh: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        as_of: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<usize>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    #[serde(rename = "compliance.diff")]
    ComplianceDiff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        regulation: Option<String>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
    },
    #[serde(rename = "compliance.clear")]
    ComplianceClear {
        items: Vec<String>,
        regulation: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        aml: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "cost.set")]
    CostSet {
        items: Vec<String>,
        amount: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        currency: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        per: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        as_of: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "cost.clear")]
    CostClear {
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "settings.show")]
    SettingsShow {},
    #[serde(rename = "settings.edit")]
    SettingsEdit {
        #[serde(flatten)]
        change: crate::settings::Change,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "check")]
    Check {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        within: Vec<String>,
        /// A Git revision to compare with: each fault says whether it is
        /// `new` since then, and the report gains the items and BOM lines
        /// changed (`against`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        against: Option<String>,
        /// The day evidence is judged at (design 1028): today, as the CLI
        /// fills it, when absent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        as_of: Option<String>,
    },
    #[serde(rename = "release.propose")]
    ReleasePropose {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        items: Vec<String>,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        all: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        dry_run: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "release.obsolete")]
    ReleaseObsolete {
        item: String,
        label: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        note: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
    },
    #[serde(rename = "release.list")]
    ReleaseList {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
    },
    #[serde(rename = "release.check")]
    ReleaseCheck {},
    #[serde(rename = "release.sync")]
    ReleaseSync {},
    #[serde(rename = "diff")]
    Diff {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    #[serde(rename = "resolve")]
    Resolve {
        /// `item/<id>` or `item/<id>/line/<line>`.
        refs: Vec<String>,
        /// A Git revision, or label:<L> (label:<item>/<L>); the working files by default.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rev: Option<String>,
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
    /// A participant's selection, and what each reference names:
    /// `participant`, else the one human (an agent asks what the person
    /// points at). Needs the daemon.
    #[serde(rename = "selection.get")]
    SelectionGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// The caller's selection: `refs` (`item/<id or number>`,
    /// `item/<id>/line/<line>`, `eco/<id or number>`,
    /// `eco/<eco>/affected/<part>`, `import/<name>`) replace it, or with
    /// `mode` are added or taken out; none clears it. Needs the daemon.
    #[serde(rename = "selection.set")]
    SelectionSet {
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        refs: Vec<String>,
        #[serde(default)]
        mode: ryu_session::live::SelectMode,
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
    /// What a participant's window shows (`item`, `tab`, `list`,
    /// `shown_by`): `participant`, else the one human. Needs the daemon.
    #[serde(rename = "view.get")]
    ViewGet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// The caller's window's view, whole: the open item and ECO (ID or
    /// number), its tab and the list's filter. Needs the daemon.
    #[serde(rename = "view.set")]
    ViewSet {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        item: Option<String>,
        /// The open ECO, by ID or number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        eco: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        tab: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        list: Option<crate::view::List>,
    },
    /// Shows a reference to `participant`, else to every person attached:
    /// an item opens, a line opens its item at the BOM, an import opens
    /// the Imports tab, an ECO opens at the ECOs tab, and their selection becomes it. Needs the daemon.
    #[serde(rename = "view.show")]
    ViewShow {
        #[serde(rename = "ref")]
        reference: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        participant: Option<String>,
    },
    /// Cancels the caller's running long request named `token` (the
    /// connection's participant's, or on a connection that said no hello
    /// the agent `as`'s). Answered by the daemon's loop.
    #[serde(rename = "request.cancel")]
    RequestCancel {
        token: String,
        #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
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
    #[serde(rename = "subscribe")]
    Subscribe {
        #[serde(default)]
        topics: Vec<String>,
    },
    #[serde(rename = "daemon.status")]
    DaemonStatus {},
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

    /// Whether the request may write files (the activity log records it).
    /// Each says so here, by name, so that a new one can't be left out; a
    /// debug build, and so every test, fails one that says it doesn't and
    /// does (`ryu_session::activity::ReadsOnly`).
    pub fn mutates(&self) -> bool {
        match self {
            Request::ItemCreate { .. }
            | Request::ItemEdit { .. }
            | Request::ItemRenumber { .. }
            | Request::ItemDelete { .. }
            | Request::ItemLink { .. }
            | Request::ItemUnlink { .. }
            | Request::DocumentAdd { .. }
            | Request::DocumentEdit { .. }
            | Request::DocumentRenumber { .. }
            | Request::DocumentReplace { .. }
            | Request::DocumentMove { .. }
            | Request::DocumentSync { .. }
            | Request::DocumentRemove { .. }
            | Request::DocumentAttach { .. }
            | Request::DocumentDetach { .. }
            | Request::EcoCreate { .. }
            | Request::EcoEdit { .. }
            | Request::EcoAffect { .. }
            | Request::EcoRow { .. }
            | Request::EcoUnaffect { .. }
            | Request::EcoDocuments { .. }
            | Request::EcoCloses { .. }
            | Request::EcoResolve { .. }
            | Request::EcoRemove { .. }
            | Request::BomAdd { .. }
            | Request::BomEdit { .. }
            | Request::BomRemove { .. }
            | Request::SettingsEdit { .. }
            | Request::ComplianceDeclare { .. }
            | Request::ComplianceClear { .. }
            | Request::CostSet { .. }
            | Request::CostClear { .. }
            | Request::ImportGuess { .. }
            | Request::ImportRun { .. }
            | Request::ReleasePropose { .. }
            | Request::ReleaseObsolete { .. }
            | Request::Undo { .. }
            | Request::Redo { .. } => true,
            // These read.
            Request::ProjectInfo { .. }
            | Request::ItemShow { .. }
            | Request::ItemList { .. }
            | Request::DocumentShow { .. }
            | Request::DocumentList { .. }
            | Request::DocumentGet { .. }
            | Request::DocumentWhereUsed { .. }
            | Request::DocumentLocate { .. }
            | Request::EcoList { .. }
            | Request::EcoShow { .. }
            | Request::EcoCheck { .. }
            | Request::EcoImpact { .. }
            | Request::ItemHistory { .. }
            | Request::ChangeRequestRead { .. }
            | Request::ChangeRequestWrite { .. }
            | Request::BomGet { .. }
            | Request::BomDiff { .. }
            | Request::BomWhereUsed { .. }
            | Request::RepsList { .. }
            | Request::Index { .. }
            | Request::ImportCheck { .. }
            | Request::ImportList { .. }
            | Request::NumberLocal { .. }
            | Request::ComplianceShow { .. }
            | Request::ComplianceList { .. }
            | Request::ComplianceDiff { .. }
            | Request::SettingsShow { .. }
            | Request::Check { .. }
            | Request::ReleaseList { .. }
            | Request::ReleaseCheck { .. }
            | Request::ReleaseSync { .. }
            | Request::Diff { .. }
            | Request::Resolve { .. }
            | Request::ActivityLog { .. }
            | Request::SelectionGet { .. }
            | Request::SelectionSet { .. }
            | Request::HighlightSet { .. }
            | Request::HighlightClear { .. }
            | Request::ActivitySet { .. }
            | Request::ViewGet { .. }
            | Request::ViewSet { .. }
            | Request::ViewShow { .. }
            | Request::RequestCancel { .. }
            | Request::SessionHello { .. }
            | Request::ParticipantList { .. }
            | Request::Subscribe { .. }
            | Request::DaemonStatus { .. }
            | Request::DaemonShutdown { .. } => false,
        }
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
    use super::*;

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
    fn a_version_from_before_the_contract_reads_as_schema_zero() {
        let me = VersionInfo::current();
        assert_eq!(me.schema_outputs, crate::OUTPUT_SCHEMA);
        let old: VersionInfo = serde_json::from_value(
            json!({"ryuplm": "0.1.0", "commit": "c", "target": "t", "protocol": 1}),
        )
        .unwrap();
        assert_eq!(old.schema_outputs, 0);
        // The contract's number is no part of being the same build.
        let mut v = json!(me);
        v["schema_outputs"] = json!(7);
        assert!(me.same_build(&v));
    }

    #[test]
    fn requests_round_trip_through_rpc() {
        let reqs = [
            Request::ProjectInfo {},
            Request::DocumentAdd {
                file: Some("/tmp/spec.pdf".into()),
                number: None,
                next: Some(String::new()),
                fields: crate::documents::New {
                    title: Some("Spec".into()),
                    doc_type: Some("specification".into()),
                    ..Default::default()
                },
                storage: None,
                drive: None,
                expected_revision: None,
            },
            Request::DocumentSync {
                document: "DOC-1".into(),
                pin: crate::docstore::DrivePin {
                    drive_id: "f1".into(),
                    revision: "r2".into(),
                    name: "Spec.pdf".into(),
                    media_type: "application/pdf".into(),
                    size: 3,
                    blake3: "a".repeat(64),
                },
                dry_run: true,
                expected_revision: None,
            },
            Request::DocumentLocate {
                documents: vec!["DOC-1".into()],
                rev: Some("HEAD".into()),
                storage: Some("service".into()),
                pinned: true,
            },
            Request::DocumentGet {
                document: "DOC-1".into(),
                rev: Some("label:A".into()),
                out: "/tmp/out.pdf".into(),
            },
            Request::ItemCreate {
                fields: crate::items::Fields {
                    name: Some("Bracket".into()),
                    ..Default::default()
                },
                number: None,
                next: Some("mech".into()),
                expected_revision: Some("r".into()),
            },
            Request::ItemEdit {
                item: "k3v9q2m8x4c1p".into(),
                fields: Default::default(),
                unset: vec!["class".into()],
                expected_revision: None,
            },
            Request::SettingsEdit {
                change: crate::settings::Change {
                    class: Some("fastener".into()),
                    ..Default::default()
                },
                expected_revision: None,
            },
            Request::Check {
                within: vec![],
                against: None,
                as_of: None,
            },
            Request::ReleasePropose {
                items: vec!["A-1".into()],
                all: false,
                dry_run: true,
                note: None,
                expected_revision: None,
            },
            Request::ItemLink {
                item: "A-1".into(),
                product: "ryucad".into(),
                project: "p".into(),
                part: "x".into(),
                expected_revision: None,
            },
            Request::BomEdit {
                item: "A-1".into(),
                line: "0000000000001".into(),
                fields: Default::default(),
                unset: vec!["find".into()],
                expected_revision: None,
            },
            Request::Undo { entry: None },
            Request::ImportGuess {
                file: "/x/items.csv".into(),
                sheet: None,
                delimiter: Some(";".into()),
                encoding: None,
                records: None,
                header_row: Some(2),
                save: Some("erp".into()),
            },
            Request::ImportCheck {
                name: "erp".into(),
                file: "/x/items.csv".into(),
                limit: Some(5),
            },
            Request::ImportRun {
                name: "erp".into(),
                file: "/x/items.csv".into(),
                dry_run: true,
                prefer: Some("source".into()),
                limit: None,
                numbers: Default::default(),
                expected_revision: None,
            },
            Request::ImportList {},
            Request::NumberLocal {
                next: Some(String::new()),
                class: Some("machined".into()),
                item: None,
                kind: None,
            },
            Request::NumberLocal {
                next: Some(String::new()),
                class: None,
                item: None,
                kind: Some("eco".into()),
            },
            Request::ChangeRequestRead {
                input: "### Items\n\nA-1\n".into(),
                bare: true,
                within: vec!["../other".into()],
            },
            Request::ChangeRequestWrite {
                parts: vec!["A-1".into()],
                reason: Some("defect".into()),
                priority: None,
                description: None,
            },
            Request::EcoCreate {
                fields: crate::ecos::New {
                    title: Some("T".into()),
                    ..Default::default()
                },
                number: None,
                next: Some(String::new()),
                request: None,
                expected_revision: None,
            },
            Request::EcoCreate {
                fields: Default::default(),
                number: None,
                next: Some(String::new()),
                request: Some(json!({"number": 12, "title": "T", "body": ""})),
                expected_revision: None,
            },
            Request::EcoAffect {
                eco: "ECO-1".into(),
                parts: vec!["A-1".into()],
                uncovered: false,
                against: None,
                dispositions: crate::ecos::Dispositions {
                    stock: Some("scrap".into()),
                    ..Default::default()
                },
                expected_revision: None,
            },
            Request::EcoCheck {
                against: Some("main".into()),
                within: vec![],
            },
            Request::ItemHistory { item: "A-1".into() },
            Request::SelectionSet {
                refs: vec!["item/A-1".into()],
                mode: ryu_session::live::SelectMode::Add,
            },
            Request::ViewSet {
                item: Some("A-1".into()),
                eco: None,
                tab: Some("bom".into()),
                list: Some(crate::view::List {
                    text: Some("bolt".into()),
                    ..Default::default()
                }),
            },
            Request::ViewShow {
                reference: "import/erp".into(),
                participant: Some("p-1".into()),
            },
            Request::HighlightSet {
                refs: vec!["item/A-1".into()],
                style: ryu_session::live::Style::Note,
                label: Some("why".into()),
            },
            Request::RequestCancel {
                token: "t".into(),
                name: Some("agent".into()),
            },
        ];
        for r in reqs {
            assert_eq!(Request::from_rpc(&r.method(), Some(r.params())).unwrap(), r);
        }
        assert_eq!(
            Request::from_rpc("nope", None).unwrap_err().code,
            Code::Usage
        );
        // Flattened fields still refuse a misspelt one.
        let e = Request::from_rpc("item.create", Some(json!({"nmae": "x"}))).unwrap_err();
        assert_eq!(e.code, Code::InvalidDocument);
        assert!(e.message.contains("nmae"), "{}", e.message);
    }

    #[test]
    fn a_ryudfm_version_is_never_ryuplms() {
        let me = VersionInfo::current();
        let ryudfm =
            json!({"ryudfm": me.ryuplm, "commit": me.commit, "target": me.target, "protocol": 1});
        assert!(!me.same_build(&ryudfm));
    }
}
