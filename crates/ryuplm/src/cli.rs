//! The agent CLI: arguments in, one JSON document out on stdout, and a
//! meaningful exit code, as ryucad's, ryueda's and ryudfm's are.
//! `git textconv` and `git merge-driver` are Git's, not an agent's: they
//! write what Git reads.

use clap::{Args, Parser, Subcommand};
use ryuplm::error::{Code, Error, Result};
use ryuplm::proto::{Request, VersionInfo};
use ryuplm::units::Unit;
use ryuplm::{client, daemon, server};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "ryuplm",
    about = "Product lifecycle management: a catalogue of items in Git, for agents",
    disable_version_flag = true
)]
struct Cli {
    /// Run as if started in this folder.
    #[arg(short = 'C', global = true, value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Indent the JSON output.
    #[arg(long, global = true)]
    pretty: bool,
    /// Run in this process instead of through the catalogue's daemon (also
    /// RYUPLM_NO_DAEMON=1).
    #[arg(long, global = true)]
    no_daemon: bool,
    /// Act as the agent participant with this name (also
    /// RYUPLM_PARTICIPANT); `agent` by default.
    #[arg(long = "as", global = true, value_name = "NAME")]
    as_name: Option<String>,
    #[command(subcommand)]
    command: Command,
}

// The revision a write is guarded by. Not a doc comment: clap would make
// it the summary of every command without one (#1166).
#[derive(Args)]
struct Expect {
    /// Refuse with `conflict` unless what the command changes is still at this
    /// revision: the item's or document's (`item show`'s `revision`), else the
    /// catalogue's (`info`'s).
    #[arg(long = "expect", value_name = "REV")]
    expect: Option<String>,
}

/// The catalogue at or above `start` (`ryuplm.json`), or
/// `project_not_found`.
pub fn find_root(start: &Path) -> Result<PathBuf> {
    let start = ryuplm::source::plain(start.canonicalize().map_err(|e| Error::io(start, &e))?);
    start
        .ancestors()
        .find(|d| d.join(ryuplm::catalogue::MANIFEST).is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            Error::new(Code::ProjectNotFound, format!(
                "no ryuplm.json in {} or any folder above it; run `ryuplm init` or pass -C <dir>", start.display()))
            .with("path", &start)
        })
}

#[derive(Subcommand)]
enum Command {
    /// This build's version, commit, target and protocol.
    Version,
    /// Make this folder a catalogue.
    Init {
        /// The length unit of bare numbers in quantity properties: m, cm, mm,
        /// um, in or ft (mm by default).
        #[arg(long, value_parser = unit)]
        unit: Option<Unit>,
    },
    /// The catalogue: its project ID, classes, item count and revision.
    Info,
    /// Items: create, show, list, edit, renumber, delete, and link to their
    /// ryucad or ryueda representations.
    #[command(subcommand)]
    Item(ItemCmd),
    /// Controlled documents (specifications, datasheets, drawing PDFs,
    /// certificates): their records, bytes and items.
    #[command(subcommand)]
    Document(DocumentCmd),
    /// The catalogue's settings: classes (ryuplm.json), numbering schemes,
    /// declared properties and the ledger (ryupdm.json).
    #[command(subcommand)]
    Settings(SettingsCmd),
    /// Every finding: file faults, AML, classes, properties, numbers, releases.
    Check {
        /// Also compare numbers with the catalogues under this folder.
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
        /// Compare with this Git revision: faults say whether they are
        /// new since then, and the report lists what changed. Or
        /// label:<item>/<L>.
        #[arg(long, value_name = "REV")]
        against: Option<String>,
    },
    /// Releases of items and documents. `propose` writes a release record
    /// (releases/<id>/<label>.json) for each item named, or every item in work
    /// or modified with --all; it never takes an item's BOM children, so name
    /// them too. A proposal becomes official when a commit holding it reaches
    /// the release branch (ryupdm.json's release_branch, origin's when there is
    /// one); `sync` then makes its ryupdm/…/<label> tag, and `check` says what
    /// is missing.
    #[command(subcommand)]
    Release(ReleaseCmd),
    /// An item's BOM: its own lines plus its representations' (show),
    /// its own lines edited (add, edit, remove), and what changed (diff).
    #[command(subcommand)]
    Bom(BomCmd),
    /// Items from other systems' files (CSV, XLSX, JSON, JSON Lines, XML),
    /// through a committed mapping (imports/<name>.json) the user or agent
    /// writes, or `import guess --save` proposes.
    ///
    /// A mapping names its `key` column, its `fields` by target (number,
    /// name, description, unit, make_buy, properties.<name>,
    /// aml.<0-9>.manufacturer|mpn|status), and its items' `class`: one
    /// class, or a list of rules such as `[{"when": {"Category": "Screws"},
    /// "class": "fastener"}, {"class": "machined"}]`, where the first rule
    /// whose columns all hold their values (trimmed) wins and a rule with no
    /// "when" always does. `bom` and `numbers` are optional.
    #[command(subcommand)]
    Import(ImportCmd),
    /// The organization's ledger of part numbers (design 936), for a
    /// catalogue whose ledger is on: reserve numbers, reserve by hand, who
    /// holds a number, the live reservations.
    #[command(subcommand)]
    Number(NumberCmd),
    /// Every item whose own lines or representations' lines use ITEM:
    /// here, in other catalogues' checkouts, and in their releases.
    WhereUsed {
        /// The item: its ID or number.
        item: String,
        /// Search the catalogues under this folder (else pdm.dependents).
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
        /// Don't search the pdm.dependents folders.
        #[arg(long)]
        no_dependents: bool,
        /// Working files only: no releases.
        #[arg(long)]
        working: bool,
        /// Ask the hosted service instead: every repository of the
        /// organization the token can read (review.url and its token).
        #[arg(long, conflicts_with_all = ["within", "no_dependents", "working"])]
        org: bool,
    },
    /// The projects this catalogue reaches, without reading them: each
    /// ryucad or ryueda project its links name, each other catalogue its
    /// lines name, and the folder each was found in.
    Reps {
        /// A Git revision of the catalogue, or label:<item>/<L> for an item's release: the working files by default.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
        /// Also look under this folder.
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
    },
    /// The whole catalogue as JSON lines in a file: a header, one line
    /// per item (fields, links, joined BOM lines, state, labels, faults
    /// counted), then the faults that name no item.
    Index {
        /// The file to write.
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        /// A Git revision of the catalogue, or label:<item>/<L> for an item's release: the working files by default.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
        /// Also look for representations under this folder.
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
    },
    /// Items added, removed and changed between two revisions.
    Diff {
        /// HEAD, or a Git revision, or label:<item>/<L>.
        from: Option<String>,
        /// The working files, or as FROM.
        to: Option<String>,
    },
    /// Whether references (item/<id>, item/<id>/line/<line>) still stand
    /// at a revision: here, removed from their item, or gone.
    Resolve {
        /// References: item/<id> or item/<id>/line/<line>.
        #[arg(value_name = "REF", required = true)]
        refs: Vec<String>,
        /// A Git revision of the catalogue, or label:<item>/<L> for an item's release: the working files by default.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
    },
    /// ryuplm in Git: `git install` registers its merge driver, textconv and
    /// hook; `git attributes` gives the .gitattributes lines; Git itself calls
    /// the rest.
    #[command(subcommand)]
    Git(GitCmd),
    /// A merge in progress: what it left unresolved in the catalogue's files.
    #[command(subcommand)]
    Merge(MergeCmd),
    /// The hosted service for this clone's GitHub pull requests: status,
    /// threads, comments, approvals. It needs a GitHub token
    /// (RYUPLM_REVIEW_TOKEN, GH_TOKEN or gh).
    #[command(subcommand)]
    Review(ReviewCmd),
    /// The daemon's activity log, oldest first: every change it made or saw
    /// (empty without a daemon).
    History {
        /// How many entries: the latest N, listed oldest first (50 by default).
        #[arg(long)]
        limit: Option<usize>,
        /// Only entries before this one (an entry's `seq`): the page before the
        /// one shown.
        #[arg(long)]
        before: Option<u64>,
    },
    /// Who is attached to the catalogue's daemon.
    Participants,
    /// Takes back your latest change (or ENTRY, from `history`) through
    /// the daemon: the files it wrote go back as they were. Never an
    /// official release record (undo_released): obsolete the release.
    Undo {
        /// The entry's `seq`, from `history`.
        entry: Option<u64>,
    },
    /// Redo your latest undo, or the entry given (through the daemon).
    Redo {
        /// The entry's `seq`, from `history`.
        entry: Option<u64>,
    },
    /// Wait for the daemon's notifications and print them.
    Watch {
        /// project, participants or activity; all when none.
        #[arg(long = "topic")]
        topics: Vec<String>,
        /// How many notifications to wait for.
        #[arg(long, default_value_t = 1)]
        count: usize,
        /// Seconds to wait.
        #[arg(long, default_value_t = 30)]
        timeout: u64,
    },
    /// The catalogue's daemon: run, status, stop (the CLI starts one itself).
    #[command(subcommand)]
    Daemon(DaemonCmd),
    /// This machine's preferences (preferences.json in the config folder;
    /// RYUPLM_CONFIG_DIR moves it): daemon.poll_ms, pdm.dependents,
    /// review.url.
    #[command(subcommand)]
    Config(ConfigCmd),
}

// What `item create` and `item edit` set. Not a doc comment (see Expect).
#[derive(Args, Default)]
struct FieldArgs {
    /// The item's name.
    #[arg(long)]
    name: Option<String>,
    /// The item's description.
    #[arg(long)]
    description: Option<String>,
    /// A class ryuplm.json declares (`settings edit --class` adds one).
    #[arg(long)]
    class: Option<String>,
    /// each, m, m2, m3, kg or l.
    #[arg(long)]
    unit: Option<String>,
    /// make or buy.
    #[arg(long)]
    make_buy: Option<String>,
    /// A property: NAME=JSON (NAME=null removes it); a value that isn't
    /// JSON is a string, so --property "amount=600 mm" works. `amount` is
    /// ryupdm's: how much of the item's unit one use takes (600 mm, 0.5 kg),
    /// a string, which an item counted in anything but each needs to be
    /// released. NAME=@FILE reads the value from FILE and NAME=- from stdin,
    /// so no shell's quoting matters (Windows PowerShell 5.1 drops inner
    /// quotes); a string that starts with @ is written as JSON.
    #[arg(long = "property", value_name = "NAME=JSON")]
    properties: Vec<String>,
    /// The whole AML, replacing the item's: a JSON array of sources such as
    /// `[{"manufacturer": "Acme", "mpn": "X-1", "status": "active",
    /// "preferred": true}]`. status is active, nrnd, obsolete or unknown;
    /// at most one source is "preferred": true, the others its alternates.
    /// --unset aml clears it. @FILE reads it from FILE and - from stdin.
    #[arg(long)]
    aml: Option<String>,
}

impl FieldArgs {
    fn fields(&self, here: &Path) -> Result<ryuplm::items::Fields> {
        let mut stdin = false;
        let mut props = std::collections::BTreeMap::new();
        for p in &self.properties {
            let (k, v) = p.split_once('=').ok_or_else(|| {
                Error::new(Code::Usage, format!("--property {p:?}: use NAME=JSON"))
            })?;
            let read = v == "-" || v.starts_with('@');
            let v = json_text("--property", v, here, &mut stdin)?;
            // A file's last line ending isn't part of a string value.
            let v = if read {
                v.trim_end_matches(['\r', '\n']).to_owned()
            } else {
                v
            };
            let v = ryuplm::canonical::parse(&v)
                .or_else(|_| Ok::<_, Error>(serde_json::Value::from(v)))?;
            props.insert(k.to_owned(), v);
        }
        let aml = self
            .aml
            .as_deref()
            .map(|a| -> Result<Vec<serde_json::Value>> {
                let a = json_text("--aml", a, here, &mut stdin)?;
                serde_json::from_str(&a)
                    .map_err(|e| Error::new(Code::InvalidJson, format!("--aml: {e}")))
            })
            .transpose()?;
        Ok(ryuplm::items::Fields {
            name: self.name.clone(),
            description: self.description.clone(),
            class: self.class.clone(),
            unit: self.unit.clone(),
            make_buy: self.make_buy.clone(),
            properties: (!props.is_empty()).then_some(props),
            aml,
        })
    }
}

#[derive(Subcommand)]
enum ImportCmd {
    /// Propose a mapping for FILE from its header and first rows.
    Guess {
        /// The source file: CSV, XLSX, JSON, JSON Lines or XML.
        file: PathBuf,
        /// XLSX: the sheet to read (the first by default).
        #[arg(long)]
        sheet: Option<String>,
        /// One character, or `tab`.
        #[arg(long)]
        delimiter: Option<String>,
        /// utf-8, utf-16le, utf-16be, latin1 or windows-1252.
        #[arg(long)]
        encoding: Option<String>,
        /// JSON and XML: where the records are (a JSON Pointer such as
        /// /data/items, or an element path such as /Export/Items/Item),
        /// instead of the proposed one.
        #[arg(long)]
        records: Option<String>,
        /// CSV and XLSX: the row the column names are on (from 1), when
        /// rows above them are a title; guessed when not given. Saved as
        /// the mapping's reader.header_row.
        #[arg(long, value_name = "ROW")]
        header_row: Option<u64>,
        /// Save the proposal as imports/NAME.json.
        #[arg(long, value_name = "NAME")]
        save: Option<String>,
    },
    /// What mapping NAME reads from FILE, row by row; every refusal at its
    /// row and column. Writes nothing.
    Check {
        /// The mapping: imports/<NAME>.json.
        name: String,
        /// The source file the mapping reads.
        file: PathBuf,
        /// The most rows each list in the answer shows (100 by default); counts
        /// are never cut.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Import FILE through mapping NAME: new keys become items, changed
    /// rows are settled field by field, nothing is ever deleted.
    Run {
        /// The mapping: imports/<NAME>.json.
        name: String,
        /// The source file the mapping reads.
        file: PathBuf,
        /// Answer the same report and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Settle conflicts: source or catalogue.
        #[arg(long)]
        prefer: Option<String>,
        /// The most rows each list in the answer shows (100 by default); counts
        /// are never cut.
        #[arg(long)]
        limit: Option<usize>,
        #[command(flatten)]
        expect: Expect,
    },
    /// The mapping files, and how many items each has made.
    List,
}

#[derive(Subcommand)]
enum NumberCmd {
    /// Reserve the next COUNT numbers of SCHEME (or of the one that
    /// applies) without creating items.
    Next {
        /// The numbering scheme (the one that applies when left out).
        scheme: Option<String>,
        /// Take the scheme of this class.
        #[arg(long)]
        class: Option<String>,
        /// How many numbers, 1 to 100,000.
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..=100_000))]
        count: u64,
        /// Days each stays reserved, 1 to 365 (30 by default).
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=365))]
        days: Option<u64>,
    },
    /// Reserve numbers typed by hand to this catalogue, all or none.
    Reserve {
        /// The numbers, as they will be written.
        #[arg(required = true)]
        numbers: Vec<String>,
        /// Days each stays reserved, 1 to 365 (30 by default).
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..=365))]
        days: Option<u64>,
    },
    /// Who holds NUMBER in the organization.
    Who {
        /// The part number.
        number: String,
    },
    /// This catalogue's live reservations, 1,000 a page.
    List {
        /// Only the ones you reserved.
        #[arg(long)]
        mine: bool,
        /// The whole organization's, not just this catalogue's.
        #[arg(long)]
        all: bool,
        /// The page after this number (the last page's `after`).
        #[arg(long)]
        after: Option<String>,
    },
}

#[derive(Subcommand)]
enum BomCmd {
    /// The item's BOM: own lines, then its representations' lines, each
    /// child resolved to an item; --depth follows child items deeper.
    Show {
        /// The item: its ID or number.
        item: String,
        /// A Git revision of the catalogue, or label:<L> for the item's release L: the working files by default.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
        /// Levels of this catalogue's child items to follow (1 by default).
        #[arg(long)]
        depth: Option<usize>,
        /// Also look for representations under this folder.
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
    },
    /// What changed in BOMs between two revisions: HEAD and the working
    /// files by default; every item, or ITEM's.
    Diff {
        /// Only this item's BOM.
        item: Option<String>,
        /// A Git revision, or label:<L> (the item's release L;
        /// label:<item>/<L> without ITEM).
        #[arg(long, value_name = "REV")]
        from: Option<String>,
        /// A Git revision, or label:<L> (the item's release L;
        /// label:<item>/<L> without ITEM).
        #[arg(long, value_name = "REV")]
        to: Option<String>,
        /// Also look for representations under this folder.
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
    },
    /// A new own line: CHILD (an ID, a number, or <catalogue>:<ID>) and
    /// its QUANTITY in the child's unit.
    Add {
        /// The item: its ID or number.
        item: String,
        /// The child: an item's ID or number, or <catalogue project ID>:<item
        /// ID>.
        child: String,
        /// How many, in the line's unit: a positive decimal such as 4 or 0.5.
        quantity: String,
        /// The quantity's unit: each, m, m2, m3, kg or l.
        #[arg(long)]
        unit: Option<String>,
        /// The find number a balloon cites.
        #[arg(long)]
        find: Option<String>,
        /// Reference designators, as written (R1, R2).
        #[arg(long)]
        refdes: Option<String>,
        /// Free text on the line.
        #[arg(long)]
        notes: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change an own line; --unset clears unit, find, refdes or notes.
    Edit {
        /// The item: its ID or number.
        item: String,
        /// The line's ID: `bom show`'s `line`, not its find number.
        line: String,
        /// A new child: an item's ID or number, or <catalogue project ID>:<item
        /// ID>.
        #[arg(long)]
        child: Option<String>,
        /// A new quantity: a positive decimal.
        #[arg(long)]
        quantity: Option<String>,
        /// The quantity's unit: each, m, m2, m3, kg or l.
        #[arg(long)]
        unit: Option<String>,
        /// The find number a balloon cites.
        #[arg(long)]
        find: Option<String>,
        /// Reference designators, as written (R1, R2).
        #[arg(long)]
        refdes: Option<String>,
        /// Free text on the line.
        #[arg(long)]
        notes: Option<String>,
        /// Clear unit, find, refdes or notes (repeat for several).
        #[arg(long)]
        unset: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Take an own line off the item.
    Remove {
        /// The item: its ID or number.
        item: String,
        /// The line's ID: `bom show`'s `line`, not its find number.
        line: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum ItemCmd {
    /// A new item, with a number or the next of a scheme.
    Create {
        /// The item's part number (or --next).
        number: Option<String>,
        /// Take the next number of SCHEME (or of the one that applies): from
        /// the organization's ledger when the catalogue's is on.
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        next: Option<String>,
        #[command(flatten)]
        fields: FieldArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// One item, by ID, number or previous number: its fields, state and
    /// faults.
    Show {
        /// The item: its ID, number or a previous number.
        item: String,
    },
    /// Items, a window at a time: --offset and --limit cut the rows from
    /// the matches, whose number is the answer's `total`.
    List {
        /// Items with this number, current or previous.
        #[arg(long)]
        number: Option<String>,
        /// Items of this class.
        #[arg(long)]
        class: Option<String>,
        /// Found in the number, a previous number, the name or description.
        #[arg(long)]
        text: Option<String>,
        /// in_work, released, modified or obsolete.
        #[arg(long)]
        state: Option<String>,
        /// make or buy.
        #[arg(long)]
        make_buy: Option<String>,
        /// errors or warnings: items with at least one.
        #[arg(long)]
        faults: Option<String>,
        /// id (the default), number, name or class.
        #[arg(long)]
        sort: Option<String>,
        /// Skip this many matches (0 by default).
        #[arg(long)]
        offset: Option<usize>,
        /// Show at most this many (all by default).
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Change an item's fields, properties or AML; --unset clears a field.
    Edit {
        /// The item: its ID or number.
        item: String,
        #[command(flatten)]
        fields: FieldArgs,
        /// Clear name, description, class, unit, make_buy or aml (repeat for
        /// several).
        #[arg(long)]
        unset: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A new number; the old one is kept in previous_numbers.
    Renumber {
        /// The item: its ID or number.
        item: String,
        /// The new number (or --next).
        number: Option<String>,
        /// Take the next number of SCHEME (or of the one that applies).
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        next: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete an item; refused while a BOM line names it.
    Delete {
        /// The item: its ID or number.
        item: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Link the item to its ryucad or ryueda representation (one per
    /// product): PROJECT is a project ID or the project's folder.
    Link {
        /// The item: its ID or number.
        item: String,
        /// ryucad or ryueda.
        product: String,
        /// The representation's project ID, or its folder.
        project: String,
        /// The representation: a ryucad part's ID, or a ryueda design's or
        /// library component's.
        part: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove the item's link of PRODUCT.
    Unlink {
        /// The item: its ID or number.
        item: String,
        /// ryucad or ryueda.
        product: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Args)]
struct DocArgs {
    /// The document's title.
    #[arg(long)]
    title: Option<String>,
    /// specification, datasheet, drawing, certificate, procedure or other.
    #[arg(long = "type")]
    doc_type: Option<String>,
    /// The document's description.
    #[arg(long)]
    description: Option<String>,
}

impl DocArgs {
    fn fields(&self, media_type: Option<String>) -> ryuplm::documents::New {
        ryuplm::documents::New {
            title: self.title.clone(),
            doc_type: self.doc_type.clone(),
            description: self.description.clone(),
            media_type,
        }
    }
}

#[derive(Subcommand)]
enum DocumentCmd {
    /// A new document: FILE's bytes in Git beside its record.
    Add {
        /// The file whose bytes the document holds.
        file: PathBuf,
        /// The document's number (or --next).
        #[arg(long)]
        number: Option<String>,
        /// Take the next number of SCHEME (or of the document scheme there is).
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        next: Option<String>,
        #[command(flatten)]
        fields: DocArgs,
        /// The media type, else the one FILE's extension gives.
        #[arg(long)]
        media_type: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// One document's record, by ID or number.
    Show {
        /// The document: its ID or number.
        document: String,
    },
    /// Documents, by type, number or text.
    List {
        /// Only documents of this type.
        #[arg(long = "type")]
        doc_type: Option<String>,
        /// Only documents with this number.
        #[arg(long)]
        number: Option<String>,
        /// Number, title or description containing TEXT (any case).
        #[arg(long)]
        text: Option<String>,
        /// Show at most this many.
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Change the title, type or description; --unset description clears it.
    Edit {
        /// The document: its ID or number.
        document: String,
        #[command(flatten)]
        fields: DocArgs,
        /// Clear description.
        #[arg(long)]
        unset: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A new number for the document.
    Renumber {
        /// The document: its ID or number.
        document: String,
        /// The new number (or --next).
        number: Option<String>,
        /// Take the next number of SCHEME (or of the document scheme there is).
        #[arg(long, num_args = 0..=1, default_missing_value = "")]
        next: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// New bytes for the document, from FILE.
    Replace {
        /// The document: its ID or number.
        document: String,
        /// The file of the new bytes.
        file: PathBuf,
        /// The media type, else the one FILE's extension gives.
        #[arg(long)]
        media_type: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove a document with no releases; --detach takes it off its items too.
    Remove {
        /// The document: its ID or number.
        document: String,
        /// Take it off the items that name it too.
        #[arg(long)]
        detach: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Write the document's bytes to --out, checked against its record.
    Get {
        /// The document: its ID or number.
        document: String,
        /// A Git revision, or label:<L> for an official release.
        #[arg(long, value_name = "REV")]
        rev: Option<String>,
        /// The file to write.
        #[arg(long)]
        out: PathBuf,
    },
    /// Name DOCUMENT (this catalogue's, or <project>:<id>) on each ITEM.
    Attach {
        /// The document: this catalogue's ID or number, or <project>:<id>.
        document: String,
        /// The items: IDs or numbers.
        #[arg(required = true)]
        items: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Take DOCUMENT off each ITEM.
    Detach {
        /// The document: this catalogue's ID or number, or <project>:<id>.
        document: String,
        /// The items: IDs or numbers.
        #[arg(required = true)]
        items: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Every item naming DOCUMENT: here, in other catalogues' checkouts,
    /// and in their releases.
    WhereUsed {
        /// The document: its ID or number.
        document: String,
        /// Also search the catalogues under this folder (else pdm.dependents).
        #[arg(long = "in", value_name = "DIR")]
        within: Vec<String>,
        /// Don't search the pdm.dependents folders.
        #[arg(long)]
        no_dependents: bool,
        /// Working files only: no releases.
        #[arg(long)]
        working: bool,
    },
}

// Parsed once per run: the size of a variant doesn't matter.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum SettingsCmd {
    /// The classes, numbering schemes, declared properties and ledger setting.
    Show,
    /// Set or remove one class, numbering scheme or declared property.
    Edit {
        /// A class to add or change (with --class-properties), or to --remove.
        #[arg(long)]
        class: Option<String>,
        /// With --class: the declared properties its items may take,
        /// comma-separated (left out: every one).
        #[arg(long, value_delimiter = ',')]
        class_properties: Option<Vec<String>>,
        /// A numbering scheme to add or change (with --pattern,
        /// --next-template, --scheme-class, --scheme-kind), or to --remove.
        #[arg(long)]
        scheme: Option<String>,
        /// With --scheme: a regular expression the whole number must match,
        /// such as MECH-\d{5} (a regex, not a glob: LAMP-M-* means LAMP- then
        /// any number of M then -).
        #[arg(long)]
        pattern: Option<String>,
        /// With --scheme: the class whose items it numbers (every item's when
        /// left out).
        #[arg(long)]
        scheme_class: Option<String>,
        /// With --scheme: what it numbers, item (the default) or document.
        #[arg(long)]
        scheme_kind: Option<String>,
        /// With --scheme: the number `item create --next` makes: literal text
        /// with one {seq:N}, the next sequence zero-padded to N digits (1 to
        /// 12), such as MECH-{seq:5}.
        #[arg(long)]
        next_template: Option<String>,
        /// A property to declare (with --declaration) or to --remove; ryupdm's
        /// core properties (number, name, description, material, uom, make_buy,
        /// amount) are already there and can't be.
        #[arg(long)]
        property: Option<String>,
        /// The property's declaration, as JSON: {"type": "string"}, or text,
        /// integer, number, boolean, {"type": "enum", "values": [...]},
        /// {"type": "quantity", "dim": "length"}, with "required": true to
        /// need it for a release. @FILE reads it from FILE and - from stdin.
        #[arg(long)]
        declaration: Option<String>,
        /// Remove the --class, --scheme or --property named.
        #[arg(long)]
        remove: bool,
        /// The organization's ledger hands out and holds this catalogue's
        /// numbers: on or off.
        #[arg(long, value_parser = on_off)]
        ledger: Option<bool>,
        /// The branch whose history makes release records official
        /// (main by default; init takes the branch checked out).
        #[arg(long, value_name = "BRANCH")]
        release_branch: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// Propose releases: a release record at the next label for each item
    /// or document named (or --all) that is ready; commit it to the release
    /// branch to make it official.
    Propose {
        /// Items or documents: IDs or numbers. An item's BOM children aren't
        /// taken with it: name them too, or use --all.
        items: Vec<String>,
        /// Every item and document in work or modified.
        #[arg(long)]
        all: bool,
        /// Answer the labels and the problems that would refuse them; write
        /// nothing.
        #[arg(long)]
        dry_run: bool,
        /// A note kept in the record.
        #[arg(long)]
        note: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Make an item's latest official release obsolete (a record beside
    /// it).
    Obsolete {
        /// The item: its ID or number.
        item: String,
        /// The release to make obsolete: the item's latest official label.
        label: String,
        /// A note kept in the record.
        #[arg(long)]
        note: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Release records with their states: every item's and document's, or
    /// ITEM's.
    List {
        /// Only this item's or document's.
        item: Option<String>,
    },
    /// Release findings: records that don't read, proposals gone stale,
    /// official releases changed, tags missing or moved (`sync` makes them).
    Check,
    /// Make or move the ryupdm/…/<label> tag of every official release (local
    /// tags; nothing is pushed).
    Sync,
}

#[derive(Subcommand)]
enum GitCmd {
    /// Register ryuplm's merge driver, textconv and hook with Git.
    Install {
        /// Register in your global Git config, not this repository's.
        #[arg(long)]
        global: bool,
    },
    /// The .gitattributes lines ryuplm's drivers need, relative to a
    /// catalogue's folder: for a tool that sets up a clone itself (the
    /// hosted service).
    Attributes,
    /// Git's textconv: a file's lines (stdout, not JSON).
    Textconv {
        /// The file Git hands over.
        path: PathBuf,
    },
    /// Git's merge driver: %O %A %B %P.
    MergeDriver {
        /// %O: the common ancestor's version.
        base: PathBuf,
        /// %A: ours, written over with the result.
        ours: PathBuf,
        /// %B: theirs.
        theirs: PathBuf,
        /// %P: the file's path in the repository.
        path: Option<String>,
    },
}

#[derive(Subcommand)]
enum ReviewCmd {
    /// The pull request's checks and threads (the branch's own pull
    /// request unless named).
    Status {
        /// The pull request's number (the branch's own when left out).
        pr: Option<u64>,
    },
    /// Its comment threads; --open for those not resolved.
    Threads {
        /// The pull request's number (the branch's own when left out).
        pr: Option<u64>,
        /// Only threads not resolved.
        #[arg(long)]
        open: bool,
    },
    /// Start a thread pinned to a reference (item/<id>, or
    /// item/<id>/line/<line>).
    Comment {
        /// item/<id> or item/<id>/line/<line>.
        #[arg(value_name = "REF")]
        reference: String,
        /// The comment.
        text: String,
        /// The pull request's number (the branch's own when left out).
        #[arg(long)]
        pr: Option<u64>,
        /// The commit the reference was read at (the pull request's head
        /// by default).
        #[arg(long)]
        commit: Option<String>,
    },
    /// Reply in a thread.
    Reply {
        /// The thread's ID, from `review threads`.
        thread: String,
        /// The reply.
        text: String,
    },
    /// Resolve a thread.
    Resolve {
        /// The thread's ID, from `review threads`.
        thread: String,
    },
    /// Reopen a thread.
    Reopen {
        /// The thread's ID, from `review threads`.
        thread: String,
    },
    /// Merge the base into the pull request's head with ryuplm's driver
    /// (Merge in), when GitHub's line merge conflicts and ryuplm's doesn't.
    Update {
        /// The pull request's number (the branch's own when left out).
        pr: Option<u64>,
    },
    /// What the release records the pull request proposes still need,
    /// and what blocks them.
    Approvals {
        /// The pull request's number (the branch's own when left out).
        pr: Option<u64>,
    },
}

#[derive(Subcommand)]
enum MergeCmd {
    /// What a merge in progress left unresolved; `--hook` for Git's hook.
    Status {
        /// As Git's hook: exit 1 and say what to settle on stderr, instead of
        /// JSON.
        #[arg(long)]
        hook: bool,
    },
}

#[derive(Subcommand)]
enum DaemonCmd {
    /// Serve the catalogue (the CLI starts this itself).
    Run {
        /// Seconds idle before it exits.
        #[arg(long)]
        idle_timeout: Option<u64>,
    },
    /// Whether the catalogue's daemon runs, and what it serves.
    Status,
    /// Stop the catalogue's daemon.
    Stop {
        /// Every ryuplm daemon of this user.
        #[arg(long)]
        all: bool,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// A preference's value, or every one's.
    Get {
        /// The preference: daemon.poll_ms, pdm.dependents or review.url.
        key: Option<String>,
    },
    /// Set a preference; set to its default, it is removed. A daemon reads
    /// daemon.poll_ms when it starts.
    Set {
        /// The preference: daemon.poll_ms, pdm.dependents or review.url.
        key: String,
        /// JSON, or else a string: 250, '["../boards"]',
        /// https://review.example.com. pdm.dependents' folders are made
        /// absolute from here. @FILE reads it from FILE and - from stdin.
        value: String,
    },
}

/// Folders an agent named, absolute: the daemon runs elsewhere.
fn absolute(here: &Path, dirs: &[String]) -> Vec<String> {
    dirs.iter()
        .map(|d| {
            let p = here.join(d);
            p.canonicalize().unwrap_or(p).display().to_string()
        })
        .collect()
}

/// `file` from `here`, absolute, so a daemon reads the same file.
fn abs_file(here: &Path, file: &Path) -> String {
    let p = here.join(file);
    p.canonicalize().unwrap_or(p).display().to_string()
}

/// A JSON-valued flag's text (#1193): `@FILE` reads FILE, from where the
/// CLI runs; `-` reads stdin, for one flag a command; anything else is the
/// text itself. A file or stdin is decoded as the import reader decodes
/// text: a byte order mark's encoding (UTF-16 as Windows PowerShell 5.1's
/// `>` writes it), else UTF-8, else Windows-1252.
fn json_text(flag: &str, given: &str, here: &Path, stdin: &mut bool) -> Result<String> {
    let bytes = if given == "-" {
        if std::mem::replace(stdin, true) {
            return Err(Error::new(
                Code::Usage,
                format!("{flag} -: only one flag of a command can read stdin"),
            ));
        }
        let mut b = Vec::new();
        std::io::Read::read_to_end(&mut std::io::stdin().lock(), &mut b)
            .map_err(|e| Error::io(Path::new("-"), &e))?;
        b
    } else if let Some(file) = given.strip_prefix('@') {
        let p = here.join(file);
        std::fs::read(&p).map_err(|e| Error::io(&p, &e))?
    } else {
        return Ok(given.to_owned());
    };
    use ryuplm::import::text;
    text::decode(&bytes, text::sniff(&bytes))
        .map_err(|r| Error::new(Code::InvalidJson, format!("{flag} {given}: {}", r.message)))
}

fn on_off(s: &str) -> core::result::Result<bool, String> {
    match s {
        "on" | "true" => Ok(true),
        "off" | "false" => Ok(false),
        _ => Err(format!("{s:?}: on or off")),
    }
}

fn unit(s: &str) -> core::result::Result<Unit, String> {
    Unit::parse(s).ok_or_else(|| format!("unknown unit {s:?}: m, cm, mm, um, in or ft"))
}

fn request(cmd: &Command, here: &Path) -> Result<Option<(PathBuf, Request)>> {
    let root = || find_root(here);
    let exp = |e: &Expect| e.expect.clone();
    Ok(Some(match cmd {
        Command::Info => (root()?, Request::ProjectInfo {}),
        Command::Import(ImportCmd::Guess {
            file,
            sheet,
            delimiter,
            encoding,
            records,
            header_row,
            save,
        }) => (
            root()?,
            Request::ImportGuess {
                file: abs_file(here, file),
                sheet: sheet.clone(),
                delimiter: delimiter.clone(),
                encoding: encoding.clone(),
                records: records.clone(),
                header_row: *header_row,
                save: save.clone(),
            },
        ),
        Command::Import(ImportCmd::Check { name, file, limit }) => (
            root()?,
            Request::ImportCheck {
                name: name.clone(),
                file: abs_file(here, file),
                limit: *limit,
            },
        ),
        Command::Import(ImportCmd::Run {
            name,
            file,
            dry_run,
            prefer,
            limit,
            expect,
        }) => (
            root()?,
            Request::ImportRun {
                name: name.clone(),
                file: abs_file(here, file),
                dry_run: *dry_run,
                prefer: prefer.clone(),
                limit: *limit,
                numbers: Default::default(),
                expected_revision: exp(expect),
            },
        ),
        Command::Import(ImportCmd::List) => (root()?, Request::ImportList {}),
        Command::Document(DocumentCmd::Add {
            file,
            number,
            next,
            fields,
            media_type,
            expect,
        }) => (
            root()?,
            Request::DocumentAdd {
                file: abs_file(here, file),
                number: number.clone(),
                next: next.clone(),
                fields: fields.fields(media_type.clone()),
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::Show { document }) => (
            root()?,
            Request::DocumentShow {
                document: document.clone(),
            },
        ),
        Command::Document(DocumentCmd::List {
            doc_type,
            number,
            text,
            limit,
        }) => (
            root()?,
            Request::DocumentList {
                doc_type: doc_type.clone(),
                number: number.clone(),
                text: text.clone(),
                limit: *limit,
            },
        ),
        Command::Document(DocumentCmd::Edit {
            document,
            fields,
            unset,
            expect,
        }) => (
            root()?,
            Request::DocumentEdit {
                document: document.clone(),
                fields: fields.fields(None),
                unset: unset.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::Renumber {
            document,
            number,
            next,
            expect,
        }) => (
            root()?,
            Request::DocumentRenumber {
                document: document.clone(),
                number: number.clone(),
                next: next.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::Replace {
            document,
            file,
            media_type,
            expect,
        }) => (
            root()?,
            Request::DocumentReplace {
                document: document.clone(),
                file: abs_file(here, file),
                media_type: media_type.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::Remove {
            document,
            detach,
            expect,
        }) => (
            root()?,
            Request::DocumentRemove {
                document: document.clone(),
                detach: *detach,
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::Get { document, rev, out }) => (
            root()?,
            Request::DocumentGet {
                document: document.clone(),
                rev: rev.clone(),
                out: abs_file(here, out),
            },
        ),
        Command::Document(DocumentCmd::Attach {
            document,
            items,
            expect,
        }) => (
            root()?,
            Request::DocumentAttach {
                document: document.clone(),
                items: items.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::Detach {
            document,
            items,
            expect,
        }) => (
            root()?,
            Request::DocumentDetach {
                document: document.clone(),
                items: items.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Document(DocumentCmd::WhereUsed {
            document,
            within,
            no_dependents,
            working,
        }) => (
            root()?,
            Request::DocumentWhereUsed {
                document: document.clone(),
                within: absolute(here, within),
                no_dependents: *no_dependents,
                working: *working,
            },
        ),
        Command::Item(ItemCmd::Create {
            number,
            next,
            fields,
            expect,
        }) => (
            root()?,
            Request::ItemCreate {
                fields: fields.fields(here)?,
                number: number.clone(),
                next: next.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Item(ItemCmd::Show { item }) => {
            (root()?, Request::ItemShow { item: item.clone() })
        }
        Command::Item(ItemCmd::List {
            number,
            class,
            text,
            state,
            make_buy,
            faults,
            sort,
            offset,
            limit,
        }) => (
            root()?,
            Request::ItemList {
                number: number.clone(),
                class: class.clone(),
                text: text.clone(),
                state: state.clone(),
                make_buy: make_buy.clone(),
                faults: faults.clone(),
                sort: sort.clone(),
                offset: *offset,
                limit: *limit,
            },
        ),
        Command::Item(ItemCmd::Edit {
            item,
            fields,
            unset,
            expect,
        }) => (
            root()?,
            Request::ItemEdit {
                item: item.clone(),
                fields: fields.fields(here)?,
                unset: unset.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Item(ItemCmd::Renumber {
            item,
            number,
            next,
            expect,
        }) => (
            root()?,
            Request::ItemRenumber {
                item: item.clone(),
                number: number.clone(),
                next: next.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Item(ItemCmd::Delete { item, expect }) => (
            root()?,
            Request::ItemDelete {
                item: item.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Item(ItemCmd::Link {
            item,
            product,
            project,
            part,
            expect,
        }) => (
            root()?,
            Request::ItemLink {
                item: item.clone(),
                product: product.clone(),
                // A folder is sent absolute: the daemon runs elsewhere.
                project: match here.join(project) {
                    d if d.is_dir() => d.canonicalize().unwrap_or(d).display().to_string(),
                    _ => project.clone(),
                },
                part: part.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Item(ItemCmd::Unlink {
            item,
            product,
            expect,
        }) => (
            root()?,
            Request::ItemUnlink {
                item: item.clone(),
                product: product.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::WhereUsed {
            item,
            within,
            no_dependents,
            working,
            org: false,
        } => (
            root()?,
            Request::BomWhereUsed {
                item: item.clone(),
                within: absolute(here, within),
                no_dependents: *no_dependents,
                working: *working,
            },
        ),
        Command::Reps { rev, within } => (
            root()?,
            Request::RepsList {
                rev: rev.clone(),
                within: absolute(here, within),
            },
        ),
        Command::Index { out, rev, within } => (
            root()?,
            Request::Index {
                out: abs_file(here, out),
                rev: rev.clone(),
                within: absolute(here, within),
            },
        ),
        Command::Bom(BomCmd::Show {
            item,
            rev,
            depth,
            within,
        }) => (
            root()?,
            Request::BomGet {
                item: item.clone(),
                rev: rev.clone(),
                depth: *depth,
                within: absolute(here, within),
            },
        ),
        Command::Bom(BomCmd::Diff {
            item,
            from,
            to,
            within,
        }) => (
            root()?,
            Request::BomDiff {
                item: item.clone(),
                from: from.clone(),
                to: to.clone(),
                within: absolute(here, within),
            },
        ),
        Command::Bom(BomCmd::Add {
            item,
            child,
            quantity,
            unit,
            find,
            refdes,
            notes,
            expect,
        }) => (
            root()?,
            Request::BomAdd {
                item: item.clone(),
                fields: ryuplm::bom::LineFields {
                    child: Some(child.clone()),
                    quantity: Some(quantity.clone()),
                    unit: unit.clone(),
                    find: find.clone(),
                    refdes: refdes.clone(),
                    notes: notes.clone(),
                },
                expected_revision: exp(expect),
            },
        ),
        Command::Bom(BomCmd::Edit {
            item,
            line,
            child,
            quantity,
            unit,
            find,
            refdes,
            notes,
            unset,
            expect,
        }) => (
            root()?,
            Request::BomEdit {
                item: item.clone(),
                line: line.clone(),
                fields: ryuplm::bom::LineFields {
                    child: child.clone(),
                    quantity: quantity.clone(),
                    unit: unit.clone(),
                    find: find.clone(),
                    refdes: refdes.clone(),
                    notes: notes.clone(),
                },
                unset: unset.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Bom(BomCmd::Remove { item, line, expect }) => (
            root()?,
            Request::BomRemove {
                item: item.clone(),
                line: line.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Settings(SettingsCmd::Show) => (root()?, Request::SettingsShow {}),
        Command::Settings(SettingsCmd::Edit {
            class,
            class_properties,
            scheme,
            pattern,
            scheme_class,
            scheme_kind,
            next_template,
            property,
            declaration,
            remove,
            ledger,
            release_branch,
            expect,
        }) => {
            let mut stdin = false;
            let declaration = declaration
                .as_deref()
                .map(|d| -> Result<Value> {
                    ryuplm::canonical::parse(&json_text("--declaration", d, here, &mut stdin)?)
                })
                .transpose()?;
            (
                root()?,
                Request::SettingsEdit {
                    change: ryuplm::settings::Change {
                        class: class.clone(),
                        class_properties: class_properties.clone(),
                        scheme: scheme.clone(),
                        pattern: pattern.clone(),
                        scheme_class: scheme_class.clone(),
                        scheme_kind: scheme_kind.clone(),
                        next_template: next_template.clone(),
                        property: property.clone(),
                        declaration,
                        remove: *remove,
                        ledger: *ledger,
                        release_branch: release_branch.clone(),
                    },
                    expected_revision: exp(expect),
                },
            )
        }
        Command::Check { within, against } => (
            root()?,
            Request::Check {
                within: absolute(here, within),
                against: against.clone(),
            },
        ),
        Command::Release(ReleaseCmd::Propose {
            items,
            all,
            dry_run,
            note,
            expect,
        }) => (
            root()?,
            Request::ReleasePropose {
                items: items.clone(),
                all: *all,
                dry_run: *dry_run,
                note: note.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Release(ReleaseCmd::Obsolete {
            item,
            label,
            note,
            expect,
        }) => (
            root()?,
            Request::ReleaseObsolete {
                item: item.clone(),
                label: label.clone(),
                note: note.clone(),
                expected_revision: exp(expect),
            },
        ),
        Command::Release(ReleaseCmd::List { item }) => {
            (root()?, Request::ReleaseList { item: item.clone() })
        }
        Command::Release(ReleaseCmd::Check) => (root()?, Request::ReleaseCheck {}),
        Command::Release(ReleaseCmd::Sync) => (root()?, Request::ReleaseSync {}),
        Command::Diff { from, to } => (
            root()?,
            Request::Diff {
                from: from.clone(),
                to: to.clone(),
            },
        ),
        Command::Resolve { refs, rev } => (
            root()?,
            Request::Resolve {
                refs: refs.clone(),
                rev: rev.clone(),
            },
        ),
        Command::History { limit, before } => (
            root()?,
            Request::ActivityLog {
                limit: *limit,
                before: *before,
            },
        ),
        Command::Participants => (root()?, Request::ParticipantList {}),
        Command::Undo { entry } => (root()?, Request::Undo { entry: *entry }),
        Command::Redo { entry } => (root()?, Request::Redo { entry: *entry }),
        // Version, Init, Watch, Daemon, Config, Git, Merge, Review, Number
        // and where-used --org are not requests.
        Command::Version
        | Command::Init { .. }
        | Command::Watch { .. }
        | Command::Daemon(_)
        | Command::Config(_)
        | Command::Git(_)
        | Command::Merge(_)
        | Command::Review(_)
        | Command::Number(_)
        | Command::WhereUsed { org: true, .. } => return Ok(None),
    }))
}

fn no_daemon(cli: &Cli) -> bool {
    cli.no_daemon || std::env::var("RYUPLM_NO_DAEMON").is_ok_and(|v| v == "1")
}

/// The agent participant to act as.
fn participant(cli: &Cli) -> Option<String> {
    cli.as_name
        .clone()
        .or_else(|| std::env::var("RYUPLM_PARTICIPANT").ok())
}

/// Sends `req` to the catalogue's daemon, or answers it in process when
/// none can be reached (or with --no-daemon), as every request goes.
fn send(cli: &Cli, root: &Path, req: Request, warnings: &mut Vec<String>) -> Result<Value> {
    if !no_daemon(cli) {
        match client::request(root, &req, participant(cli).as_deref()) {
            Ok(answer) => return answer.map(|a| a.result),
            // Never delivered, so running it here is safe.
            Err(e) => warnings.push(format!("{}; ran in process", e.message)),
        }
    }
    let me = participant(cli);
    server::handle_safely(&mut None, None, me.as_deref(), root, req).map(|a| a.result)
}

/// Runs the command, collecting warnings for the output.
fn run(cli: &Cli, warnings: &mut Vec<String>) -> Result<Value> {
    let here = match &cli.dir {
        Some(d) => d.clone(),
        None => std::env::current_dir().map_err(|e| Error::io(Path::new("."), &e))?,
    };
    match &cli.command {
        Command::Version => Ok(json!(VersionInfo::current())),
        Command::Init { unit } => {
            let root =
                ryuplm::source::plain(here.canonicalize().map_err(|e| Error::io(&here, &e))?);
            server::init(&root, *unit)
        }
        Command::Daemon(DaemonCmd::Run { idle_timeout }) => {
            let idle = idle_timeout.map_or(daemon::DEFAULT_IDLE, Duration::from_secs);
            daemon::run(&find_root(&here)?, idle).map(|()| Value::Null)
        }
        Command::Daemon(DaemonCmd::Status) => client::status(&find_root(&here)?),
        Command::Daemon(DaemonCmd::Stop { all: true }) => client::stop_all(),
        Command::Daemon(DaemonCmd::Stop { all: false }) => client::stop(&find_root(&here)?),
        Command::Git(GitCmd::Install { global }) => ryuplm::drivers::install(&here, !global),
        Command::Git(GitCmd::Attributes) => Ok(json!({
            "schema": ryuplm::OUTPUT_SCHEMA,
            "lines": ryuplm::drivers::LINES,
        })),
        // This machine's preferences file, under its lock: never through a
        // daemon or the log, and no catalogue needed.
        Command::Config(ConfigCmd::Get { key }) => ryuplm::preferences::get(key.as_deref()),
        Command::Config(ConfigCmd::Set { key, value }) => {
            let value = json_text("value", value, &here, &mut false)?;
            let mut v: Value =
                serde_json::from_str(&value).unwrap_or_else(|_| Value::String(value.clone()));
            // Folders the daemon reads, absolute: it runs elsewhere.
            if key == "pdm.dependents"
                && let Some(dirs) = v.as_array().and_then(|a| {
                    a.iter()
                        .map(|d| d.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                })
            {
                v = json!(absolute(&here, &dirs));
            }
            ryuplm::preferences::set(key, v)
        }
        Command::Git(GitCmd::Textconv { .. } | GitCmd::MergeDriver { .. })
        | Command::Merge(MergeCmd::Status { hook: true }) => unreachable!("answered in main"),
        Command::Merge(MergeCmd::Status { hook: false }) => {
            let roots = ryu_git::merging_projects::<ryuplm::Plm>(&here)?;
            Ok(json!({"schema": ryuplm::OUTPUT_SCHEMA, "merging": roots
                .iter()
                .map(|r| json!({"root": r, "unresolved": ryuplm::merge::unresolved(r)}))
                .collect::<Vec<_>>()}))
        }
        Command::Watch {
            topics,
            count,
            timeout,
        } => {
            let root = find_root(&here)?;
            if no_daemon(cli) {
                return Err(ryu_session::live::no_live_session("subscribe"));
            }
            client::watch(
                &root,
                participant(cli).as_deref(),
                topics,
                *count,
                Duration::from_secs(*timeout),
            )
        }
        Command::WhereUsed {
            item, org: true, ..
        } => ryuplm::review::where_used_org(&find_root(&here)?, item),
        Command::Review(cmd) => {
            use ryu_review::Action;
            let action = match cmd {
                ReviewCmd::Status { pr } => Action::Status { pr: *pr },
                ReviewCmd::Threads { pr, open } => Action::Threads {
                    pr: *pr,
                    open: *open,
                },
                ReviewCmd::Comment {
                    reference,
                    text,
                    pr,
                    commit,
                } => Action::Comment {
                    reference: reference.clone(),
                    text: text.clone(),
                    pr: *pr,
                    commit: commit.clone(),
                },
                ReviewCmd::Reply { thread, text } => Action::Reply {
                    thread: thread.clone(),
                    text: text.clone(),
                },
                ReviewCmd::Resolve { thread } => Action::Resolve {
                    thread: thread.clone(),
                },
                ReviewCmd::Reopen { thread } => Action::Reopen {
                    thread: thread.clone(),
                },
                ReviewCmd::Update { pr } => Action::Update { pr: *pr },
                ReviewCmd::Approvals { pr } => Action::Approvals { pr: *pr },
            };
            ryuplm::review::run(&here, action)
        }
        Command::Number(cmd) => {
            let root = find_root(&here)?;
            let ask = match cmd {
                NumberCmd::Next {
                    scheme,
                    class,
                    count,
                    days,
                } => ryuplm::ledger::Ask::Next {
                    scheme: scheme.clone(),
                    class: class.clone(),
                    count: *count,
                    days: *days,
                },
                NumberCmd::Reserve { numbers, days } => ryuplm::ledger::Ask::Reserve {
                    numbers: numbers.clone(),
                    days: *days,
                },
                NumberCmd::Who { number } => ryuplm::ledger::Ask::Who {
                    number: number.clone(),
                },
                NumberCmd::List { mine, all, after } => ryuplm::ledger::Ask::List {
                    mine: *mine,
                    all: *all,
                    after: after.clone(),
                },
            };
            let mut sent = Vec::new();
            let out = {
                let mut send_one = |r: Request| send(cli, &root, r, &mut sent);
                let open = || ryuplm::ledger::Ledger::open(&root);
                ryuplm::ledger::number(&mut send_one, &open, ask)
            };
            warnings.extend(sent);
            out
        }
        cmd => {
            let Some((root, req)) = request(cmd, &here)? else {
                return Err(Error::new(Code::Internal, "a command that is no request"));
            };
            // The ledger is asked here, in the CLI's process, never by
            // the daemon (design 936); what the daemon gets is an
            // ordinary request carrying the numbers.
            let mut sent = Vec::new();
            let out = {
                let mut send_one = |r: Request| send(cli, &root, r, &mut sent);
                let open = || ryuplm::ledger::Ledger::open(&root);
                match &req {
                    Request::ItemCreate { .. } | Request::ItemRenumber { .. } => {
                        ryuplm::ledger::numbered(&mut send_one, &open, req, warnings)
                    }
                    Request::ImportRun { .. } => {
                        ryuplm::ledger::import_run(&mut send_one, &open, req, warnings)
                    }
                    _ => send_one(req),
                }
            };
            sent.dedup();
            warnings.extend(sent);
            out
        }
    }
}

/// Whether the arguments ask only for the version the way most tools take
/// it (`--version`, `-V`), beside `--pretty`: answered as `ryuplm version`.
fn version_flag(args: &[String]) -> bool {
    let (flags, rest): (Vec<&String>, Vec<&String>) = args
        .iter()
        .skip(1)
        .partition(|a| *a == "--version" || *a == "-V");
    !flags.is_empty() && rest.iter().all(|a| *a == "--pretty")
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if version_flag(&args) {
        let pretty = args.iter().any(|a| a == "--pretty");
        return finish(Ok(json!(VersionInfo::current())), Vec::new(), pretty);
    }
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(e) => {
            use clap::error::ErrorKind;
            // `ryuplm` alone, like --help, is a person asking: but a command
            // missing its subcommand is a usage error, in JSON, like any
            // other.
            let bare = args.len() <= 1;
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion)
                || (e.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand && bare)
            {
                let _ = e.print();
                return ExitCode::SUCCESS;
            }
            let err = Error::new(Code::Usage, e.render().to_string().trim().to_owned());
            return finish(Err(err), Vec::new(), args.iter().any(|a| a == "--pretty"));
        }
    };
    // Git reads a textconv's output as the file's text, not JSON.
    if let Command::Git(GitCmd::Textconv { path }) = &cli.command {
        return match std::fs::read(path) {
            Ok(bytes) => {
                use std::io::Write;
                let text = ryuplm::textconv::textconv(&bytes);
                match std::io::stdout().lock().write_all(&text) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(_) => ExitCode::from(Code::Io.exit_code()),
                }
            }
            Err(e) => finish(Err(Error::io(path, &e)), Vec::new(), cli.pretty),
        };
    }
    // Git calls the merge driver: its answer is the file and the exit code.
    if let Command::Git(GitCmd::MergeDriver {
        base,
        ours,
        theirs,
        path,
    }) = &cli.command
    {
        return merge_driver(base, ours, theirs, path.as_deref());
    }
    // Git's hooks read the exit code; people read what it prints.
    if let Command::Merge(MergeCmd::Status { hook: true }) = &cli.command {
        let here = match &cli.dir {
            Some(d) => d.clone(),
            None => std::env::current_dir().unwrap_or_default(),
        };
        return hook_check(&here);
    }
    let mut warnings = Vec::new();
    let outcome = run(&cli, &mut warnings);
    finish(outcome, warnings, cli.pretty)
}

/// `ryuplm git merge-driver`: merges, writes over `ours`, and exits 0 when
/// nothing is left to resolve, 1 when conflicts are (in the file's record,
/// or as Git's markers when it fell back to merging lines), 4 when a file
/// can't be read or written. Failures go to stderr: Git shows them.
fn merge_driver(base: &Path, ours: &Path, theirs: &Path, path: Option<&str>) -> ExitCode {
    let read = |p: &Path| std::fs::read(p).map_err(|e| Error::io(p, &e));
    let merged = (|| -> Result<ryuplm::merge::Outcome> {
        let (out, outcome) = ryuplm::merge::bytes(&read(base)?, &read(ours)?, &read(theirs)?);
        std::fs::write(ours, out).map_err(|e| Error::io(ours, &e))?;
        Ok(outcome)
    })();
    match merged {
        Ok(ryuplm::merge::Outcome::Clean) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(e) => {
            eprintln!(
                "ryuplm: merging {}: {}",
                path.unwrap_or(&ours.to_string_lossy()),
                e.message
            );
            ExitCode::from(Code::Io.exit_code())
        }
    }
}

/// `ryuplm merge status --hook`: the commit guard, then every catalogue a
/// merge in progress concerns checked for files the merge left
/// unresolved. Exits 0 when nothing is, 1 otherwise, saying what to
/// settle on stderr.
fn hook_check(here: &Path) -> ExitCode {
    let catalogues = match ryu_git::merging_projects::<ryuplm::Plm>(here) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ryuplm: checking the merge: {}", e.message);
            return ExitCode::from(1);
        }
    };
    let mut failed = false;
    // The commit guard (design 629): a commit that would leave a proposal
    // stale or change an official record, merge or not.
    match ryupdm::release::guard_for::<ryuplm::Plm>(here) {
        Ok(found) => {
            for (root, list) in found {
                failed = true;
                eprintln!(
                    "ryuplm: this commit would leave {} release problem(s) in {}:",
                    list.len(),
                    root.display()
                );
                for f in &list {
                    eprintln!("  {}: {}", f.code, f.message);
                }
            }
        }
        Err(e) => {
            failed = true;
            eprintln!("ryuplm: checking the release records staged: {}", e.message);
        }
    }
    for root in catalogues {
        let left = ryuplm::merge::unresolved(&root);
        if !left.is_empty() {
            failed = true;
            eprintln!(
                "ryuplm: the merge leaves {} file(s) unresolved in {}:",
                left.len(),
                root.display()
            );
            for p in &left {
                eprintln!("  {p}");
            }
        }
    }
    if failed {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

fn finish(outcome: Result<Value>, warnings: Vec<String>, pretty: bool) -> ExitCode {
    let (doc, code) = match outcome {
        Ok(result) => (
            json!({"ok": true, "result": result, "warnings": warnings}),
            0,
        ),
        Err(e) => {
            let code = e.code.exit_code();
            (json!({"ok": false, "error": e, "warnings": warnings}), code)
        }
    };
    let s = if pretty {
        serde_json::to_string_pretty(&doc)
    } else {
        serde_json::to_string(&doc)
    };
    // A reader that stops early (`| head`) has what it wanted.
    use std::io::Write;
    let _ = writeln!(
        std::io::stdout().lock(),
        "{}",
        s.expect("JSON values always serialize")
    );
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// `ryuplm` and every command under it, depth first, by path.
    fn commands() -> Vec<(String, clap::Command)> {
        fn walk(c: &clap::Command, path: String, out: &mut Vec<(String, clap::Command)>) {
            out.push((path.clone(), c.clone()));
            for s in c.get_subcommands() {
                walk(s, format!("{path} {}", s.get_name()), out);
            }
        }
        let mut out = Vec::new();
        walk(&Cli::command(), "ryuplm".to_owned(), &mut out);
        out
    }

    /// The summary `ryuplm … --help` gives the command at `path`.
    fn about(path: &str) -> String {
        commands()
            .into_iter()
            .find(|(p, _)| p == path)
            .unwrap_or_else(|| panic!("no command {path}"))
            .1
            .get_about()
            .map(ToString::to_string)
            .unwrap_or_default()
    }

    #[test]
    fn the_cli_is_well_formed() {
        Cli::command().debug_assert();
    }

    /// #1080: an agent told only `ryuplm --help` finds every command, and
    /// each command's help says what every argument is.
    #[test]
    fn every_command_and_argument_says_what_it_is() {
        let mut bare = Vec::new();
        for (path, c) in commands() {
            if c.get_about()
                .is_none_or(|a| a.to_string().trim().is_empty())
            {
                bare.push(path.clone());
            }
            for a in c.get_arguments().filter(|a| !a.is_hide_set()) {
                if a.get_help().is_none_or(|h| h.to_string().trim().is_empty()) {
                    bare.push(format!("{path} <{}>", a.get_id()));
                }
            }
        }
        assert!(bare.is_empty(), "no help: {bare:#?}");
    }

    /// #1080: no code comment as a summary, and import names every format.
    #[test]
    fn summaries_say_what_the_command_does() {
        let settings = about("ryuplm settings");
        assert!(!settings.contains("Parsed once"), "{settings}");
        assert!(settings.contains("numbering schemes"), "{settings}");
        let import = about("ryuplm import");
        for f in ["CSV", "XLSX", "JSON", "JSON Lines", "XML"] {
            assert!(import.contains(f), "{f}: {import}");
        }
    }

    /// #1166: a flattened group's doc comment becomes the summary of any
    /// command without its own (`item edit` read "The revision a write is
    /// guarded by…"), so the groups have none, and each command its own.
    #[test]
    fn no_command_borrows_a_groups_summary() {
        for (name, g) in [
            (
                "Expect",
                <Expect as clap::Args>::augment_args(clap::Command::new("g")),
            ),
            (
                "FieldArgs",
                <FieldArgs as clap::Args>::augment_args(clap::Command::new("g")),
            ),
            (
                "DocArgs",
                <DocArgs as clap::Args>::augment_args(clap::Command::new("g")),
            ),
        ] {
            assert!(g.get_about().is_none(), "{name}: {:?}", g.get_about());
        }
        for (path, words) in [
            ("ryuplm item edit", "Change"),
            ("ryuplm item delete", "Delete"),
            ("ryuplm release propose", "Propose"),
            ("ryuplm release obsolete", "obsolete"),
        ] {
            let a = about(path);
            assert!(
                a.contains(words) && !a.contains("guarded by"),
                "{path}: {a}"
            );
        }
    }
}
