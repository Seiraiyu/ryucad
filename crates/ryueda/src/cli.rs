//! The agent CLI: arguments in, one JSON document out on stdout, and a
//! meaningful exit code, as ryucad's is.

use clap::{Args, Parser, Subcommand};
use ryu_doc::address::redact;
use ryu_session::live::SelectMode;
use ryueda::error::{Code, Error, Result};
use ryueda::project::find_root;
use ryueda::proto::{Answer, Call, Request, VersionInfo};
use ryueda::units::Unit;
use ryueda::{client, daemon, server};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "ryueda",
    about = "Agent-driven electronics CAD",
    disable_version_flag = true
)]
struct Cli {
    /// Run as if started in this folder.
    #[arg(short = 'C', global = true, value_name = "DIR")]
    dir: Option<PathBuf>,
    /// Indent the JSON output.
    #[arg(long, global = true)]
    pretty: bool,
    /// Run in this process instead of through the project's daemon (also
    /// RYUEDA_NO_DAEMON=1).
    #[arg(long, global = true)]
    no_daemon: bool,
    /// Act as the agent participant with this name (also
    /// RYUEDA_PARTICIPANT); `agent` by default.
    #[arg(long = "as", global = true, value_name = "NAME")]
    as_name: Option<String>,
    /// For any write: judge and check it without writing it; the answer
    /// is the write's, with `dry_run: true` and what it would do to each
    /// board's DRC and each design's ERC (`checks`), and nothing reaches
    /// disk, undo or the activity log.
    #[arg(long = "dry-run", global = true)]
    dry_run: bool,
    /// For any write, `board drc` or `sim run`: counts of findings by
    /// code and the first five added and removed, not every finding. For
    /// `check`: each section's counts by code, with its first three
    /// references.
    #[arg(long, global = true)]
    brief: bool,
    /// For any write: write it even if it adds DRC errors; without it, a
    /// write that adds one is refused with route_blocked and the findings.
    /// The answer lists what was let through (`allowed`). Also for `board
    /// export`, which refuses a board with DRC errors.
    #[arg(long, global = true)]
    allow_errors: bool,
    /// Print the command's request (`{"method", "params"}`) instead of
    /// sending it (ryueda 15.B; hidden until a skill teaches it).
    #[arg(long = "print-request", global = true, hide = true)]
    print_request: bool,
    /// For any write: mark it with an assumption (ryueda 19.A), a value
    /// nobody has confirmed, saying what it assumes; with --confirm, what
    /// would confirm it. The write and its mark are one change, undone
    /// together; `check` lists it until it is resolved.
    #[arg(long, global = true, value_name = "TEXT")]
    assume: Option<String>,
    /// What would confirm --assume's assumption (or `assume`'s).
    #[arg(long, global = true, value_name = "TEXT")]
    confirm: Option<String>,
    /// What --assume's assumption is about (repeat): a reference as
    /// `comment add` takes it.
    #[arg(
        long = "assume-ref",
        global = true,
        value_name = "REF",
        requires = "assume"
    )]
    assume_refs: Vec<String>,
    /// The field --assume's assumption is about (value, mpn, rotation, a
    /// parameter).
    #[arg(
        long = "assume-field",
        global = true,
        value_name = "NAME",
        requires = "assume"
    )]
    assume_field: Option<String>,
    #[command(subcommand)]
    command: Command,
}

/// The revision a write is guarded by: refused with `conflict` when the
/// files have moved on since it was read.
#[derive(Args)]
struct Expect {
    #[arg(long = "expect", value_name = "REV")]
    expect: Option<String>,
}

/// The revision a read reads.
#[derive(Args)]
struct Rev {
    /// Read the project as this Git revision has it (HEAD, main~2, a
    /// hash); `working`, the files on disk, by default.
    #[arg(long = "rev", value_name = "REV")]
    rev: Option<String>,
}

// Parsed once per run; the size difference costs nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum Command {
    /// This build's version.
    Version,
    /// Every error code with its exit code, title and the detail keys it
    /// declares, or one code's: answered by this build, with no project or
    /// daemon.
    Errors {
        /// One code, such as not_found.
        code: Option<String>,
    },
    /// A command's input as JSON Schema 2020-12: its method's params, its
    /// JSON flags with an example each and, for a write, `batch` and the
    /// versioned answers, its answer; `--all` for every command, to cache.
    /// Answered by this build, with no project or daemon.
    Schema {
        /// The command's words (`board route`).
        words: Vec<String>,
        /// Every command's.
        #[arg(long, conflicts_with = "words")]
        all: bool,
    },
    /// Guides for agents, as Markdown: this build's skills and their
    /// references (`ryueda docs ryueda-board`, `ryueda docs board/routing`),
    /// or the list of them. The same text `ryueda skills install` installs.
    Docs {
        /// A skill (ryueda-board, or board), a reference (board/routing, or
        /// routing), or agents-md; the list when left out.
        topic: Option<String>,
    },
    /// A JSON-lines session (ryueda 15.B): one JSON-RPC 2.0 request a
    /// line on stdin, each answer on stdout with its id, in order, over
    /// one daemon connection. Relative paths mean this folder; blank lines
    /// are skipped; notifications come after the script's own subscribe;
    /// Ctrl+C cancels the running request and exits 130; EOF exits 0.
    /// --no-daemon answers in process.
    Session {
        /// Read requests from stdin (the only mode).
        #[arg(long, required = true)]
        stdio: bool,
    },
    /// Agent skills: list them and what is installed, or install them for
    /// agents (into ~/.claude/skills, or --dir). The installers run `skills
    /// install` for you.
    #[command(subcommand)]
    Skills(SkillsCmd),
    /// Open a project (this folder by default) in the desktop app,
    /// ryueda-app; RYUEDA_APP names another.
    Open {
        /// The folder to open: this one (or -C's) by default.
        #[arg(id = "folder", value_name = "DIR")]
        dir: Option<PathBuf>,
        /// A board document to show first, in the Documents tile; the
        /// project's only board when BOARD is left out.
        #[arg(long, value_name = "[BOARD/]DOCUMENT")]
        document: Option<String>,
    },
    /// Create a project in this folder, or with --library a library
    /// project, which other projects name with `lib add`.
    Init {
        /// The unit of lengths typed as bare numbers (mm by default).
        #[arg(long, value_parser = unit)]
        unit: Option<Unit>,
        #[arg(long)]
        library: bool,
        /// Write no AGENTS.md (nor CLAUDE.md naming it); by default each is
        /// written when the folder has none, pointing agents at `ryueda docs`.
        #[arg(long)]
        no_agents_md: bool,
    },
    /// The project, its libraries and their revisions.
    Info,
    /// Edit the project's properties and schematic settings.
    #[command(subcommand)]
    Project(ProjectCmd),
    /// Name library projects, and list the libraries.
    #[command(subcommand)]
    Lib(LibCmd),
    /// Create, edit, show, list or delete symbols: units, pins with type,
    /// side, place and length, and the body's graphics.
    #[command(subcommand)]
    Symbol(SymbolCmd),
    /// Show or list footprints (they come from import).
    #[command(subcommand)]
    Footprint(FootprintCmd),
    /// Create, edit, show, list or delete library components: a symbol
    /// tied to footprints, pin to pad, with the part's value, parameters,
    /// maker and supplier part numbers.
    #[command(subcommand)]
    Libcomp(LibcompCmd),
    /// Simulation (ryueda 12): SPICE model files and testbenches; SI and
    /// PI with later plans.
    #[command(subcommand)]
    Sim(SimCmd),
    /// Find parts by category and typed parameters
    /// (capacitance=100nF voltage_rating>=16V package=0402) in the
    /// project's libraries.
    #[command(subcommand)]
    Parts(PartsCmd),
    /// Product data management (ryupdm): the settings in ryupdm.json.
    /// Not `project edit --property`, which sets designator properties.
    #[command(subcommand)]
    Pdm(PdmCmd),
    /// A part's PDM properties (number, name, description, ...): a
    /// design's in a design project, a library component's in a library
    /// project.
    #[command(subcommand)]
    Props(PropsCmd),
    /// Release designs or library components: records proposed, made
    /// obsolete, listed, checked and tagged.
    #[command(subcommand)]
    Release(ReleaseCmd),
    /// Where a library component is used (PDM), run in its library
    /// project: designs of this repository's projects, of other checkouts
    /// (--in, else the pdm.dependents preference: `ryueda config set
    /// pdm.dependents '["../boards"]'`) and their releases.
    WhereUsed {
        part: String,
        /// Only designs placing this release label.
        #[arg(long, conflicts_with = "working")]
        label: Option<String>,
        /// Only designs placing it at working.
        #[arg(long)]
        working: bool,
        /// Only direct placements (every placement in a design is).
        #[arg(long)]
        direct: bool,
        /// Folders of other checkouts to search; repeat for more.
        #[arg(long = "in", value_name = "FOLDER")]
        within: Vec<PathBuf>,
        /// Search no other checkout, the preference's included.
        #[arg(long)]
        no_dependents: bool,
        /// Ask the review service instead: every repository of the
        /// organization the token can read (review.url and its token).
        #[arg(long, conflicts_with_all = ["working", "within", "no_dependents"])]
        org: bool,
    },
    /// A design's bill of materials (PDM): one line per purchasable
    /// part with designators, maker, part number, alternates and offers;
    /// `bom diff` compares two revisions'.
    Bom {
        #[command(subcommand)]
        cmd: Option<BomCmd>,
        #[command(flatten)]
        show: BomShow,
    },
    /// Create, edit, show, list or delete functional blocks: their
    /// names, ports and buses.
    #[command(subcommand)]
    Block(BlockCmd),
    /// Add, edit, delete or show components: a library component placed
    /// in a block.
    #[command(subcommand)]
    Component(ComponentCmd),
    /// Connect a pin (<block>/<component>/<pin>) to a net (by ID or name),
    /// rail:<name> or port:<name>; --new makes a net of the block by that
    /// name.
    Connect {
        pin: String,
        net: String,
        #[arg(long)]
        new: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Take a pin off its net.
    Disconnect {
        pin: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Mark a pin not connected.
    Nc {
        pin: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Add, edit, rename, join, delete or show nets of a block.
    #[command(subcommand)]
    Net(NetCmd),
    /// Add, edit, delete or show instances: blocks placed in blocks.
    #[command(subcommand)]
    Instance(InstanceCmd),
    /// A design's flattened netlist: every component at every instance
    /// path, and every net joined through the hierarchy.
    Netlist {
        /// By ID or name; the project's one design when left out.
        design: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// ERC: every design's findings, or one design's; `erc waive` and
    /// `erc configure` write erc.json.
    #[command(args_conflicts_with_subcommands = true)]
    Erc {
        /// By ID or name; every design when left out.
        design: Option<String>,
        #[command(flatten)]
        rev: Rev,
        #[command(subcommand)]
        action: Option<ErcCmd>,
    },
    /// The schematic lint's preferences (lint.json) and its rules, each
    /// with its default weight, what it finds, why, how to fix it and its
    /// evidence; `lint configure` writes them.
    #[command(args_conflicts_with_subcommands = true)]
    Lint {
        /// One rule, with the project's weight and severity for it.
        #[arg(long, value_name = "CODE")]
        explain: Option<String>,
        #[command(subcommand)]
        action: Option<LintCmd>,
    },
    /// Number a design's designators in canvas order: sheets as the PDF
    /// pages them, by region, then down each column (or across each row).
    /// Only those with none or a placeholder (R?) unless --reset all;
    /// locked ones never.
    #[command(args_conflicts_with_subcommands = true)]
    Annotate {
        /// The design (the only one by default).
        design: Option<String>,
        /// down (each column, then across) or across (each row, then down).
        #[arg(long)]
        order: Option<String>,
        /// unannotated (none or R?) or all (every unlocked one).
        #[arg(long)]
        reset: Option<String>,
        #[command(flatten)]
        expect: Expect,
        #[command(subcommand)]
        cmd: Option<AnnotateCmd>,
    },
    /// Add or remove tags (critical, hv, dnp, or your own) on a component
    /// or net (by designator or name, with --block) or a rail (rail:NAME).
    #[command(args_conflicts_with_subcommands = true)]
    Tag {
        target: String,
        #[arg(long)]
        block: Option<String>,
        #[arg(long = "add", value_name = "TAG")]
        add: Vec<String>,
        #[arg(long = "remove", value_name = "TAG")]
        remove: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Title-block templates (a company's block: its cells, rules and
    /// logos, a first sheet's and the rest's): put, show, list, remove.
    /// The style names the one drawn (style title-block set --template).
    TitleBlock {
        #[command(subcommand)]
        cmd: TitleBlockCmd,
    },
    /// Harness types (a named set of nets, buses and other harness
    /// types, as SPI = {SCK MOSI MISO CS[0..1]}): create, edit, show,
    /// list, remove. A block's harness (block edit --add-harness) is one.
    Harness {
        #[command(subcommand)]
        cmd: HarnessCmd,
    },
    /// The style (the project's, the organisation's, the built-in one),
    /// or a subcommand.
    Style {
        #[command(subcommand)]
        cmd: Option<StyleCmd>,
    },
    /// The symbol standards that judge a library (this project's own by
    /// default): resistor shapes, grid, pin lengths, name margins, ground
    /// and group name patterns, and each class's side rules; `standards
    /// set` changes this project's own.
    Standards {
        /// A library project's alias, to read the standards that judge it.
        #[arg(long)]
        library: Option<String>,
        #[command(subcommand)]
        action: Option<StandardsCmd>,
    },
    /// Load the project from nothing and report every file's faults and
    /// every design's ERC, and supply findings from the catalogues this
    /// machine holds. Answers its report whatever it finds (`passed`),
    /// and exits 1 on any error.
    Check {
        /// Stay off the network (check never fetches).
        #[arg(long)]
        offline: bool,
        /// Also say what changed electrically since this revision
        /// (diff --netlist from it to the working files, and each board's
        /// DRC change).
        #[arg(long, value_name = "REV")]
        against: Option<String>,
        #[command(flatten)]
        rev: Rev,
        /// Run every testbench too, from the caches when their inputs
        /// haven't moved (erc configure --check-sims true asks always).
        #[arg(long)]
        sims: bool,
    },
    /// What changed between two revisions, as values (HEAD and the
    /// working files by default): files by JSON pointer, each block's
    /// components, nets, instances, ports and buses by reference path,
    /// layouts and the library counted (--layout, --library for each
    /// key), with --netlist each design flattened and compared, and
    /// boards counted (--boards for each object, --drc for their DRC).
    Diff {
        /// The older revision (HEAD by default; `working` is the files on disk).
        #[arg(long, value_name = "REV")]
        from: Option<String>,
        /// The newer revision (`working` by default).
        #[arg(long, value_name = "REV")]
        to: Option<String>,
        /// Only this design's netlist.
        #[arg(long)]
        design: Option<String>,
        /// Only this block.
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        netlist: bool,
        #[arg(long)]
        layout: bool,
        #[arg(long)]
        library: bool,
        /// List what is the same too.
        #[arg(long)]
        all: bool,
        /// Each board's objects by key: placements moved, rotated, flipped;
        /// tracks, vias, pours… by member.
        #[arg(long)]
        boards: bool,
        /// Only this board (by ID or name), its objects listed.
        #[arg(long)]
        board: Option<String>,
        /// Each board's DRC on both sides: findings appeared and gone, nets
        /// opened and closed.
        #[arg(long)]
        drc: bool,
    },
    /// Lay out a design's schematics (the project's one design, or
    /// --design), or one --block, over their layout files, writing those
    /// that change.
    Layout {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        block: Option<String>,
        /// Lay out from nothing <block> or <block>/<sheet>, keeping its
        /// instructions.
        #[arg(long, value_name = "BLOCK[/SHEET]")]
        relayout: Option<String>,
        /// Say what would change; write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Draw the dry run's result into FILE (svg or png, by --format or
        /// its extension), as render draws; one block (--block or
        /// --relayout).
        #[arg(long, value_name = "FILE", requires = "dry_run")]
        render: Option<PathBuf>,
        /// svg or png for --render; from its extension when left out.
        #[arg(long, requires = "render")]
        format: Option<String>,
        /// Pixels per millimetre for a PNG (4 by default).
        #[arg(long, requires = "render")]
        scale: Option<f32>,
        /// Crop the picture to what is drawn.
        #[arg(long, requires = "render")]
        fit: bool,
        /// Draw one sheet (by ID or name) with --render.
        #[arg(long, requires = "render")]
        sheet: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Compose a block's schematic: instructions an agent gives, each
    /// lasting until released: "sheet X... SHEET", "sheet rename SHEET
    /// NAME", "beside X... Y left|right|above|below", "near X... P",
    /// "align X... row|column", "group X...", "edge X...
    /// left|right|top|bottom", "orient X... 0|90|180|270 [mirror]", "text
    /// X... refdes|value|both left|right|above|below", "net N
    /// wire|label|port|grouped|bus" (grouped: wired within regions,
    /// labelled between), "net N bus BUS" (a net in more than one bus:
    /// the bus it is drawn in), "label N at PIN [left|right|above|below]",
    /// "label N in REGION|SHEET" (any number a net), "note REGION|SHEET
    /// TEXT", "idiom X...
    /// KIND|none", "flow X... reversed", "shift X... up|down|left|right
    /// STEPS [alone]" (a move only; a step is 1.27 mm, half the 2.54 mm
    /// pin pitch, or a length of whole steps: 10.16mm; a part takes the
    /// parts it leads along, or with alone exactly the parts named move, or
    /// the move is refused), "release
    /// X...|ID|net:N", "region TITLE X...", "region none X...", "region REGION title TITLE" ("region rename
    /// REGION TITLE" reads so), "paper SHEET SIZE [landscape|portrait]".
    /// X is a part by designator (U3), unit (U1:2), instance
    /// (instance:<id>), port (port:SDA) or region (region:r2 or its
    /// title); pins as U3.VDD, U3.4 or U3/4; nets by name or
    /// rail:<name>. align's first part is the lead and stays, the others
    /// move onto its line: by pins (align U1.5 J1.3 row puts J1.3 level
    /// with U1.5) or by body middles.
    Place {
        block: String,
        instructions: Vec<String>,
        /// An instruction applied once, its result held where it puts it
        /// (repeat for more).
        #[arg(long = "move", value_name = "INSTRUCTION")]
        moves: Vec<String>,
        /// List the block's lasting instructions and whether each holds.
        #[arg(long, conflicts_with_all = ["instructions", "moves", "dry_run"])]
        list: bool,
        /// Answer the result (its description) and write nothing.
        #[arg(long)]
        dry_run: bool,
        /// Offer the findings' fixes untested, for a faster answer on a
        /// large sheet: it and each finding with fixes say fixes_checked:
        /// false, and a fix may then be refused, change nothing or cost
        /// more than it saves. What is written and the scores are the same.
        #[arg(long, conflicts_with = "list")]
        skip_fix_trials: bool,
        /// Draw the dry run's result into FILE (svg or png, by --format or
        /// its extension), as render draws.
        #[arg(long, value_name = "FILE", requires = "dry_run")]
        render: Option<PathBuf>,
        /// svg or png for --render; from its extension when left out.
        #[arg(long, requires = "render")]
        format: Option<String>,
        /// Pixels per millimetre for a PNG (4 by default).
        #[arg(long, requires = "render")]
        scale: Option<f32>,
        /// Crop the picture to what is drawn.
        #[arg(long, requires = "render")]
        fit: bool,
        /// Draw one sheet (by ID or name) with --render.
        #[arg(long, requires = "render")]
        sheet: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A schematic in relative terms, for reading instead of a picture:
    /// each sheet's parts with their neighbours, idioms, nets, the
    /// instructions in force, the lint and the score.
    Describe {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        sheet: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// Draw a block's canvas (a design's root by default) or one sheet,
    /// as SVG or PNG, into --out. Without --fit each sheet is drawn on its
    /// paper with the title block, as output pages it; --no-paper draws
    /// the frameless canvas.
    Render {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        sheet: Option<String>,
        /// Draw that occurrence's designators: an instance path (ch_b,
        /// front/ch_a) or a stack path (B); the first when left out.
        #[arg(long)]
        layer: Option<String>,
        /// svg or png; from --out's extension when left out.
        #[arg(long)]
        format: Option<String>,
        /// Pixels per millimetre for PNG (4 by default).
        #[arg(long)]
        scale: Option<f32>,
        /// Crop to what is drawn, rather than the whole paper.
        #[arg(long)]
        fit: bool,
        /// Mark each open comment's and assumption's pins, numbered as
        /// `ryueda comments` numbers them.
        #[arg(long)]
        comments: bool,
        /// Draw each sheet on its paper (border, zones and title block),
        /// as output pages it: the default unless --fit or --comments.
        /// Refused with --comments, --frame and --compare, which draw
        /// the frameless canvas.
        #[arg(long, conflicts_with = "no_paper")]
        paper: bool,
        /// Draw the frameless canvas, without paper or title block.
        #[arg(long)]
        no_paper: bool,
        /// light (the default) or dark.
        #[arg(long, value_parser = ["light", "dark"])]
        theme: Option<String>,
        /// Mark what changed since this Git revision (new, changed,
        /// moved, gone), each item keyed by its reference path.
        #[arg(long, value_name = "REV")]
        compare: Option<String>,
        /// With --fit and --sheet: crop to what the sheet draws here and
        /// at this revision too (repeat for more; `working` is the files
        /// on disk), so renders of two revisions line up.
        #[arg(long, value_name = "REV", requires_all = ["fit", "sheet"])]
        frame: Vec<String>,
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        #[command(flatten)]
        rev: Rev,
    },
    /// Page a design's canvases into a PDF (--out): a page per sheet at
    /// the project's paper, bookmarks, links and searchable text.
    Output {
        /// The design (the project's only one when left out).
        design: Option<String>,
        /// all: a stack's sheets once per layer; first: once, its layers
        /// listed.
        #[arg(long)]
        layers: Option<String>,
        /// Page only the sheets that changed since this Git revision,
        /// each marked (new, changed, moved, gone).
        #[arg(long, value_name = "REV")]
        compare: Option<String>,
        /// Fill the title block's {output_date}: YYYY-MM-DD, or today
        /// (UTC). Without it the PDF reads no clock.
        #[arg(long, value_name = "DATE")]
        date: Option<String>,
        #[arg(long, value_name = "FILE")]
        out: PathBuf,
        #[command(flatten)]
        rev: Rev,
    },
    /// One sheet as the app draws it, for a window or an agent: items
    /// with their owners' reference paths, boxes and hashes, pins and the
    /// sheet's findings (a design's root block and its first sheet by
    /// default).
    Scene {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        block: Option<String>,
        /// A sheet's ID or name.
        #[arg(long)]
        sheet: Option<String>,
        /// Draw that occurrence's designators: an instance path or a
        /// stack path; the first when left out.
        #[arg(long)]
        layer: Option<String>,
        /// light (the default) or dark.
        #[arg(long, value_parser = ["light", "dark"])]
        theme: Option<String>,
        /// Mark what changed since this Git revision: each owner's mark,
        /// what is gone as ghosts, moved parts' leaders and the counts.
        #[arg(long, value_name = "REV")]
        compare: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// Whether thread anchors stand: each `<design>:<block>/<object>`
    /// (a component, net, pin, port or instance as scene names it) or
    /// `<design>:<block>/sheet:<id>`, with the sheet and box that draw it,
    /// or what took it away (removed_in: design or block; gone).
    ///
    /// A board anchor is board/<board>:<owner>, the owner as board scene
    /// names it (U1, U1/3, track/<id>, via/<id>, pour/<id>, outline): its
    /// side, layers and box on the board, or removed_in: board, or gone.
    Resolve {
        #[arg(required = true, value_name = "REF")]
        refs: Vec<String>,
        /// Read text that isn't a thread anchor in any form ryueda prints
        /// (R1, d:r1, top/R1, main:R1/2, rail:3V3) and answer the form it
        /// reads as: `{ref, stands, canonical, kind}`.
        #[arg(long)]
        any: bool,
        #[command(flatten)]
        rev: Rev,
    },
    /// What a query selects (ryueda 19.C): references on --board's board
    /// or in --block's sheets. QUERY is the text form (`kind=via
    /// net=rail:gnd layer=in1`, `within=0.25mm:(kind=smd_pad)`, `!tag=dnp`,
    /// `a | b`, `capacitance>=100nF`) or JSON; --json parses it and
    /// prints both forms, needing no board, so a selection's query can be
    /// pasted into a rule's scope.
    Query {
        query: String,
        #[arg(long, conflicts_with = "block")]
        board: Option<String>,
        #[arg(long)]
        block: Option<String>,
        #[arg(long, conflicts_with_all = ["board", "block"])]
        json: bool,
        #[command(flatten)]
        rev: Rev,
    },
    /// Add, edit, delete or list rails: project-wide nets (GND, 3V3).
    #[command(subcommand)]
    Rail(RailCmd),
    /// Add, edit, delete or list net classes.
    #[command(subcommand)]
    Class(ClassCmd),
    /// Create, edit, delete or list designs: a name and a root block.
    #[command(subcommand)]
    Design(DesignCmd),
    /// Boards: create, edit, list, show and delete; place parts; render.
    #[command(subcommand)]
    Board(BoardCmd),
    /// Fab presets: the built-in ones and the project's own (presets/<id>.json).
    #[command(subcommand)]
    Preset(PresetCmd),
    /// Import from other tools: KiCad libraries, and design imports' records.
    #[command(subcommand)]
    Import(ImportCmd),
    /// The daemon's activity log: every change it made or saw, newest
    /// last.
    History {
        #[arg(long)]
        limit: Option<usize>,
        /// Only entries before this one.
        #[arg(long)]
        before: Option<u64>,
    },
    /// Who is attached to the project's daemon.
    Participants,
    /// Show a participant the working files against a Git revision (the
    /// one person attached, else you), or with --off stop; with neither,
    /// what it compares against now. Through the daemon.
    Compare {
        rev: Option<String>,
        #[arg(long)]
        off: bool,
        /// A participant's ID (`participants` lists them).
        #[arg(long)]
        participant: Option<String>,
    },
    /// Comments, requests and assumptions pinned to what a sheet or board
    /// draws (ryueda 19.A): comments/<id>.json, committed with the
    /// project, never in its revision. Through the daemon, so a person's
    /// window and `ryueda watch --topic comments` hear each one.
    #[command(subcommand)]
    Comment(CommentCmd),
    /// The comments, open first then the rest, each with where its pins
    /// are drawn now, and whether it is outdated (a pin's item gone),
    /// moved or stale (a suggestion's revisions moved). An agent: list the
    /// open requests when a session starts (`comments --open --type
    /// request`) and `watch --topic comments` for new ones; claim one
    /// before working on it; resolve it with --change naming the write
    /// that settled it (`history` lists them), or reply and reject it
    /// saying why. Mark a value nobody confirmed with `assume` or
    /// `--assume` on the write, never only in chat.
    Comments {
        /// Open and claimed ones only.
        #[arg(long)]
        open: bool,
        /// comment, request or assumption.
        #[arg(long = "type")]
        kind: Option<String>,
        /// One author's only (a participant name).
        #[arg(long)]
        by: Option<String>,
        /// Those pinned to this reference only.
        #[arg(long = "ref")]
        reference: Option<String>,
    },
    /// Mark a value nobody has confirmed (ryueda 19.A): what it assumes
    /// (--text), what would confirm it (--confirm, required), on what (references,
    /// and --field). `check` lists it as assumption_open until it is
    /// resolved with a verdict (`comment resolve --verdict`).
    Assume {
        /// What it is about (<block>/<component>, <board>:<refdes>, …).
        refs: Vec<String>,
        #[arg(long)]
        text: String,
        #[arg(long)]
        field: Option<String>,
        #[arg(long)]
        id: Option<String>,
    },
    /// Select by reference path (<block>/<component>, <block>/<net>,
    /// <block>/<component>/<pin>, <block>/port:<id>…), replacing your
    /// selection, or with --add or --remove changing it; --clear empties
    /// it. Through the daemon.
    Select {
        refs: Vec<String>,
        #[arg(long, conflicts_with_all = ["remove", "clear"])]
        add: bool,
        #[arg(long, conflicts_with = "clear")]
        remove: bool,
        #[arg(long)]
        clear: bool,
        /// Select what a query matches (`ryueda query`'s text form), on
        /// --board's board or in --block's sheets; with --add or --remove
        /// it changes the selection.
        #[arg(long, conflicts_with = "clear")]
        query: Option<String>,
        #[arg(long, requires = "query", conflicts_with = "block")]
        board: Option<String>,
        #[arg(long, requires = "query")]
        block: Option<String>,
    },
    /// What a participant has selected (the one person attached by
    /// default), each reference with what it names. Through the daemon.
    Selection {
        /// A participant's ID (`participants` lists them).
        #[arg(long)]
        of: Option<String>,
    },
    /// Highlight references in every window watching, in your colour:
    /// pending (about to change), changed, or note (the default), under a
    /// --label; --clear takes yours away (only --style's, if given).
    /// Through the daemon.
    Highlight {
        refs: Vec<String>,
        #[arg(long)]
        style: Option<String>,
        #[arg(long)]
        label: Option<String>,
        #[arg(long, conflicts_with = "label")]
        clear: bool,
    },
    /// Say what you are doing, in one line under every window's People
    /// strip, with --ref for what you are working on; "" clears it.
    /// Through the daemon.
    Status {
        text: String,
        #[arg(long = "ref", value_name = "REF")]
        refs: Vec<String>,
    },
    /// What a window shows (the one person attached by default); `view
    /// set` sets yours, `view show` shows a person a reference. Through
    /// the daemon.
    View {
        #[command(subcommand)]
        cmd: Option<ViewCmd>,
        /// A participant's ID (`participants` lists them).
        #[arg(long)]
        of: Option<String>,
    },
    /// Many writes as one change (ryueda 15.B). FILE (or - for stdin)
    /// holds {"ops": [{"method", "params"}], "expect"?, "dry_run"?, …}, a
    /// bare array of ops, or JSON lines of ops: each op a request as the
    /// daemon takes it. They run in order, each seeing the ones before; the
    /// first refusal stops the batch and nothing is written. DRC is judged
    /// once, on the end state. One activity entry, one undo. --dry-run,
    /// --brief and --allow-errors apply to the whole batch.
    Batch {
        /// The batch file, or - for stdin.
        file: String,
        #[command(flatten)]
        long: LongArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// Undo your latest change, or the entry given.
    Undo { entry: Option<u64> },
    /// Redo your latest undo, or the entry given.
    Redo { entry: Option<u64> },
    /// Cancel a running long request by its token (through the daemon).
    Cancel { token: String },
    /// Wait for the daemon's notifications.
    Watch {
        /// project, participants, activity, progress, merge, pdm, boards,
        /// sims, comments; all when none.
        #[arg(long = "topic")]
        topics: Vec<String>,
        #[arg(long, default_value_t = 1)]
        count: usize,
        /// Seconds.
        #[arg(long, default_value_t = 30)]
        timeout: u64,
    },
    /// Register ryueda with Git: `git install`.
    #[command(subcommand)]
    Git(GitCmd),
    /// The hosted review service for this clone's GitHub pull requests:
    /// checks, sheets before and after, comments pinned to components,
    /// nets and pins, and merging the base in. Needs a GitHub token
    /// (RYUEDA_REVIEW_TOKEN, GH_TOKEN or gh).
    #[command(subcommand)]
    Review(ReviewCmd),
    /// What a merge in progress leaves to settle, and settling it.
    #[command(subcommand)]
    Merge(MergeCmd),
    /// What the project folder needs that no one file says (Git's setup,
    /// files Git left unmerged, hand-written files, files no kind holds,
    /// model files no footprint names), and with --repair those fixes.
    Doctor {
        /// A repair's ID from a doctor report; repeat for several, applied
        /// in order as one change.
        #[arg(long = "repair", value_name = "ID")]
        repairs: Vec<String>,
    },
    #[command(subcommand)]
    Daemon(DaemonCmd),
    /// This machine's preferences (preferences.json in the config folder;
    /// RYUEDA_CONFIG_DIR moves it).
    #[command(subcommand)]
    Config(ConfigCmd),
}

#[derive(Subcommand)]
enum SkillsCmd {
    /// This build's skills, each with its description and references, and
    /// its state in the folder: installed (this build's), stale (another
    /// build's), missing, or foreign (a folder of that name ryueda didn't
    /// write).
    List {
        /// The skills folder (CLAUDE_CONFIG_DIR's skills, else
        /// ~/.claude/skills).
        // Its own id: `dir` is the global -C's, and would take this value too.
        #[arg(long = "dir", id = "skills_dir", value_name = "DIR")]
        dir: Option<PathBuf>,
    },
    /// Write this build's skills into the folder, each stamped with this
    /// version and marked as ryueda's. Only ryueda's own skill folders are
    /// replaced, or removed when no longer shipped; any other folder is left
    /// alone, with a warning.
    Install {
        /// The skills folder (CLAUDE_CONFIG_DIR's skills, else
        /// ~/.claude/skills).
        // Its own id: `dir` is the global -C's, and would take this value too.
        #[arg(long = "dir", id = "skills_dir", value_name = "DIR")]
        dir: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum ConfigCmd {
    /// A preference's value, or every one's.
    Get { key: Option<String> },
    /// Set a preference: JSON, or else a string; @FILE reads it from
    /// FILE, - from stdin (a last line ending dropped). Set to its
    /// default, it is removed.
    Set { key: String, value: String },
}

#[derive(Subcommand)]
enum ViewCmd {
    /// Set your own view, as a window does while it navigates: a block's
    /// sheet (the first unless --sheet), its layer, and the camera
    /// (--centre X,Y and --zoom, nanometres, as the app sends them).
    Set {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        block: Option<String>,
        #[arg(long)]
        sheet: Option<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long, value_name = "X,Y", requires = "zoom")]
        centre: Option<String>,
        /// Nanometres a point.
        #[arg(long, value_name = "NM", requires = "centre")]
        zoom: Option<i64>,
    },
    /// Show a reference to a participant (every person attached by
    /// default): their windows open its sheet, select it and frame it.
    Show {
        #[arg(value_name = "REF")]
        reference: String,
        /// A participant's ID (`participants` lists them).
        #[arg(long = "for", value_name = "PARTICIPANT")]
        participant: Option<String>,
    },
}

/// `X,Y` in nanometres.
fn point_nm(text: &str) -> Result<[i64; 2]> {
    let bad = || Error::new(Code::Usage, format!("{text} isn't X,Y in nanometres"));
    let (x, y) = text.split_once(',').ok_or_else(bad)?;
    Ok([
        x.trim().parse().map_err(|_| bad())?,
        y.trim().parse().map_err(|_| bad())?,
    ])
}

#[derive(Subcommand)]
enum ImportCmd {
    /// KiCad 6 to 9 libraries, with their STEP models, into this
    /// project's library (or --into a library project it names):
    /// .kicad_sym files, .pretty folders (or .kicad_mod files in one) and
    /// .3dshapes folders. Importing again updates what changed and
    /// deletes nothing.
    Kicad {
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// Where to look for the footprints symbols name: a folder of
        /// <library>.pretty folders, or a .pretty folder (repeatable).
        #[arg(long = "footprints", value_name = "DIR")]
        footprints: Vec<PathBuf>,
        /// Where KiCad's path variables (${KICAD10_3DMODEL_DIR},
        /// ${KICAD9_3DMODEL_DIR}, ...) point, tried before the environment,
        /// KiCad's own settings and its default folders: the folder of
        /// <library>.3dshapes folders, or a .3dshapes folder (repeatable).
        #[arg(long = "models", value_name = "DIR")]
        models: Vec<PathBuf>,
        /// What Sim.Library paths' variables (${KICAD9_SYMBOL_DIR}, ...)
        /// stand for, and where relative ones are also looked for after
        /// the symbol file's folder (repeatable).
        #[arg(long = "spice", value_name = "DIR")]
        spice: Vec<PathBuf>,
        /// A library project's alias to write instead of this project's
        /// library.
        #[arg(long, value_name = "ALIAS")]
        into: Option<String>,
        /// Read and check everything, write nothing, and say what would
        /// change.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Altium Designer libraries (.SchLib, .PcbLib, .IntLib), with their
    /// embedded STEP models, into this project's library (or --into a
    /// library project it names). Importing again updates what changed
    /// and deletes nothing.
    Altium {
        /// .SchLib, .PcbLib and .IntLib files, or one .SchDot sheet
        /// template (read into a title block: title-block show).
        #[arg(required = true)]
        paths: Vec<PathBuf>,
        /// A .SchDot's title-block ID (its file's stem by default).
        #[arg(long)]
        id: Option<String>,
        /// A second .SchDot drawn on the continuation sheets.
        #[arg(long, value_name = "FILE")]
        continuation: Option<PathBuf>,
        /// Name an Altium mechanical layer: N=courtyard, N=fab or N=edge
        /// (N 1 to 16; repeatable). Each other mechanical layer becomes
        /// user.N.
        #[arg(long = "mechanical", value_name = "N=LAYER")]
        mechanical: Vec<String>,
        /// A library project's alias to write instead of this project's
        /// library.
        #[arg(long, value_name = "ALIAS")]
        into: Option<String>,
        /// Read and check everything, write nothing, and say what would
        /// change.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Another tool's design: a KiCad project (.kicad_pro, or a folder
    /// holding one), schematic or board, an Altium project (.PrjPcb),
    /// schematic (.SchDoc) or board (.PcbDoc), or an IPC-2581 board
    /// (.xml or .cvg, from Allegro or any writer), or a Capture design as
    /// EDIF 2 0 0 (.edf). Its symbols and footprints join
    /// this project's library; its schematic becomes a design, drawn from
    /// the source's places (--layout fresh lays it out anew); its board a
    /// board of that design. One logged change, recorded in
    /// imports/<name>.json.
    Design {
        path: PathBuf,
        /// kicad, altium, ipc2581 or edif (the extension, and an .xml
        /// file's root element, say it when left out).
        #[arg(long)]
        format: Option<String>,
        /// The import's name (the project file's name when left out).
        #[arg(long)]
        name: Option<String>,
        /// The design's ID (derived from the import's name when left out).
        #[arg(long, value_name = "ID")]
        design: Option<String>,
        /// The board's ID (derived from the import's name when left out).
        #[arg(long, value_name = "ID")]
        board: Option<String>,
        /// An EDIF design's board: an IPC-2581 file (Allegro's), its
        /// components joined to the design's parts by designator, its
        /// packages their footprints.
        #[arg(long, value_name = "FILE")]
        pcb: Option<PathBuf>,
        /// keep: the source's places as the starting layout; fresh: laid
        /// out from nothing.
        #[arg(long, value_parser = ["keep", "fresh"])]
        layout: Option<String>,
        /// Make a ryueda project in DIR first (as `ryueda init` there), and
        /// import into it.
        #[arg(long, value_name = "DIR")]
        init: Option<PathBuf>,
        /// Read, plan and check everything, write nothing, and say what
        /// would be written.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        long: LongArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// Read a design import's source again. Files untouched here take the
    /// source's changes; files edited here keep their edits; files changed
    /// on both sides are conflicts, kept as ours unless --take source names
    /// them (every one when no FILE is named). One logged change.
    Update {
        name: String,
        /// `source`: take the source's version of the conflicting FILEs.
        #[arg(long, value_parser = ["source"])]
        take: Option<String>,
        /// Project files (as the conflicts name them) --take source covers.
        #[arg(value_name = "FILE", requires = "take")]
        files: Vec<String>,
        /// Read, plan and check everything, write nothing, and say what
        /// would change.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        long: LongArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// Compare the project with its source as ryueda reads it: the same
    /// pins on the same nets, and no copper open or joined that the source
    /// has whole. Fails when they differ. NAME may be left out when the
    /// project has one import.
    Check {
        name: Option<String>,
        #[command(flatten)]
        long: LongArgs,
    },
    /// The project's design imports, each with whether its source has
    /// moved since it was imported.
    List,
    /// One design import's record: its source files then and now. With
    /// --check, fail when the source has moved. NAME may be left out when
    /// the project has one import.
    Show {
        name: Option<String>,
        #[arg(long)]
        check: bool,
    },
    /// Delete a design import's record; the files it wrote stay, as the
    /// project's own.
    Forget {
        name: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum LibCmd {
    /// Name a library project by an alias: its folder, relative to this
    /// project, inside the same repository.
    Add {
        alias: String,
        /// The library project's folder, relative to this project.
        #[arg(required_unless_present = "url", conflicts_with = "url")]
        path: Option<String>,
        /// A library in another repository: its URL (fetched into the
        /// dependency cache).
        #[arg(long)]
        url: Option<String>,
        /// With --url, the library project's folder in that repository
        /// (its root by default).
        #[arg(long = "path", requires = "url", value_name = "FOLDER")]
        in_repo: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Every library with its revision, what it holds and its faults.
    List,
    /// Fetch the repositories of libraries in other repositories (all, or
    /// the aliases named) into the dependency cache.
    Fetch { aliases: Vec<String> },
    /// Move pins (of the aliases named, or all) to each component's latest
    /// official label, or --to a label, and write ryueda.lock again.
    Update {
        aliases: Vec<String>,
        #[arg(long)]
        to: Option<String>,
        /// From the dependency cache as fetched: no fetch.
        #[arg(long)]
        offline: bool,
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Each pinned component with a newer official label than its pin.
    Outdated,
    /// What each design places from other projects (alias, component,
    /// label, counts), at --rev and in each official release.
    Uses {
        #[command(flatten)]
        rev: Rev,
    },
    /// What a library alias's project has released, by component, with
    /// each one's labels latest first.
    Parts { alias: String },
    /// Pin library components (<alias>/<component>) at a release label,
    /// each one's latest official label, or back to working (a library
    /// in this repository only). With --style, pin <alias>'s style.json
    /// (the organisation style, `project edit --style-from`) at the newest
    /// commit of its release branch: a library in another repository has
    /// no working tree to read it from.
    Pin {
        #[arg(required = true)]
        components: Vec<String>,
        #[arg(long, conflicts_with_all = ["latest", "working", "style"])]
        label: Option<String>,
        #[arg(long, conflicts_with_all = ["working", "style"])]
        latest: bool,
        #[arg(long, conflicts_with = "style")]
        working: bool,
        /// Pin the organisation style of <alias> (one alias, no component).
        #[arg(long)]
        style: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Judge a library's symbols by the standards that apply to it
    /// (`ryueda standards`): each symbol's class, score and findings, with
    /// symbol edit ops that fix them. This project's own library by
    /// default.
    Check {
        /// A library project's alias.
        #[arg(long)]
        library: Option<String>,
        /// One symbol (<id>, or lib/<alias>/symbol/<id>).
        #[arg(long)]
        symbol: Option<String>,
        /// One footprint (<id>, or lib/<alias>/footprint/<id>).
        #[arg(long)]
        footprint: Option<String>,
        /// Each symbol's counts by code and the library's (by_code), not
        /// the findings: what to read first over a large library.
        #[arg(long)]
        summary: bool,
        /// Only this code's findings (sym_pin_off_grid, …), and only the
        /// symbols holding one; repeat for more.
        #[arg(long = "code", value_name = "CODE")]
        codes: Vec<String>,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum SymbolCmd {
    /// A symbol in this project's library, its ID made from its name
    /// unless given, with --ops applied.
    Create {
        name: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        units: Option<u32>,
        /// A JSON list of ops (add, remove, set, move on pins by number and
        /// graphics by ID), or one op.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        ops: String,
        /// The class of part it draws: resistor, capacitor, inductor,
        /// diode, led, transistor, opamp, connector, regulator, ic (none
        /// takes it off an edit).
        #[arg(long)]
        class: Option<String>,
        /// Draw it from the standards' template for a class: resistor,
        /// capacitor, inductor, diode, led (whole), ic, regulator,
        /// connector (a box round --pins), opamp (a triangle per unit,
        /// --units 1 to 4, round --pins); --ops apply after.
        #[arg(long)]
        template: Option<String>,
        /// A box's or op-amp's pins, as a JSON list of {number, name,
        /// type}; an op-amp's amplifier pins name their "unit" when there
        /// are several, its supplies none.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        pins: String,
        /// Draw it from a pin table (JSON or CSV: number, name, type, and
        /// optional group, side, unit) as a box laid out by the project's
        /// symbol standards, a box per unit when the pins name units;
        /// --class picks ic (the default), regulator or connector.
        #[arg(long, value_name = "TABLE", conflicts_with = "template")]
        from_pins: Option<PathBuf>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Apply a batch of ops (add, remove, set, move on pins and graphics)
    /// all or nothing, and rename or change the unit count.
    Edit {
        symbol: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        units: Option<u32>,
        /// A JSON list of ops. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        ops: String,
        /// The class of part it draws: resistor, capacitor, inductor,
        /// diode, led, transistor, opamp, connector, regulator, ic (none
        /// takes it off an edit).
        #[arg(long)]
        class: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A symbol (<id>, or lib/<alias>/symbol/<id>) with its faults.
    Show {
        symbol: String,
        #[command(flatten)]
        rev: Rev,
    },
    /// A library's symbols (this project's by default).
    List {
        #[arg(long)]
        library: Option<String>,
    },
    /// A symbol alone as the window draws a sheet (ryueda 19.E): its units
    /// laid out on one sheet, their items and owners, as `scene` answers.
    Scene {
        symbol: String,
        /// light (the default) or dark.
        #[arg(long, value_parser = ["light", "dark"])]
        theme: Option<String>,
    },
    /// A symbol alone as PNG or SVG (by --out's extension, or --format),
    /// cropped to what it draws (ryueda 19.E).
    Render {
        symbol: String,
        #[arg(long)]
        out: PathBuf,
        /// light (the default) or dark.
        #[arg(long, value_parser = ["light", "dark"])]
        theme: Option<String>,
        /// PNG's pixels a millimetre (4 by default).
        #[arg(long)]
        scale: Option<f32>,
        /// svg or png.
        #[arg(long)]
        format: Option<String>,
    },
    /// Delete a symbol no library component places.
    Delete {
        symbol: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum FootprintCmd {
    /// A footprint (<id>, or lib/<alias>/footprint/<id>) with its faults.
    Show { footprint: String },
    /// A footprint alone as the window draws a board (ryueda 19.E): its
    /// owners' polygons on every layer, as `board scene` answers.
    Scene { footprint: String },
    /// A library's footprints (this project's by default).
    List {
        #[arg(long)]
        library: Option<String>,
    },
    /// A footprint in this project's library, its ID made from its name
    /// unless given, with --ops applied (ryueda 7.F): {"op": "add",
    /// "pad": null, "number": "1", "kind": "smd", "shape": "rect", "at":
    /// [0, 0], "size": ["1 mm", "1 mm"], "layers": ["copper.top"]},
    /// {"op": "add", "graphic": null, "type": "rect", "layer":
    /// "courtyard.top", ...}, {"op": "add", "field": "reference", ...},
    /// {"op": "add", "keepout": null, "polygon": [[x, y], ...], "layers":
    /// [...], "keeps": [...]}. A pad's kind is smd, through, connector
    /// (copper and mask, no paste) or npth; a drill with a diameter is
    /// round, one with a size a slot.
    Create {
        name: String,
        #[arg(long)]
        id: Option<String>,
        /// Copy this footprint first (<id> or lib/<alias>/footprint/<id>),
        /// then apply --ops to the copy (#1574).
        #[arg(long)]
        from: Option<String>,
        /// smd, through or unspecified.
        #[arg(long)]
        mount: Option<String>,
        /// Its tallest point above the board, placed on top (a length): what
        /// height keepouts judge.
        #[arg(long)]
        height: Option<String>,
        /// A JSON list of ops on pads, graphics, keepouts, fields and
        /// models, or one op. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Apply a batch of ops (add, remove, set, move on pads, graphics,
    /// keepouts, fields and models) all or nothing, and set its fields.
    /// A pad's kind is smd, through, connector or npth; a keepout takes
    /// polygon, layers and keeps; a drill with a diameter is round, one
    /// with a size a slot.
    /// A through pad also takes "stack": {"inner": {"shape", "size"},
    /// "bottom": {...}, "layers": {"in1": {...}}} and "unused": keep,
    /// remove or remove_keep_ends (ryueda 22.B).
    /// The answer gives each board placing it its DRC delta.
    Edit {
        footprint: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// A tag; repeat for more (the whole list).
        #[arg(long = "tag")]
        tags: Vec<String>,
        /// No tags.
        #[arg(long)]
        no_tags: bool,
        /// smd, through or unspecified.
        #[arg(long)]
        mount: Option<String>,
        /// board_only, exclude_from_pos, exclude_from_bom,
        /// allow_missing_courtyard, allow_soldermask_bridges, dnp,
        /// testpoint; repeat for more (the whole list).
        #[arg(long = "flag")]
        flags: Vec<String>,
        /// Its tallest point above the board, placed on top (a length), or
        /// none: what height keepouts judge.
        #[arg(long)]
        height: Option<String>,
        /// No flags.
        #[arg(long)]
        no_flags: bool,
        /// A JSON list of ops on pads, graphics, keepouts, fields and
        /// models, or one op. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a footprint; refused while a library component lists it.
    Delete {
        footprint: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// A footprint alone as PNG or SVG (by --out's extension, or --format).
    Render {
        footprint: String,
        #[arg(long)]
        out: PathBuf,
        /// Layers bottom first: copper.top, mask.top, paste.top, silk.top,
        /// fab.top, courtyard.top, their .bottom, keepout, drill, and any
        /// layer the footprint draws on. Several by commas
        /// (copper.top,mask.top), or repeat --layer.
        #[arg(long = "layer", value_delimiter = ',')]
        layers: Vec<String>,
        /// top (the default) or bottom, seen from below.
        #[arg(long)]
        side: Option<String>,
        /// The long side in pixels (1600 by default).
        #[arg(long)]
        size: Option<u32>,
        /// svg or png.
        #[arg(long)]
        format: Option<String>,
    },
}

/// A library component's fields; an edit keeps those left out.
#[derive(Args)]
struct CompArgs {
    /// Take maker, part number, description, datasheet, category and
    /// supplier number from a part record (lcsc:C1525, mpn:...); never its
    /// parameters. Fields given win.
    #[arg(long, value_name = "SOURCE:KEY")]
    from: Option<String>,
    /// <id>, or lib/<alias>/symbol/<id>. With create --from, also
    /// kicad:<lib>:<name>, KiCad's symbol redrawn to the project's
    /// standards; and the one the library's components of the record's
    /// category and package use most when left out.
    #[arg(long)]
    symbol: Option<String>,
    /// The reference designator's letters: R, C, U.
    #[arg(long)]
    prefix: Option<String>,
    #[arg(long)]
    value: Option<String>,
    #[arg(long)]
    description: Option<String>,
    #[arg(long)]
    datasheet: Option<String>,
    /// The maker's datasheet, a URL, preferred to --datasheet (the
    /// distributor's); "" takes it off.
    #[arg(long, value_name = "URL")]
    maker_datasheet: Option<String>,
    /// name=value; repeat for more.
    #[arg(long = "param", value_parser = pair)]
    params: Vec<(String, String)>,
    /// Remove this parameter; repeat for more.
    #[arg(long = "unset-param", value_name = "NAME")]
    unset: Vec<String>,
    #[arg(long)]
    manufacturer: Option<String>,
    #[arg(long)]
    mpn: Option<String>,
    /// supplier=sku (LCSC=C25741); repeat for more. Replaces the list.
    #[arg(long = "offer", value_parser = pair)]
    offers: Vec<(String, String)>,
    /// resistor, capacitor, inductor, ferrite_bead, diode, led,
    /// transistor, regulator, ic, crystal, connector, switch, fuse,
    /// jumper or other; "" for the one the prefix gives.
    #[arg(long)]
    category: Option<String>,
    /// Another maker's part it may be bought as: MAKER:MPN; repeat for
    /// more. One with a part number already listed replaces it.
    #[arg(long = "alternate", value_name = "MAKER:MPN")]
    alternates: Vec<String>,
    /// Take the alternate of this part number off; repeat for more.
    #[arg(long = "remove-alternate", value_name = "MPN")]
    remove_alternates: Vec<String>,
    /// An offer for an alternate: its part number, then supplier=sku;
    /// repeat for more.
    #[arg(long = "alternate-offer", num_args = 2, value_names = ["MPN", "SUPPLIER=SKU"])]
    alternate_offers: Vec<String>,
    /// A footprint (<id>, or lib/<alias>/footprint/<id>), pins mapped to
    /// the pads of their numbers; repeat for more, the default first.
    /// Replaces the list.
    #[arg(long = "footprint")]
    footprint: Vec<String>,
    /// The whole footprint list as JSON, with pin maps.
    /// @FILE reads it from FILE, - from stdin.
    #[arg(long, value_name = "JSON", conflicts_with = "footprint")]
    footprints: Option<String>,
    /// Its jumper as JSON (ryueda 16.E): {"kind": "solder"|"wire"|"header",
    /// "default": "open"|"bridged", "groups": [["1", "2"]]}; null takes it
    /// off. @FILE reads it from FILE, - from stdin.
    #[arg(long)]
    jumper: Option<String>,
    /// A pin's I/O data, PIN=FIELD:VALUE,… (domain, tolerant, vih, vil,
    /// voh, role); repeat for more. A field with no value takes it off.
    #[arg(long = "pin-data", value_name = "PIN=FIELD:VALUE,…")]
    pin_data: Vec<String>,
    /// A pin whose I/O data to take off; repeat for more.
    #[arg(long = "unset-pin-data", value_name = "PIN")]
    unset_pin_data: Vec<String>,
    /// Placed for its copper alone and never bought (Tag-Connect pads,
    /// test pads, fiducials): no BOM line, no sourcing finding.
    #[arg(long = "footprint-only", value_name = "true|false")]
    footprint_only: Option<bool>,
    /// An assembly correction (ryueda 23.F): FORM=ANGLE, the quarter
    /// turn that form's service adds (jlc=270deg), overriding the
    /// footprint's; FORM= takes it off. Repeat for more.
    #[arg(long = "assembly-rotation", value_name = "FORM=ANGLE")]
    assembly_rotation: Vec<String>,
}

/// `--assembly-rotation` texts as `CompFields`' `assembly`: `FORM=ANGLE`,
/// `FORM=` for null (ryueda 23.F).
fn assembly_arg(given: &[String]) -> Result<Option<serde_json::Map<String, Value>>> {
    let mut out = serde_json::Map::new();
    for g in given {
        let Some((form, angle)) = g.split_once('=') else {
            return Err(Error::new(
                Code::InvalidParam,
                format!("--assembly-rotation {g:?} isn't FORM=ANGLE (a preset's assembly form, as in FORM=270deg)"),
            )
            .with("param", "assembly-rotation"));
        };
        let v = if angle.is_empty() {
            Value::Null
        } else {
            Value::String(angle.to_owned())
        };
        out.insert(form.to_owned(), v);
    }
    Ok((!out.is_empty()).then_some(out))
}

/// `--pin-data` texts and `--unset-pin-data` pins as `CompFields`'
/// `pin_data` (ryueda 18.E).
fn pin_data_arg(
    set: &[String],
    unset: &[String],
) -> Result<Option<serde_json::Map<String, Value>>> {
    const FIELDS: [&str; 6] = ["domain", "tolerant", "vih", "vil", "voh", "role"];
    let mut out = serde_json::Map::new();
    for text in set {
        let usage = || {
            Error::new(
                Code::Usage,
                format!(
                    "--pin-data is PIN=FIELD:VALUE,… ({}), not {text:?}",
                    FIELDS.join(", ")
                ),
            )
        };
        let (pin, rest) = text
            .split_once('=')
            .filter(|(p, _)| !p.trim().is_empty())
            .ok_or_else(usage)?;
        let entry = out
            .entry(pin.trim().to_owned())
            .or_insert_with(|| Value::Object(serde_json::Map::new()));
        if !entry.is_object() {
            *entry = Value::Object(serde_json::Map::new());
        }
        for part in rest.split(',') {
            let (field, value) = part.split_once(':').unwrap_or((part, ""));
            let field = field.trim();
            if !FIELDS.contains(&field) {
                return Err(usage());
            }
            let value = value.trim();
            entry[field] = if value.is_empty() {
                Value::Null
            } else {
                json!(value)
            };
        }
    }
    for pin in unset {
        out.insert(pin.clone(), Value::Null);
    }
    Ok((!out.is_empty()).then_some(out))
}

impl CompArgs {
    fn fields(&self) -> Result<ryueda::libcmd::CompFields> {
        let mut params = serde_json::Map::new();
        for (k, v) in &self.params {
            params.insert(k.clone(), json!(v));
        }
        for k in &self.unset {
            params.insert(k.clone(), Value::Null);
        }
        let footprints = match (&self.footprints, self.footprint.is_empty()) {
            (Some(text), _) => Some(json_typed::<Vec<ryueda::libcmd::FootprintArg>>(
                "--footprints",
                "/footprints",
                text,
            )?),
            (None, false) => Some(
                self.footprint
                    .iter()
                    .map(|f| ryueda::libcmd::FootprintArg {
                        footprint: f.clone(),
                        pins: Default::default(),
                    })
                    .collect(),
            ),
            (None, true) => None,
        };
        let jumper =
            match &self.jumper {
                None => None,
                Some(text) => {
                    let text = json_text(text)
                        .map_err(|e| Error::new(Code::Usage, format!("--jumper: {e}")))?;
                    Some(serde_json::from_str::<Value>(&text).map_err(|e| {
                        Error::new(Code::Usage, format!("--jumper isn't JSON: {e}"))
                    })?)
                }
            };
        let alternates = self
            .alternates
            .iter()
            .map(|t| {
                let (maker, mpn) = t
                    .split_once(':')
                    .filter(|(a, b)| !a.trim().is_empty() && !b.trim().is_empty())
                    .ok_or_else(|| {
                        Error::new(Code::Usage, format!("--alternate is MAKER:MPN, not {t:?}"))
                    })?;
                Ok(ryueda::libcomp::Alternate {
                    manufacturer: maker.trim().to_owned(),
                    mpn: mpn.trim().to_owned(),
                    offers: Vec::new(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let alternate_offers = self
            .alternate_offers
            .chunks(2)
            .map(|pair| {
                let (supplier, sku) = pair[1].split_once('=').ok_or_else(|| {
                    Error::new(
                        Code::Usage,
                        format!(
                            "--alternate-offer's offer is supplier=sku, not {:?}",
                            pair[1]
                        ),
                    )
                })?;
                Ok(ryueda::libcmd::AlternateOffer {
                    mpn: pair[0].clone(),
                    supplier: supplier.to_owned(),
                    sku: sku.to_owned(),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(ryueda::libcmd::CompFields {
            from: self.from.clone(),
            symbol: self.symbol.clone(),
            prefix: self.prefix.clone(),
            value: self.value.clone(),
            description: self.description.clone(),
            datasheet: self.datasheet.clone(),
            maker_datasheet: self.maker_datasheet.clone(),
            parameters: (!params.is_empty()).then_some(params),
            manufacturer: self.manufacturer.clone(),
            mpn: self.mpn.clone(),
            offers: (!self.offers.is_empty()).then(|| {
                self.offers
                    .iter()
                    .map(|(supplier, sku)| ryueda::libcomp::Offer {
                        supplier: supplier.clone(),
                        sku: sku.clone(),
                    })
                    .collect()
            }),
            footprints,
            category: self.category.clone(),
            alternates: None,
            remove_alternates: (!self.remove_alternates.is_empty())
                .then(|| self.remove_alternates.clone()),
            add_alternates: (!alternates.is_empty()).then_some(alternates),
            alternate_offers: (!alternate_offers.is_empty()).then_some(alternate_offers),
            jumper,
            pin_data: pin_data_arg(&self.pin_data, &self.unset_pin_data)?,
            footprint_only: self.footprint_only,
            assembly: assembly_arg(&self.assembly_rotation)?,
        })
    }
}

#[derive(Subcommand)]
// Configure's flags, parsed once per run.
#[allow(clippy::large_enum_variant)]
enum PdmCmd {
    /// Write the default settings to ryupdm.json (keeps any it has).
    Init,
    /// Give a copied project an ID of its own (a fork): its records under
    /// the old ID are read as the upstream's history, and its own labels
    /// continue past them.
    NewId {
        #[command(flatten)]
        expect: Expect,
    },
    /// The settings, with their defaults filled in, and the PDM revision.
    Config,
    /// Change the settings; what isn't given stays.
    Configure {
        /// How revisions are labelled: letters (A, B, ...), numeric (1, 2,
        /// ...) or numeric2 (01, 02, ...). Fixed once any part is released.
        #[arg(long)]
        revisions: Option<String>,
        /// The branch whose history makes releases official.
        #[arg(long, value_name = "BRANCH")]
        release_branch: Option<String>,
        /// The pattern every part number must match whole (Rust regex
        /// syntax), or "" for none.
        #[arg(long, value_name = "REGEX")]
        pattern: Option<String>,
        /// Declare a custom property:
        /// pitch='{"type":"quantity","dim":"length"}'. Types: string,
        /// text, integer, number, quantity (with "dim"), boolean, enum
        /// (with "values"); "required" (false) and "revising" (true) are
        /// optional.
        /// NAME=@FILE and NAME=- read the JSON from FILE or stdin.
        #[arg(long = "property", value_name = "NAME=JSON")]
        properties: Vec<String>,
        /// Remove a custom property's declaration.
        #[arg(long = "remove-property", value_name = "NAME")]
        remove: Vec<String>,
        /// Who must approve releases, as ryupdm.json holds it:
        /// '{"rules":[{"count":1,"from":["alice","bob"],"parts":["*"]}]}'.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with = "no_approvals")]
        approvals: Option<String>,
        /// Remove the approval rules.
        #[arg(long)]
        no_approvals: bool,
        /// What the hosted review service does about newer releases of
        /// other projects' parts this project places: none (show a notice)
        /// or pr (also open a pull request moving to them).
        #[arg(long, value_name = "none|pr")]
        bump: Option<String>,
        /// Write even if parts' properties stop fitting the settings.
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Args)]
struct BomShow {
    /// The design: the project's only one if left out.
    design: Option<String>,
    /// A Git revision (main, HEAD~2, a hash), or label:<L> for the
    /// design's release L: the working files by default.
    #[arg(long, value_name = "REV")]
    rev: Option<String>,
    /// Lines by block occurrence (<design>:<instance path>).
    #[arg(long)]
    by_block: bool,
    /// Quantities times parts.json's build_quantity.
    #[arg(long)]
    build: bool,
    /// json (the default) or csv.
    #[arg(long)]
    format: Option<String>,
    /// Write the CSV to this file (implies --format csv).
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
}

#[derive(Subcommand)]
enum BomCmd {
    /// What changed in a design's BOM between two revisions: lines added,
    /// removed and changed (revision, quantity, designators, value,
    /// footprint, maker and part number, alternates, properties).
    Diff {
        design: Option<String>,
        /// The revision to compare from: HEAD by default.
        #[arg(long, value_name = "REV")]
        from: Option<String>,
        /// The revision to compare to: working by default.
        #[arg(long, value_name = "REV")]
        to: Option<String>,
    },
}

#[derive(Subcommand)]
enum ReleaseCmd {
    /// Write the record of each part's next revision (a design's in a
    /// design project, a library component's in a library project): its
    /// content hash, revising properties and results. A proposal until the
    /// release branch holds it; nothing is committed.
    Propose {
        parts: Vec<String>,
        /// Every part in work or modified; those not ready are listed with
        /// their problems.
        #[arg(long)]
        all: bool,
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        /// Write nothing: say the label each would take and every reason it
        /// would be refused.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Write an obsolete record for a part's latest official revision.
    Obsolete {
        part: String,
        label: String,
        #[arg(long, value_name = "TEXT")]
        note: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Every release record (or one part's): official at which commit or
    /// still proposed, its tag, and each part's state.
    List { part: Option<String> },
    /// Check every record against the parts, the release branch and the
    /// tags; fails (exit 1) on any error.
    Check {
        /// Also work official releases' netlists and ERC out again and
        /// compare.
        #[arg(long)]
        results: bool,
    },
    /// Create the local tag ryupdm/<part>/<label> of every official
    /// release that has none, and move those that point elsewhere.
    /// Nothing is pushed or deleted.
    Sync,
    /// Build a board's or a design's official release's package (design
    /// 1035) from its official commit alone: a board's fab files and
    /// renders, a design's BOM, assembly files and schematic, with the
    /// record and a manifest of every file's hash, as one deterministic
    /// zip. `release package verify` checks one someone was sent.
    #[command(args_conflicts_with_subcommands = true, subcommand_negates_reqs = true)]
    Package {
        #[command(subcommand)]
        cmd: Option<PackageCmd>,
        #[command(flatten)]
        args: PackageArgs,
    },
}

#[derive(clap::Args)]
struct PackageArgs {
    /// The board or design.
    #[arg(required = true)]
    part: Option<String>,
    /// The release; the part's latest official one if left out.
    #[arg(long)]
    label: Option<String>,
    /// The zip to write, or a folder (one that exists, or a path ending
    /// in /) to write the package's files into, outside the project;
    /// <number>-<label>.zip here if left out.
    #[arg(long, value_name = "FILE.zip|DIR/", conflicts_with = "into")]
    out: Option<std::path::PathBuf>,
    /// A folder to write the zip into, under its own name.
    #[arg(long, value_name = "DIR")]
    into: Option<std::path::PathBuf>,
    /// The formats, comma-separated (bom, render, fab, assembly,
    /// schematic), instead of the project's packages.formats.
    #[arg(long, value_delimiter = ',')]
    formats: Option<Vec<String>>,
    /// Build each of a design's boards' packages too, for their hashes.
    #[arg(long)]
    with_children: bool,
    #[command(flatten)]
    long: LongArgs,
}

#[derive(Subcommand)]
enum PackageCmd {
    /// Check a package someone was sent against this clone, offline:
    /// every file against the manifest, the manifest against the
    /// release, and the package tag ryupdm/<part>/<label>.package when
    /// fetched. Fails (exit 1) when it doesn't verify.
    Verify {
        file: std::path::PathBuf,
        /// Also build it again and compare the bytes (needs the ryueda
        /// that built it).
        #[arg(long)]
        rebuild: bool,
        #[command(flatten)]
        long: LongArgs,
    },
}

#[derive(Subcommand)]
enum PropsCmd {
    /// Every PDM property of a part, set or not, with where its value
    /// comes from (properties/ or the part's own file) and its faults.
    Show { part: String },
    /// Set PDM properties: number=100-0042 description="10k 0402"; NAME=
    /// clears one. Values are read as each property's type.
    Set {
        part: String,
        #[arg(value_name = "NAME=VALUE", value_parser = pair, required = true)]
        values: Vec<(String, String)>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum PartsCmd {
    /// Parts by category and conditions: name=value, name>=value,
    /// name<=value or name~text, each name in the part vocabulary; and the
    /// text fields, without regard to case: mpn=, mpn~ and mpn^ (starts
    /// with), manufacturer= and manufacturer~, description~.
    Search {
        /// A category first if wanted (capacitor), then conditions.
        terms: Vec<String>,
        /// Where to search, in order: library (the default), a catalogue
        /// (jlc) or a distributor (digikey, called live with your keys).
        /// Repeat for more.
        #[arg(long = "in", value_name = "SOURCE")]
        sources: Vec<String>,
        /// At least this many in stock.
        #[arg(long)]
        stock: Option<u64>,
        /// JLC Basic (or Preferred) parts only.
        #[arg(long)]
        basic: bool,
        /// How many results (20 by default, 1000 at most).
        #[arg(long)]
        limit: Option<usize>,
        /// Search with this component's category and parameters: <id>,
        /// lib/<alias>/libcomp/<id>, or a placed <block>/<component>.
        #[arg(long)]
        like: Option<String>,
        /// Stay off the network: distributors are left out.
        #[arg(long)]
        offline: bool,
        #[command(flatten)]
        long: LongArgs,
    },
    /// The records a key names: <source>:<key> (lcsc:C1525,
    /// digikey:311-1338-1-ND), mpn:<part number> for every source, or
    /// library:<reference>. A distributor is called when this machine
    /// keeps no record of the key.
    Show {
        key: String,
        /// Call distributors again; say how to refresh a catalogue.
        #[arg(long)]
        refresh: bool,
        /// Stay off the network: only what this machine keeps.
        #[arg(long)]
        offline: bool,
        #[command(flatten)]
        long: LongArgs,
    },
    /// Keep a distributor's keys on this machine, owner-only, beside the
    /// preferences: its key values on stdin, one a line, in its order
    /// (digikey: client ID, then client secret). Never in a project.
    Login {
        /// The distributor (`ryueda parts sources` lists them).
        distributor: String,
    },
    /// Forget a distributor's keys kept on this machine.
    Logout { distributor: String },
    /// The project's sourcing (parts.json): the assembly house, how many
    /// boards a build makes, the sources searches ask, supply findings'
    /// severities. Nothing given shows it.
    Configure {
        /// jlcpcb, or none.
        #[arg(long)]
        assembly: Option<String>,
        /// Boards a build makes (1 or more), or default.
        #[arg(long)]
        build_quantity: Option<String>,
        /// A source a search without --in asks, in order; repeat for
        /// more. Replaces the list.
        #[arg(long = "source", conflicts_with = "no_sources")]
        sources: Vec<String>,
        /// Searches without --in ask the library alone again.
        #[arg(long)]
        no_sources: bool,
        /// CODE=error|warning|off|default for a supply finding; repeat
        /// for more.
        #[arg(long, value_parser = pair)]
        severity: Vec<(String, String)>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Sync each catalogue the placed parts' offers draw on that is
    /// missing or older than parts.max_age, and fetch again each
    /// distributor's record of their offers this machine doesn't keep
    /// (every one with --force): a long request, as sync is.
    Refresh {
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        long: LongArgs,
    },
    /// Every source of parts, and each catalogue's state on this machine:
    /// when it was synced, how many parts, whether it is stale.
    Sources,
    /// Download a catalogue into this machine's parts cache, replacing
    /// the one there once it is whole. A long request: --token names it
    /// for `ryueda cancel`, --progress prints its progress on stderr. The
    /// cache is `parts` in ryueda's cache folder (`ryueda parts sources`
    /// answers its path); RYUEDA_CACHE_DIR moves that folder.
    Sync {
        /// The catalogue's name (`ryueda parts sources` lists them).
        source: String,
        #[command(flatten)]
        long: LongArgs,
    },
}

/// What a long request takes.
#[derive(Args)]
struct LongArgs {
    /// A name for `ryueda cancel` (one is made when left out).
    #[arg(long)]
    token: Option<String>,
    /// Print progress on stderr as it goes.
    #[arg(long)]
    progress: bool,
}

#[derive(Subcommand)]
enum LibcompCmd {
    /// A library component in this project's library, its ID made from
    /// its name unless given.
    Create {
        name: String,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        fields: CompArgs,
        /// With --from, make these too from KiCad's libraries (an install,
        /// else `parts sync kicad`): symbol, footprint, model, comma
        /// separated; all three by default, none for the component alone.
        /// The answer's needs_review lists what a person must still check.
        #[arg(
            long,
            value_delimiter = ',',
            value_name = "symbol,footprint,model|none",
            requires = "from"
        )]
        with: Option<Vec<String>>,
        /// With --from, the part's pins from its datasheet, a JSON or CSV
        /// table (number, name, type, and optional group, side, unit), for
        /// a part KiCad has no symbol for: `number,name,type,side`, then
        /// `2,VIN,power_in,left`, a row a pin. `ryueda docs
        /// ryueda-parts/footprints-and-symbols` shows a whole one.
        #[arg(long, value_name = "FILE", requires = "from")]
        pins: Option<PathBuf>,
        /// Write a part made with --from even with library errors or
        /// symbol lint findings.
        #[arg(long, requires = "from")]
        allow_findings: bool,
        /// Show what --from would make, writing nothing.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        expect: Expect,
        #[command(flatten)]
        long: LongArgs,
    },
    /// Replace the fields given.
    Edit {
        libcomp: String,
        #[command(flatten)]
        fields: CompArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// A library component (<id>, or lib/<alias>/libcomp/<id>) with its
    /// faults.
    Show {
        libcomp: String,
        #[command(flatten)]
        rev: Rev,
    },
    /// A library's components (this project's by default).
    List {
        #[arg(long)]
        library: Option<String>,
    },
    /// The datasheet to read (ryueda 19.E): the maker's, else the
    /// distributor's, of a library component (<id>,
    /// lib/<alias>/libcomp/<id>) or a placed one (<block>/<component>).
    Datasheet {
        libcomp: String,
        /// Open it in the browser too.
        #[arg(long)]
        open: bool,
    },
    /// Delete a library component.
    Delete {
        libcomp: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// A component's simulation model (ryueda 12).
    Sim {
        #[command(subcommand)]
        cmd: LibcompSimCmd,
    },
    /// Its S-parameters in a channel (ryueda 12.D): a Touchstone file in
    /// library/touchstone/ and which pin and side each port is at.
    Si {
        #[command(subcommand)]
        cmd: LibcompSiCmd,
    },
}

#[derive(Subcommand)]
enum SimCmd {
    /// SPICE model files in library/spice/.
    Model {
        #[command(subcommand)]
        cmd: SimModelCmd,
    },
    /// The project's testbenches (sims/<id>.json): each's design,
    /// analyses, measures and faults.
    List {
        #[command(flatten)]
        rev: Rev,
    },
    /// A testbench's document and faults, by ID or name.
    Show {
        sim: String,
        #[command(flatten)]
        rev: Rev,
    },
    /// The design's nets as a testbench writes them (sda, rail:gnd): each
    /// with its name, whether it is a rail and its voltage, whether it is
    /// ground, and the parts a testbench leaves out that touch it.
    Nets {
        /// The design, by ID or name; the only one when left out.
        design: Option<String>,
        /// A block occurrence's instance path (s1): only its nets.
        #[arg(long)]
        scope: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// A testbench of a design: sources, loads, model files, analyses
    /// (op, dc, ac, tran), probes and measures with limits, given as ops.
    /// Net references are the netlist's (sda, rail:gnd, s1/port:sda);
    /// values carry their units (3.3 V, 10 ns, 50 pF). --help lists every
    /// op, field and measure.
    #[command(after_long_help = ryueda::sim::bench::OPS_HELP)]
    Create {
        name: String,
        /// The design, by ID or name; the only one when left out.
        #[arg(long)]
        design: Option<String>,
        /// The net that is the circuit's ground (rail:gnd): never guessed.
        #[arg(long)]
        ground: String,
        /// A block occurrence to simulate alone, by instance path (s1).
        #[arg(long)]
        scope: Option<String>,
        /// The testbench's ID; a random one when left out.
        #[arg(long)]
        id: Option<String>,
        /// A JSON list of ops: {"op": "add", "source": "v1", "kind": "v",
        /// "at": ["sda", "rail:gnd"], "dc": "3.3 V"}, {"op": "add",
        /// "analysis": "tran", "kind": "tran", "stop": "20 us"}, {"op":
        /// "add", "probe": "sda", "net": "sda"}, {"op": "add", "measure":
        /// "rise", "of": "sda", "what": "rise_time", "analysis": "tran",
        /// "unit": "ns", "limits": {"max": 1000}}, ... A rise_time's or
        /// fall_time's low and high are both bare numbers, fractions of
        /// the window's range from its least to its greatest value (0.1
        /// and 0.9 when absent), or both levels with units, absolute
        /// ("0.99 V", "2.31 V": I2C's 30 % and 70 % of a 3.3 V VDD).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Apply ops to a testbench in order, all or nothing: add, remove or
    /// set a source, load, probe, measure, analysis or model; set without
    /// one changes name, ground, scope or limits; null removes a field.
    /// --help lists every op, field and measure.
    #[command(after_long_help = ryueda::sim::bench::OPS_HELP)]
    Edit {
        sim: String,
        /// A new name.
        #[arg(long)]
        name: Option<String>,
        /// A JSON list of ops, as sim create takes them. A rise_time's or
        /// fall_time's low and high are both bare numbers, fractions of
        /// the window's range from its least to its greatest value, or
        /// both levels with units, absolute ("0.99 V").
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", default_value = "[]")]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a testbench.
    Delete {
        sim: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Run a testbench: its design's parts with their models (R, C and L
    /// without one inferred from their values), its sources, loads and
    /// analyses. Answers each analysis's points and probes, each
    /// measure's value and verdict, the findings (sim_measure, sim_failed,
    /// sim_model_missing) and whether it passed, every part reached with
    /// how it simulates (bound, inferred, excluded, missing) and the value
    /// or model it runs with, the parts inferred, excluded and left out
    /// apart too, and the warnings. --brief answers only each measure's
    /// value and verdict, the findings and whether it passed: no vectors,
    /// no parts lists, no warnings. Still answered when brief, since each
    /// says what was run: an automatic stop's `stopped` and `stopped_at`,
    /// the `ties`, and a measure's `suggest`.
    Run {
        sim: String,
        /// Write each analysis's <analysis>.csv, .json, .svg and .png
        /// into DIR (made when missing), and list them.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
        /// For each failing rise_time, fall_time, delay or settling
        /// measure, the one resistor (else capacitor) on its net and the
        /// nearest E24 value that passes, verified by re-running (at most
        /// eight runs each).
        #[arg(long)]
        suggest: bool,
        #[command(flatten)]
        long: LongArgs,
    },
    /// The SPICE text a run of the testbench runs, its model files
    /// included by absolute paths, for another simulator (ngspice -b).
    Netlist {
        sim: String,
        /// Write the text to FILE rather than into the answer.
        #[arg(long)]
        out: Option<PathBuf>,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum SimModelCmd {
    /// What each SPICE file defines (subcircuits and their ports, models
    /// and whether ryueda simulates them), includes and lacks. FILE is a
    /// name, or lib/<alias>/spice/<name>; every file of the library
    /// without it.
    Check {
        file: Option<String>,
        #[arg(long)]
        library: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum LibcompSiCmd {
    /// Bind a Touchstone file: FILE its name in library/touchstone/
    /// (usb_c.s4p), --port PIN:SIDE for each of its ports in order (repeat),
    /// SIDE a (away from the board's path: a connector's cable) or b
    /// (toward it, at the pin's pad). A part in a channel has as many ports
    /// facing each side.
    Set {
        libcomp: String,
        file: String,
        #[arg(long = "port", required = true)]
        ports: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove the binding.
    Clear {
        libcomp: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum LibcompSimCmd {
    /// Bind a model: a built-in (r, c, l, v, i, d; its value the
    /// component's), a SPICE model in library/spice/ (--model FILE:NAME),
    /// or --exclude. --pins lists symbol pins in the model's node order
    /// (r c l v i: + -; d: A K; a subcircuit: its ports); left out, the
    /// symbol's pins in order when their count fits.
    Set {
        libcomp: String,
        #[arg(long)]
        builtin: Option<String>,
        #[arg(long, value_name = "FILE:NAME")]
        model: Option<String>,
        #[arg(long)]
        exclude: bool,
        #[arg(long, value_delimiter = ',')]
        pins: Option<Vec<String>>,
        /// A model parameter, NAME=VALUE (repeat).
        #[arg(long = "param", value_parser = pair)]
        params: Vec<(String, String)>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove the binding.
    Clear {
        libcomp: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// The binding: its model's nodes, the pins on them, the files it
    /// reaches, and its faults.
    Show {
        libcomp: String,
        #[command(flatten)]
        rev: Rev,
    },
}

/// A net's or rail's intent; an empty value clears a field.
#[derive(Args)]
struct IntentFlags {
    /// A net class, by ID or name.
    #[arg(long)]
    class: Option<String>,
    /// "3.3 V"
    #[arg(long)]
    voltage: Option<String>,
    /// "500 mA"
    #[arg(long)]
    current: Option<String>,
    /// "90 Ohm"
    #[arg(long)]
    impedance: Option<String>,
}

impl IntentFlags {
    fn args(&self) -> ryueda::topcmd::IntentArgs {
        ryueda::topcmd::IntentArgs {
            class: self.class.clone(),
            voltage: self.voltage.clone(),
            current: self.current.clone(),
            impedance: self.impedance.clone(),
        }
    }
}

// Parsed once per run, as `Command` is.
#[allow(clippy::large_enum_variant)]
#[derive(Subcommand)]
enum BlockCmd {
    /// A block, its ID random unless given.
    Create {
        name: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Rename a block, and add, change or remove its ports and buses.
    Edit {
        block: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        /// NAME:DIRECTION (in, out, bidirectional, power, passive); repeat
        /// for more. A NAME in bus notation (`D[0..7]:bidirectional`) is a
        /// bus port, making its bus and member nets; NAME:harness=HARNESS a
        /// harness port of one of the block's harnesses.
        #[arg(long = "add-port", value_name = "NAME:DIRECTION")]
        add_port: Vec<String>,
        /// PORT=NAME
        #[arg(long = "rename-port", value_parser = pair)]
        rename_port: Vec<(String, String)>,
        /// PORT=DIRECTION
        #[arg(long = "port-direction", value_parser = pair)]
        port_direction: Vec<(String, String)>,
        /// PORT=VOLTAGE ("3.3 V"; empty clears it): what the block expects
        /// on the port.
        #[arg(long = "port-voltage", value_parser = pair)]
        port_voltage: Vec<(String, String)>,
        #[arg(long = "remove-port", value_name = "PORT")]
        remove_port: Vec<String>,
        /// NAME=NET,NET,..., or a bus in notation (`D[0..7]`, `{SDA SCL}`,
        /// `I2C{SDA SCL}`): the block's nets of those names, and nets made
        /// for the others.
        #[arg(long = "add-bus", value_name = "NAME=NET,...|NOTATION")]
        add_bus: Vec<String>,
        /// BUS=NET,NET,...: the bus's whole list.
        #[arg(long = "bus-nets", value_parser = pair)]
        bus_nets: Vec<(String, String)>,
        /// BUS=NAME
        #[arg(long = "rename-bus", value_parser = pair)]
        rename_bus: Vec<(String, String)>,
        #[arg(long = "remove-bus", value_name = "BUS")]
        remove_bus: Vec<String>,
        /// NAME=TYPE: a harness of a harness type (`spi`, `<alias>/spi`),
        /// each leaf a net made `NAME.<leaf>` unless --bind names one.
        #[arg(long = "add-harness", value_parser = pair, value_name = "NAME=TYPE")]
        add_harness: Vec<(String, String)>,
        /// LEAF=NET (`SPI.SCK=SCLK`): the block's net a leaf of the one
        /// harness --add-harness adds is.
        #[arg(long = "bind", value_parser = pair, value_name = "LEAF=NET")]
        bind: Vec<(String, String)>,
        /// HARNESS: a harness no port carries; its nets stay.
        #[arg(long = "remove-harness", value_name = "HARNESS")]
        remove_harness: Vec<String>,
        #[command(flatten)]
        properties: PropertyFlags,
        #[command(flatten)]
        expect: Expect,
    },
    /// A block with what it holds, its faults and its revision.
    Show {
        block: String,
        #[command(flatten)]
        rev: Rev,
    },
    List,
    /// Delete a block no instance places and no design is rooted on.
    Delete {
        block: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum RailCmd {
    /// A rail, its ID random unless given.
    Add {
        name: String,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        intent: IntentFlags,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a rail's name or intent.
    Edit {
        /// By ID or name.
        rail: String,
        #[arg(long)]
        name: Option<String>,
        #[command(flatten)]
        intent: IntentFlags,
        /// A new ID for the rail, renamed everywhere it is named: pins,
        /// ports, layouts' power ports, every board's tracks, vias, pours,
        /// channels and waivers, sims, review records, comments, the style
        /// and ERC waivers (one change, one undo).
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a rail no pin, port or board item names, or reassign what
    /// does.
    Delete {
        rail: String,
        /// Move everything on the rail (pins, ports, tracks, vias, pours,
        /// channels, power ports) to TARGET first: a rail (rail:<name>)
        /// or a net of the one block that uses it (<block>/<net>).
        #[arg(long, value_name = "TARGET")]
        reassign: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    List,
}

#[derive(Subcommand)]
enum ClassCmd {
    /// A net class, its ID random unless given.
    Add {
        name: String,
        #[arg(long)]
        id: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a net class's name or description.
    Edit {
        class: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        description: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a class no net or rail names.
    Delete {
        class: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// The classes; with --members, each class's nets
    /// (`<block>/<net>`) and rails (`rail/<id>`).
    List {
        #[arg(long)]
        members: bool,
    },
}

#[derive(Subcommand)]
enum PresetCmd {
    /// The built-in presets and the project's own, with the boards using each.
    List,
    /// A preset's document.
    Show { name: String },
    /// The fab's published builds a preset offers, each with its layers and
    /// where it was read: `board edit --stackup template:<ID>` takes one.
    Stackups { name: String },
    /// A project preset copied from another: presets/<NAME>.json.
    Create {
        name: String,
        #[arg(long)]
        from: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Set fields of a project preset: KEY=VALUE, *_nm values lengths (mask_bridge_nm among them), blind_vias true or false, via_in_pad none, filled_capped or plain (what the fab makes of a via in a pad), the rest JSON (stackup, assembly): the text, @FILE (stackup=@stackup.json), or - for stdin.
    Edit {
        name: String,
        #[arg(required = true, value_name = "KEY=VALUE")]
        set: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a project preset no board uses.
    Delete {
        name: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum RulesCmd {
    /// The rules as written and as resolved, each value with where it came from.
    /// --builtin adds the rules ryueda adds of its own (rule:ryueda-fine-pitch).
    Show {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        builtin: bool,
    },
    /// Set rules: KEY=VALUE (clearance, track_width, via=DRILL,DIAMETER, hole_clearance, edge_clearance, courtyard_clearance, placement_grid, pour.clearance, pour.min_width, pour.thermal_gap, pour.thermal_spoke, pair.gap, pair.width, pair.uncoupled_max, pair.skew_max, pair.via_pitch, length.min, length.max, length.match, tune.amplitude, tune.spacing, layer.<L>.track_width, layer.<L>.pair.gap, layer.<L>.pair.width, layer.<top|bottom>.fanout.<field>, pi.sources, pi.loads, pi.drop_max, pi.rise_max, pi.temperature, pi.decoupling_loop_max, fanout.direction, fanout.stub_max, fanout.pads), lengths; impedance_tolerance and pi.drop_max as 10% or ppm; pi.rise_max and pi.temperature in °C; pi.sources and pi.loads as REF/PAD lists (a load REF/PAD=CURRENT). clearance_by.<A>/<B> and same_net.<A>/<B> take two kinds (track, smd_pad, th_pad, via, pour, graphic; same_net: smd_pad/smd_pad, smd_pad/track, smd_pad/via, th_pad/via, track/via, via/via); via_in_pad=forbidden|filled|allowed. mask.expansion, paste.margin and mask_sliver_min are lengths (a negative change shrinks); mask.none and paste.none true|false; paste.ratio as -10% or ppm; via_mask=tented|untented|plugged|filled. silk_to_mask, silk_to_via, silk_to_silk, silk_to_edge, silk_text.height_min and silk_text.stroke_min are lengths; designator_orientation=two|four|any. connect.style=thermal|solid|none, connect.spokes=2|3|4, connect.angle=0|45, connect.spoke, connect.gap, plane_clearance, plane_neck_min and return_stitch_max are lengths; return_path=error|warning|off. acute_angle_min is an angle in degrees (30 or 30deg); copper_sliver_min, smd_to_corner and smd_to_plane_max are lengths; layer_pairs=FROM:TO,...; edge_clearance_by.<track|via|pad|pour|hole|silk> are lengths; smd_neck as 100% or ppm of the pad's narrower side; smd_entry.sides=any|ends|sides, smd_entry.corners=allow|forbid, smd_entry.angle=any|axis; neck=width=W,length=L (for the router). component_spacing is a length, or side=L,end=L,side_end=L[,vertical=L]; orientations=any or angles in degrees (0,90,180,270); polarised_same=true|false; sides=top|bottom|both; under_parts=allow|warn|forbid. length.delay_min, length.delay_max and length.delay_match are whole picoseconds (120 or 120ps); length.vias_match is true|false; pair.neck=gap=G,length=L; pair.phase_max is whole picoseconds. layers_allowed=L,...; via_styles=ID,DRILL,DIAMETER[,FROM-TO][,MASK] by semicolons; vias_max is a whole number; corners=any|45|90|arc[,setback=L|radius=L]; topology=shortest|daisy_chain|daisy_mid_driven|star|fly_by[;PAD,PAD...]; stub_max, exposed_max, via_stub_max, creepage and layer_clearance are lengths; routing_priority is a whole number, higher first (stored for the router, judged by nothing); parallel=GAP,LENGTH[,adjacent] by semicolons. testpoint_pads={\"all\":[{\"kind\":\"via\"},{\"net\":\"SWD*\"}]} (a query: what else is a test point); testpoint=size_min=L,spacing_min=L,to_part_min=L,to_edge_min=L,grid=L,sides=top|bottom|both,under_part=allow|forbid (any of them); testpoint_required=none|one|each_end; testpoint_max is a whole number. match_groups.<ID>={\"nets\":[...],\"pairs\":[...],\"tolerance_nm\":N,\"tolerance_ps\":N,\"vias_match\":true} is the board's (no --class): nets by pattern, pairs by either half's net. length.* are a class's: give --class; layer.* may be the board's or a class's (a class's first). With --class, that net class's.
    #[command(allow_missing_positional = true)]
    Set {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        class: Option<String>,
        #[arg(required = true, value_name = "KEY=VALUE")]
        set: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove rules by KEY, from the defaults or --class.
    #[command(allow_missing_positional = true)]
    Unset {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        class: Option<String>,
        #[arg(required = true, value_name = "KEY")]
        keys: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// The rules that apply to one item (a pad, track, via, hole such as `J11/@p5#hole` or `hole/<id>`, or net:NAME) or a pair, and where each came from.
    #[command(allow_missing_positional = true)]
    Explain {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true, num_args = 1..=2)]
        refs: Vec<String>,
    },
    /// Every rule kind with its unit, scopes, DRC codes and Altium, Allegro and KiCad names; and Altium's and Allegro's rule types, each covered, not applicable, or not covered yet with its issue.
    Kinds {
        #[arg(long, value_parser = ["altium", "allegro", "kicad"])]
        only: Option<String>,
    },
    /// Add a scoped rule: KEY=VALUE as `set` takes them, applying where --scope (a JSON query: {"net":"GND"}, {"class":"power"}, {"kind":"via"}, {"layer":["top"]}, {"part":"U1"}, {"footprint":"*0603*"}, {"all":[…]}, {"any":[…]}, {"not":…}, {"everything":true}) matches; with --scope2, a pair rule between items matching each (clearance, clearance_by.*, same_net.* only). The highest --priority wins, field by field, over classes and the defaults.
    Add {
        #[arg(skip)]
        board: Option<String>,
        #[arg(skip)]
        id: String,
        /// Where it applies: a JSON query, @FILE, or - for stdin.
        #[arg(long, value_name = "JSON")]
        scope: String,
        /// For a pair rule, the other item's query: JSON, @FILE, or - for stdin.
        #[arg(long, value_name = "JSON")]
        scope2: Option<String>,
        #[arg(long)]
        priority: i64,
        #[arg(long)]
        label: Option<String>,
        /// [BOARD] ID KEY=VALUE...: the board's ID, the project's only
        /// board when left out, the rule's ID, and its keys.
        #[arg(required = true, value_names = ["BOARD", "ID", "KEY=VALUE"], num_args = 1..)]
        words: Vec<String>,
        #[arg(skip)]
        set: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a scoped rule: its scope, scope2 (or --no-scope2), priority, label, keys set or --unset.
    Edit {
        #[arg(skip)]
        board: Option<String>,
        #[arg(skip)]
        id: String,
        /// A new scope: a JSON query, @FILE, or - for stdin.
        #[arg(long, value_name = "JSON")]
        scope: Option<String>,
        /// A new pair scope: a JSON query, @FILE, or - for stdin.
        #[arg(long, value_name = "JSON")]
        scope2: Option<String>,
        /// Make it a single-scope rule again.
        #[arg(long)]
        no_scope2: bool,
        #[arg(long)]
        priority: Option<i64>,
        #[arg(long)]
        label: Option<String>,
        /// [BOARD] ID [KEY=VALUE]...: the board's ID, the project's only
        /// board when left out, the rule's ID, and keys to set.
        #[arg(required = true, value_names = ["BOARD", "ID", "KEY=VALUE"], num_args = 1..)]
        words: Vec<String>,
        #[arg(skip)]
        set: Vec<String>,
        #[arg(long, value_name = "KEY")]
        unset: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove scoped rules by ID.
    #[command(allow_missing_positional = true)]
    Remove {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        ids: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A DRC code's severity on this board: CODE=error|warning|off, or CODE=default (net_short, net_open, net_claim_mismatch and board_footprint_unsupported can't change).
    #[command(allow_missing_positional = true)]
    Severity {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true, value_name = "CODE=LEVEL")]
        set: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum DesignCmd {
    /// A design over a root block, its ID random unless given.
    Create {
        name: String,
        /// The root block.
        #[arg(long)]
        root: String,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a design's name or root block.
    Edit {
        design: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        root: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a design.
    Delete {
        design: String,
        #[command(flatten)]
        expect: Expect,
    },
    List,
}

#[derive(Subcommand)]
enum BoardCmd {
    /// A board for a design, with the JLC 2-layer preset and an outline.
    Create {
        name: String,
        /// The design, by ID or name.
        #[arg(long)]
        design: String,
        /// A rectangle W,H, its lower left corner at the origin: x right, y up
        /// (lengths; bare numbers in the project's unit).
        #[arg(long, value_name = "W,H", conflicts_with = "outline")]
        rect: Option<String>,
        /// The outline as JSON: {start: [x, y], edges: [{type: line, to: [x, y]} |
        /// {type: arc, mid: [x, y], to: [x, y]}]}; integers are nanometres, strings
        /// lengths ("10 mm", or "10" in the project's unit).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with = "envelope")]
        outline: Option<String>,
        /// The board's shape from an envelope `ryucad envelope` wrote (ryueda 9.C):
        /// its outline, cutouts, holes and keepouts, MCAD's until detached.
        /// `ryucad envelope` is in ryucad v0.12.0 or later: running ryucad's
        /// installer again updates it.
        #[arg(long, value_name = "FILE", conflicts_with = "rect")]
        envelope: Option<PathBuf>,
        /// Copper layers (the preset's by default): N of the preset's copper
        /// with equal FR-4 between, filling its board thickness.
        #[arg(long, value_name = "N")]
        layers: Option<u32>,
        /// The fab preset: jlc-2l (the default), jlc-4l, or one of the
        /// project's (`ryueda preset list`).
        #[arg(long)]
        preset: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a board's name, outline, cutouts or stackup.
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        name: Option<String>,
        /// The outline as JSON, as `board create --outline` takes it.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        outline: Option<String>,
        /// A JSON list of contours; [] clears them.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        cutouts: Option<String>,
        /// Copper layers: N of the preset's copper with equal FR-4 between,
        /// filling its board thickness; 2 drops the board's own stackup.
        #[arg(long, value_name = "N", conflicts_with = "stackup")]
        layers: Option<u32>,
        /// The stackup as JSON: {layers: [{kind: copper, thickness_nm, role?:
        /// signal|plane|mixed, nets?} | {kind: dielectric, thickness_nm,
        /// form?: core|prepreg, material?, er_ppm?, loss_ppm?, er_at_hz?}],
        /// roughness_nm?, spans?: [{id, from, to, kind:
        /// through|blind|buried|micro, drill_nm?, diameter_nm?}], finish?,
        /// mask_colour?, silk_colour?, thickness_tolerance_ppm?}, top to
        /// bottom; integers are nanometres, strings lengths. loss_ppm is the
        /// loss tangent in millionths, er_at_hz the frequency εr and it were
        /// measured at (then the Djordjevic-Sarkar model), roughness_nm the
        /// copper's RMS roughness: what channels lose (board si run).
        /// template:<ID> takes a build the preset offers (preset stackups).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON|template:ID")]
        stackup: Option<String>,
        /// The board's preset (jlc-2l, jlc-4l or the project's own): its
        /// rules, capabilities and default stackup apply from now on; a
        /// board with its own stackup keeps it.
        #[arg(long)]
        preset: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a board and its placements.
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Place parts: REF --at X,Y [--rotation A] [--side bottom], or --ops for several (all or nothing).
    ///
    /// The board's frame is the outline's: x right, y up (a --rect board's
    /// lower left corner at 0,0). A placement puts the footprint's origin at
    /// X,Y and turns it counterclockwise about it, as seen from the top.
    Place {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// An occurrence reference (s1/u1) or a designator; required
        /// unless --ops.
        #[arg(value_name = "REF")]
        r#ref: Option<String>,
        /// X,Y (lengths; bare numbers in the project's unit). Re-placing a
        /// part keeps its constraints, group and designator place unless the
        /// request changes them, and its side unless --side is given (a part
        /// placed for the first time is on the top unless --side says
        /// bottom); without --at a placed part stays where it is, on its
        /// side, unless a constraint given doesn't hold there: then the
        /// legaliser moves it, its entry says moved_from and the answer's
        /// moved says from where to where. Parts placed by one request don't
        /// see each other's new places: place them in turn.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        at: Option<String>,
        /// Degrees counterclockwise.
        #[arg(long, allow_hyphen_values = true)]
        rotation: Option<String>,
        /// The side: top or bottom; a placed part keeps its own, a new one
        /// is on the top. A bottom part is its
        /// footprint mirrored about its own y axis, then turned by --rotation
        /// counterclockwise as seen from the top.
        #[arg(long)]
        side: Option<String>,
        /// Place near a pad or part (U1/7, U1): the legaliser finds the
        /// nearest free point of the placement grid when --at is absent,
        /// and the constraint is kept and checked on every write. The
        /// part's designator must stand clear there too: if it doesn't,
        /// it moves to the first clear site (legalised.designator), unless
        /// --ref-at placed it, when the spot is skipped.
        #[arg(long, value_name = "REF")]
        near: Option<String>,
        /// Place against a side of the board: left, right, top, bottom, any.
        #[arg(long, value_name = "SIDE")]
        edge: Option<String>,
        /// The distance --near or --edge allows (a length).
        #[arg(long, value_name = "LEN")]
        within: Option<String>,
        /// Keep the part on its side: a constraint.
        #[arg(long)]
        hold_side: bool,
        /// Remove the part's constraints.
        #[arg(long, conflicts_with_all = ["near", "edge", "hold_side"])]
        unconstrain: bool,
        /// Put the part in a group (a free name; `board group` moves it).
        #[arg(long)]
        group: Option<String>,
        /// Take the part out of its group.
        #[arg(long, conflicts_with = "group")]
        ungroup: bool,
        /// The designator's place relative to the part: DX,DY, in the part's
        /// frame: its origin, unturned and unmirrored (#1488), turned and
        /// mirrored with it (as the footprint's field is); --ref-rotation
        /// likewise.
        #[arg(long, value_name = "DX,DY", allow_hyphen_values = true)]
        ref_at: Option<String>,
        /// The designator's place on the board: X,Y, in board coordinates
        /// (where the part's place is), turned into the part's frame and
        /// stored as --ref-at is (#1488).
        #[arg(
            long,
            value_name = "X,Y",
            allow_hyphen_values = true,
            conflicts_with = "ref_at"
        )]
        ref_at_board: Option<String>,
        /// The designator's rotation relative to the part, degrees.
        #[arg(long, allow_hyphen_values = true)]
        ref_rotation: Option<String>,
        /// Hide the designator.
        #[arg(long)]
        ref_hide: bool,
        /// Show a hidden designator.
        #[arg(long, conflicts_with = "ref_hide")]
        ref_show: bool,
        /// Draw the designator mirrored in the part's frame (true) or not
        /// (false), over the footprint's; a bottom part's flip mirrors it
        /// again, so `false` on a bottom part reads mirrored from above (#1814).
        #[arg(long, value_name = "true|false")]
        ref_mirror: Option<bool>,
        /// JSON: [{ref, at?: [x, y], rotation?, side?, near?, edge?, within?,
        /// ref_at?: [dx, dy], ref_rotation?, ref_hide?, ref_show?, ref_mirror?,
        /// constraints?: [{near, within} | {edge, within} | {side}], group?,
        /// fields?: {reference?: {at?, rotation?, hidden?, size?, mirrored?}, value?: …}}],
        /// a field's at and rotation in the part's frame, turned and mirrored with it;
        /// fields.reference and fields.value merge key by key (at, rotation, size,
        /// hidden) over the placement's;
        /// integers are nanometres and every angle's integer millidegrees
        /// (rotation, ref_rotation: 90000); a string carries its unit
        /// ("1.5mm", "90 deg", or "90" in the project's unit and degrees),
        /// as find-site's ops write them.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["ref", "at", "rotation", "side", "near", "edge", "within", "hold_side", "unconstrain", "group", "ungroup", "ref_at", "ref_at_board", "ref_rotation", "ref_hide", "ref_show", "ref_mirror"])]
        ops: Option<String>,
        /// Where --near or --edge finds several places as near: the one
        /// that leaves the fewer lint points (tied, the default), always
        /// the first (nearest), or the fewest lint points of up to 8 no
        /// more than 1 mm farther (lint). The answer's
        /// legalised.preferred says when lint moved it, and from where.
        #[arg(long, value_name = "HOW", default_value = "tied",
              value_parser = ryueda::board::cmd::Prefer::parse)]
        prefer: ryueda::board::cmd::Prefer,
        #[command(flatten)]
        expect: Expect,
    },
    /// The board as PNG or SVG (by --out's extension, or --format).
    Render {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        out: PathBuf,
        /// Layers bottom first: copper.top, mask.top, paste.top, silk.top, fab.top,
        /// courtyard.top, their .bottom, keepout, drill (every hole, cut through
        /// what is drawn before it), outline; copper.in1 … on a board with inner
        /// layers; and any layer a drawing is on (drawings, comments, eco.1,
        /// eco.2, user.N). Each copper layer draws over itself, unasked: with
        /// --net the net's copper (<layer>:net), then the holes that span it
        /// (<layer>:holes), then its pads' and vias' edges (<layer>:edge), so a
        /// via in its own net's pour shows as its ring and its hole. Several by
        /// commas (copper.top,outline), or repeat --layer.
        #[arg(long = "layer", value_delimiter = ',')]
        layers: Vec<String>,
        /// top (the default) or bottom, seen from below.
        #[arg(long)]
        side: Option<String>,
        /// A net to highlight (sda, rail:gnd).
        #[arg(long)]
        net: Option<String>,
        /// X0,Y0,X1,Y1 (lengths; bare numbers in the project's unit).
        #[arg(long, allow_hyphen_values = true)]
        window: Option<String>,
        /// The long side in pixels (1600 by default).
        #[arg(long)]
        size: Option<u32>,
        /// svg or png.
        #[arg(long)]
        format: Option<String>,
        /// Draw the open nets' unrouted connections over the layers.
        #[arg(long)]
        ratsnest: bool,
        /// Mark each finding's place.
        #[arg(long)]
        findings: bool,
        /// Mark each open comment's and assumption's pins, numbered as
        /// `ryueda comments` numbers them.
        #[arg(long)]
        comments: bool,
        /// Draw the working board marked against this Git revision: what
        /// changed in the diff colours, gone and old places dashed.
        #[arg(long, value_name = "REV")]
        compare: Option<String>,
        /// Fit the board at this revision too (repeatable; working for the
        /// files on disk), so a before and an after line up. Not with
        /// --window.
        #[arg(long, value_name = "REV")]
        frame: Vec<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// Remove a part's placement.
    #[command(allow_missing_positional = true)]
    Unplace {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// An occurrence reference (s1/u1) or a designator.
        #[arg(value_name = "REF")]
        r#ref: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// The project's boards.
    List {
        #[command(flatten)]
        rev: Rev,
    },
    /// A board: its file, each occurrence's placement, with --pads every
    /// pad, with --pours every pour as filled, with --tracks every track
    /// (its corners in nm as `points`, their count as `point_count`, a
    /// path's arcs by their mids as `arcs`, and its ends) and with --vias
    /// every via.
    Show {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        pads: bool,
        #[arg(long)]
        pours: bool,
        #[arg(long)]
        tracks: bool,
        #[arg(long)]
        vias: bool,
        /// With --tracks: only the tracks with an end on this part's (C4)
        /// or pad's (C4/1) copper, as you'd delete them to re-route it.
        #[arg(long = "ref", value_name = "REF", requires = "tracks")]
        at: Option<String>,
        /// With --tracks: only the tracks on this net (SDA, rail:3V3,
        /// breakout/sda).
        #[arg(long, value_name = "NET", requires = "tracks")]
        net: Option<String>,
        /// With --tracks: only the tracks with a point within this part's
        /// courtyard or on its pads (R1, main:R1).
        #[arg(long, value_name = "REF", requires = "tracks")]
        near: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// A board's layers as polygons by owner, as ryueda-app draws them,
    /// with the ratsnest and findings.
    Scene {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// Only these layers (`copper.top`, `mask.bottom`); every layer by
        /// default. Several by commas, or repeat --layer.
        #[arg(long = "layer", value_delimiter = ',')]
        layers: Vec<String>,
        /// Owner hashes already held: those owners come without polygons.
        #[arg(long = "have")]
        have: Vec<String>,
        /// A token an earlier scene gave: only the owners changed since,
        /// and `removed` (never with --have).
        #[arg(long)]
        since: Option<String>,
        /// json (the default), binary (the polygons as
        /// `ryueda.board-planes.1` bytes, written to --out) or none (each
        /// owner's layers named, no polygons).
        #[arg(long)]
        planes: Option<String>,
        /// Where binary planes go.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Mark the working board against this Git revision: owners added,
        /// changed or moved, the revision's ghosts and moved parts' leaders.
        #[arg(long, value_name = "REV")]
        compare: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// Route a connection by intent (ryueda 8.A): legal or refused.
    ///
    /// The frame is the board's (x right, y up, millimetres unless a unit
    /// is given). The route runs from --from to --to (or both ends of
    /// --connection, from `board ratsnest`) on --layer, through each
    /// --through waypoint, changing layer at each --via (X,Y, or near:REF
    /// for the nearest legal place on the routing grid) onto its
    /// --to-layer. Legs are an axis segment and a 45° one (--posture says
    /// which first), or two axis segments (--corners 90), or straight
    /// (--corners any); --corners arc rounds every corner with --radius
    /// (three track widths by default). Width and via size come from the
    /// rules unless given.
    ///
    /// --mode shove (the default) pushes other nets' unlocked tracks and
    /// vias aside on the side they lie on (each written with the route
    /// and answered in shoved), and goes round pads, drills, keepouts,
    /// locked copper and the outline's edge; crossing a track is
    /// route_crosses (change layer). --mode walkaround goes round
    /// everything on the shorter side, and refuses with route_ambiguous
    /// when both sides are as short (give a waypoint). --mode strict
    /// refuses any obstacle. Pours are never
    /// obstacles: they refill round the new copper. Whatever the router
    /// builds is then judged by DRC itself, and refused (route_blocked,
    /// with DRC's findings) if it would add an error. --dry-run answers
    /// without writing. A refusal is searched first (--search), unless
    /// --search off or --mode strict, or waypoints or vias were given.
    /// Steps follow the command line's order across --through and --via
    /// (#1707); --ops takes them as "steps":
    /// [{"through": [x, y]}, {"via": [x, y] | "near:R1/1", "to_layer": "bottom"}].
    Route {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The net: sda, s1/<net>, rail:gnd (a rail by its name or ID). Left
        /// out, the net the ends are on.
        #[arg(long)]
        net: Option<String>,
        /// A pad (R1/1), a via (via/<id>), a track's end (track/<id>:end) or point (track/<id>@X,Y), or X,Y.
        #[arg(long, allow_hyphen_values = true)]
        from: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        to: Option<String>,
        /// Both ends of an unrouted connection: ratsnest:<net>:<n>, the n-th (from 0) of `board ratsnest --net <net>`.
        #[arg(long, conflicts_with_all = ["from", "to"])]
        connection: Option<String>,
        /// top, in1 … or bottom: where the route starts.
        #[arg(long)]
        layer: Option<String>,
        /// A waypoint, X,Y; repeat for several.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        through: Vec<String>,
        /// A via: X,Y or near:REF; repeat, each with its --to-layer.
        #[arg(long, value_name = "AT")]
        via: Vec<String>,
        /// The layer each --via goes on to, in order. On a preset that makes
        /// only through vias (jlc-2l, jlc-4l) every via is a through via, an
        /// inner layer's too.
        #[arg(long = "to-layer", value_name = "L")]
        to_layer: Vec<String>,
        /// A length; the rules' width when left out.
        #[arg(long)]
        width: Option<String>,
        /// 45 (the default), 90, arc or any.
        #[arg(long)]
        corners: Option<String>,
        /// An arc corner's radius (a length).
        #[arg(long)]
        radius: Option<String>,
        /// straight (the default: along the axis first) or diagonal.
        #[arg(long)]
        posture: Option<String>,
        /// shove (the default), walkaround or strict.
        #[arg(long)]
        mode: Option<String>,
        /// The tracks' IDs are <ID>-0, <ID>-1 …, the vias' <ID>-v0 …, numbered in the answer's order.
        #[arg(long)]
        id: Option<String>,
        /// auto (the default): where the route as asked is refused and no
        /// --through or --via was given, search for one round the obstacle
        /// or through other layers by vias, each certified by DRC; the
        /// answer's `searched` says what it tried and chose. off: refuse as
        /// asked. --mode strict never searches. A search (and
        /// --candidates) never uses an inner layer another net's pour
        /// holds, a plane, unless the route starts or ends on it.
        #[arg(long)]
        search: Option<String>,
        /// Answer up to K routes DRC passes without writing (1 to 8),
        /// fewest vias then shortest first, each with the exact --ops that
        /// writes it.
        #[arg(long, value_name = "K")]
        candidates: Option<u64>,
        /// The via style its vias take, one of its net's `via_styles`
        /// (the first by default).
        #[arg(long = "via-style", value_name = "ID")]
        via_style: Option<String>,
        /// The layers a search (and --candidates) may lay the route on,
        /// comma-separated (top,bottom,in2), a plane layer included: the
        /// one way to search on an inner layer another net's pour holds.
        /// The start's layer and an end's are always searched; the net's
        /// `layers_allowed` rule still holds.
        #[arg(long = "search-layers", value_name = "L,…")]
        search_layers: Option<String>,
        /// Where both ways round an obstacle are as short, or several
        /// places for a near: via are as near: the one that leaves the
        /// fewer lint points (tied, the default; the answer's preferred
        /// says so), or no choice (nearest): the sides are refused as
        /// route_ambiguous and the via takes the first place.
        #[arg(long, value_name = "HOW", value_parser = ryueda::board::cmd::Prefer::parse)]
        prefer: Option<ryueda::board::cmd::Prefer>,
        /// JSON: one ask {net, from, to | connection, layer?, steps?, width?, corners?,
        /// radius?, posture?, mode?, id?, search?, candidates?, via_style?, search_layers?, prefer?}; integers are nanometres, strings lengths.
        /// A list of exactly one is taken too; a second is refused (`ryueda batch` runs several).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["net", "from", "to", "connection", "layer", "through", "via", "to_layer", "width", "corners", "radius", "posture", "mode", "id", "search", "candidates", "via_style", "search_layers", "prefer"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
        /// The order --through and --via were given in, true for a via
        /// (#1707): filled by `main` from clap's indices.
        #[arg(skip)]
        order: Vec<bool>,
    },
    /// Route a differential pair as one coupled path (ryueda 8.C).
    ///
    /// NET is either half of a pair the schematic declares (`net edit
    /// --pair-with`). --from and --to are each a part (C7), where each half
    /// takes its one pad, or a pad per half, comma-separated: J2/A6,J2/A7
    /// where a part has two pads of a half, R5/1,R6/1 where the halves end
    /// on two parts (series resistors). The centreline runs
    /// from the midpoint of the two pads at --from, through each --through
    /// and --via, to the midpoint at --to, built and walked as `board
    /// route` builds a route, as one track of the pair's whole width; each
    /// half is offset from it by half the pitch, mitred at 45° corners so
    /// the gap holds on every straight, or on concentric arcs with
    /// --corners arc. Let the first leg run along the line of the pads so
    /// the halves leave them side by side. A --via places two vias across
    /// the pair at the rules' pair.via_pitch. Each pad joins its half by a
    /// fan-out leg: the uncoupled length. Width and gap come from the
    /// rules, solved from the nets' impedance target when they have one
    /// (`board rules explain` says which). The half whose pad lies left of
    /// the first leg takes the left; pads crossed at the far end are
    /// pair_crossed (one half must change layer: route that with `board
    /// route`). Skew, uncoupled length, gap and impedance aren't refusals:
    /// they show in the answer's drc delta, and `board tune --pair --skew`
    /// evens the halves.
    #[command(allow_missing_positional = true)]
    Pair {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// Either half: usb_dp, s1/<net>.
        net: String,
        /// A part (C7), or a pad per half (J2/A6,J2/A7; R5/1,R6/1).
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        /// top, in1 … or bottom: where the pair starts (top by default).
        #[arg(long)]
        layer: Option<String>,
        /// A waypoint on the centreline, X,Y; repeat for several.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        through: Vec<String>,
        /// A via pair at X,Y on the centreline; repeat, each with its --to-layer.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        via: Vec<String>,
        /// The layer each --via goes on to, in order. On a preset that makes
        /// only through vias (jlc-2l, jlc-4l) every via is a through via, an
        /// inner layer's too.
        #[arg(long = "to-layer", value_name = "L")]
        to_layer: Vec<String>,
        /// 45 (the default), 90 or arc.
        #[arg(long)]
        corners: Option<String>,
        /// The centreline's corner radius (a length).
        #[arg(long)]
        radius: Option<String>,
        /// straight (the default: along the axis first) or diagonal.
        #[arg(long)]
        posture: Option<String>,
        /// shove (the default), walkaround or strict.
        #[arg(long)]
        mode: Option<String>,
        /// Tracks are <ID>-p0, <ID>-n0 …, vias <ID>-pv0, <ID>-nv0 …, numbered in the answer's order.
        #[arg(long)]
        id: Option<String>,
        /// The via style its vias take, one of its nets' `via_styles` (the
        /// first by default).
        #[arg(long = "via-style", value_name = "ID")]
        via_style: Option<String>,
        /// JSON: one ask {from, to, layer?, steps?, corners?, radius?, posture?, mode?, id?, via_style?};
        /// integers are nanometres, strings lengths. NET is the pair's net.
        /// A list of exactly one is taken too; a second is refused (`ryueda batch` runs several).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["from", "to", "layer", "through", "via", "to_layer", "corners", "radius", "posture", "mode", "id", "via_style"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
        /// The order --through and --via were given in, true for a via
        /// (#1707): filled by `main` from clap's indices.
        #[arg(skip)]
        order: Vec<bool>,
    },
    /// Lay several nets as parallel lanes along waypoints (ryueda 24.B).
    ///
    /// The nets named, side by side at one pitch along the band --through
    /// gives, all written as one change or none. The band runs where its
    /// waypoints put it, on one layer: it never goes round anything, but
    /// it pushes other nets' unlocked tracks and vias aside (--mode
    /// walkaround or strict refuses instead). The pitch is what the rules
    /// need between neighbours, rounded up to 0.05 mm, unless --pitch
    /// gives a wider one.
    ///
    /// Each lane then joins its net's two ends, by a route from its start
    /// to the band and one from the band to its end, searched as `board
    /// route` searches and never pushing. The ends are --from and --to, or
    /// the net's one open connection. Where parts crowd the band's ends,
    /// --ends free lays the band alone: route each net on yourself, `board
    /// route --from track/<id>:end`.
    ///
    /// Lanes run left to right, looking along the band, as their nets'
    /// ends lie; nets whose ends lie in opposite orders are route_crosses,
    /// and --order given takes the --net order instead. A refusal names
    /// the net and the part of its lane: entry, band or exit. Lanes
    /// aren't matched in length (`board tune`) nor coupled (`board pair`).
    Lanes {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// A lane's net; repeat for each, two or more.
        #[arg(long)]
        net: Vec<String>,
        /// A waypoint on the band's centreline, X,Y; two or more.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        through: Vec<String>,
        /// Where a lane starts (a pad, via, track's end or X,Y): one for
        /// each --net in order, or none.
        #[arg(long, allow_hyphen_values = true)]
        from: Vec<String>,
        /// Where a lane ends, as --from.
        #[arg(long, allow_hyphen_values = true)]
        to: Vec<String>,
        /// anchors (the default): each lane joins its net's ends. free:
        /// the band alone.
        #[arg(long)]
        ends: Option<String>,
        /// ends (the default): left to right as the nets' ends lie. given:
        /// as the --net are given (the default with --ends free).
        #[arg(long)]
        order: Option<String>,
        /// Between neighbouring lanes' centres (a length).
        #[arg(long)]
        pitch: Option<String>,
        /// top, in1 … or bottom: the band's layer (top by default).
        #[arg(long)]
        layer: Option<String>,
        /// Every lane's width (a length); the rules' for each when left out.
        #[arg(long)]
        width: Option<String>,
        /// 45 (the default) or 90.
        #[arg(long)]
        corners: Option<String>,
        /// straight (the default: along the axis first) or diagonal.
        #[arg(long)]
        posture: Option<String>,
        /// shove (the default), walkaround or strict.
        #[arg(long)]
        mode: Option<String>,
        /// The layers entries' and exits' searches may use,
        /// comma-separated, as `board route`'s.
        #[arg(long = "search-layers", value_name = "L,…")]
        search_layers: Option<String>,
        /// A lane's track is <ID>-<net>-0; its entry's tracks and vias
        /// <ID>-<net>-in-0 and <ID>-<net>-in-v0 …, its exit's -out-.
        #[arg(long)]
        id: Option<String>,
        /// JSON: one ask {nets: [{net, from?, to?}], through, ends?, order?, pitch?, layer?, width?, corners?, posture?, mode?, search_layers?, id?};
        /// integers are nanometres, strings lengths. A list of exactly one
        /// is taken too. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["net", "through", "from", "to", "ends", "order", "pitch", "layer", "width", "corners", "posture", "mode", "search_layers", "id"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Tune a net's length with meanders (ryueda 8.C).
    ///
    /// Replaces one straight segment of --track (--segment K, counted from
    /// 0 along the track, else its longest) with trombones of --amplitude
    /// and --spacing (the rules' tune.amplitude and tune.spacing, else
    /// three and two track widths) on --side left, right or both (looking
    /// along the track), fitted from the segment's start: whole meanders,
    /// then the last one lower, to land on --target (a length) or --match
    /// (the class's longest net, or a pair's other half) within a couple
    /// of nanometres. Corners follow the track: arcs if it has arcs, else
    /// 45°. Tuning never shoves: meanders that aren't legal where they'd
    /// go are tune_no_room (with what fits), a target the segment can't
    /// reach is tune_short, and tuning only adds length. --pair --skew
    /// tunes a pair's shorter half, on the side away from its partner, to
    /// its partner's length.
    #[command(allow_missing_positional = true)]
    Tune {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The net; with --pair, either half.
        net: String,
        #[arg(long)]
        track: Option<String>,
        #[arg(long)]
        segment: Option<u64>,
        /// A length.
        #[arg(long, conflicts_with = "match_")]
        target: Option<String>,
        #[arg(long = "match")]
        match_: bool,
        #[arg(long)]
        amplitude: Option<String>,
        #[arg(long)]
        spacing: Option<String>,
        /// left (the default), right or both.
        #[arg(long)]
        side: Option<String>,
        /// With --skew: tune the pair NET is a half of.
        #[arg(long, requires = "skew")]
        pair: bool,
        #[arg(long, requires = "pair")]
        skew: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Tracks: add, edit, delete, drag.
    #[command(subcommand)]
    Track(TrackCmd),
    /// Vias: add, edit, move, delete.
    #[command(subcommand)]
    Via(ViaCmd),
    /// Unplated holes: add, delete.
    #[command(subcommand)]
    Hole(HoleCmd),
    /// The board's DRC findings; exits 1 when any is an error.
    ///
    /// Two owners' silk touching on one layer, or a part's designator
    /// touching the rest of its own part's silk, is a warning
    /// (`silk_overlap`; `silk_ref_overlap`, its old name, still selects
    /// it), and nearer than `silk_to_silk` where a rule sets one. One
    /// footprint's own silk pieces are never judged against each other;
    /// `board place BOARD REF --ref-at X,Y` moves a designator.
    Drc {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// Only findings of this code; repeat for more.
        #[arg(long = "code")]
        codes: Vec<String>,
        /// The `si` group too: every channel run (board si run), its
        /// findings beside DRC's (ryueda 12.D).
        #[arg(long)]
        si: bool,
        #[command(flatten)]
        rev: Rev,
    },
    /// The board's rules: defaults and per net class over its preset's floor.
    #[command(subcommand)]
    Rules(RulesCmd),
    /// Groups: parts moved together, rigidly, all or nothing.
    #[command(subcommand)]
    Group(GroupCmd),
    /// Keepouts: areas on copper layers keeping tracks, vias, pads, pours,
    /// parts or holes out.
    #[command(subcommand)]
    Keepout(KeepoutCmd),
    /// Rooms (ryueda 16.E): areas holding the parts a query names, on the
    /// sides they list; a strict room keeps every other part out. A room is
    /// also a rule scope, {"region": ID}.
    #[command(subcommand)]
    Room(RoomCmd),
    /// Signal integrity (ryueda 12.D): channels on the routed board, their
    /// runs (S-parameters, TDR, TDT, SI findings), and Touchstone files.
    #[command(subcommand)]
    Si(SiCmd),
    /// Power integrity (ryueda 12.E): each rail's DC drop over its copper,
    /// its tracks' and vias' currents, and decoupling loops.
    #[command(subcommand)]
    Pi(PiCmd),
    /// A board's shape from MCAD (ryueda 9.C): `apply` an envelope `ryucad
    /// envelope` wrote (outline, cutouts, NPTH holes up to the preset's largest
    /// drill, keepouts, all MCAD's until detached), or `detach` it.
    /// `ryucad envelope` is in ryucad v0.12.0 or later: running ryucad's
    /// installer again updates it.
    #[command(subcommand)]
    Envelope(EnvelopeCmd),
    /// Pours: copper of one net filled over an area or the whole board,
    /// clear of other nets, with thermal spokes to its pads; refilled on
    /// every write.
    #[command(subcommand)]
    Pour(PourCmd),
    /// Text on silk, fab, mask or a documentation layer.
    #[command(subcommand)]
    Text(TextCmd),
    /// Drawings on silk, fab, mask or a documentation layer: lines,
    /// rectangles, arcs, circles, polygons, Béziers, text.
    #[command(subcommand)]
    Drawing(DrawingCmd),
    /// Fabrication drawings of the board (board documents): sheets laid
    /// out by ryueda, edited by ops, exported as PDF, SVG and DXF.
    #[command(subcommand)]
    Document(DocumentCmd),
    /// Board lint (ryueda 16.H): soft findings about the board's quality
    /// (placement, routing, planes, silk), each with its points, and the
    /// board's score, 100 less the points spread over its parts, and each
    /// region's. Never fails: DRC holds the hard rules. `board lint
    /// configure` sets weights, severities and thresholds.
    #[command(args_conflicts_with_subcommands = true)]
    Lint {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// Only a region's findings and score: a room's ID, or a block's
        /// (`block:<path>`).
        #[arg(long)]
        region: Option<String>,
        /// Only findings of this code; repeat for more. The score stays
        /// the board's.
        #[arg(long = "code")]
        codes: Vec<String>,
        /// One rule: its words, weight and unit, and each parameter's
        /// default and this board's value, with where each came from.
        #[arg(long, value_name = "CODE")]
        explain: Option<String>,
        /// With --explain, an object of the board (R1, R1/2, net:GND,
        /// track/<id>): every value offered for it, and which won.
        #[arg(long = "ref", value_name = "REF", requires = "explain")]
        reference: Option<String>,
        #[command(subcommand)]
        action: Option<BoardLintCmd>,
    },
    /// Routed lengths (ryueda 8.C).
    ///
    /// Each net's longest pad-to-pad path along its tracks' centrelines,
    /// plus via barrels between the layers they join (from the stackup);
    /// per layer and through vias; every pad pair's path; and its class's
    /// length rule with its source and how far it is from it. A net joined
    /// only through a pour has no length (through_pour); an open one has
    /// none either (see net_open). --net for one net, --class for a class
    /// (with the class's longest), else every routed net.
    Length {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long, conflicts_with = "class")]
        net: Option<String>,
        #[arg(long)]
        class: Option<String>,
    },
    /// The board's stackup as a table (ryueda 19.D): each copper layer's
    /// weight, role and plane nets, each dielectric's form, εr and loss,
    /// the total against the preset's thickness, the via spans, the finish
    /// and colours, the fab's build it matches and those it offers, each
    /// impedance class's solved widths per signal layer, and the
    /// stackup's warnings. With --stackup JSON|template:ID, the same for
    /// that stackup in the board's place, written nowhere.
    Stackup {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// A stackup to show in the board's place, or template:ID for one
        /// of the preset's builds. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON|template:ID")]
        stackup: Option<String>,
    },
    /// A net's impedance, layer by layer, or the calculator (ryueda 8.C).
    ///
    /// With --net: the net's target (the schematic's `impedance` intent),
    /// each layer's line (microstrip on an outer layer, stripline on an
    /// inner one, from the stackup), the width and gap solved from the
    /// target with their sources, the impedance of each routed segment (a
    /// pair's half where it runs coupled), and its impedance findings.
    /// With --calc --layer L --width W [--gap G]: the line alone, for
    /// choosing a class's numbers. Values are the static, lossless
    /// line's, an outer layer under the preset's solder mask (jlc-4l's: 1
    /// mil, εr 3.8), by closed-form models cited in the answer with their
    /// ranges and accuracy (about 1 % to 3 %).
    Impedance {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long, conflicts_with = "calc")]
        net: Option<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long)]
        calc: bool,
        #[arg(long, requires = "calc")]
        width: Option<String>,
        #[arg(long, requires = "calc")]
        gap: Option<String>,
    },
    /// The exact distance between two items (R1/1, track/t1, via/v1,
    /// hole/h1, R1/1#hole, R1 by its courtyard, net:NAME) on each copper
    /// layer they share, with the clearance the rules ask of them.
    Measure {
        /// [BOARD] A B: the board's ID, the project's only board when left
        /// out, then the two items.
        #[arg(value_names = ["BOARD", "A", "B"], num_args = 2..=3, required = true)]
        words: Vec<String>,
        #[arg(skip)]
        board: Option<String>,
        #[arg(skip)]
        a: String,
        #[arg(skip)]
        b: String,
        #[arg(long)]
        layer: Option<String>,
    },
    /// What lies within --within of AT (a point X,Y, or a reference as
    /// `board measure` takes it: R1/1, track/t1, via/v1, hole/h1,
    /// R1/1#hole, R1, net:NAME): pads, tracks, vias, pours, graphics,
    /// holes, courtyards, designators, silk, keepouts and mask openings,
    /// each with its exact distance, nearest first. --kind (pad, track,
    /// via, pour, graphic, hole, courtyard, designator, silk, keepout,
    /// mask), --layer and --net narrow it, each repeatable.
    #[command(allow_missing_positional = true)]
    Near {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        at: String,
        #[arg(long)]
        within: String,
        #[arg(long = "kind")]
        kinds: Vec<String>,
        /// Only on these layers. Several by commas, or repeat --layer.
        #[arg(long = "layer", value_delimiter = ',')]
        layers: Vec<String>,
        #[arg(long = "net")]
        nets: Vec<String>,
    },
    /// Overlaps an agent would otherwise compute, until they are DRC
    /// rules: --kind silk-mask (silk on a pad's mask opening),
    /// track-courtyard (an outer-layer track over a part it has no pad
    /// for), via-pad (a via's disc on a pad), track-split (a track partly
    /// over a void in a neighbouring plane). --layer for one copper layer.
    Overlaps {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        kind: String,
        #[arg(long)]
        layer: Option<String>,
    },
    /// Legal places, each judged by DRC as it would be, with the exact
    /// --ops that writes it (nothing is written):
    /// --via --net N (--for PAD | --near X,Y) [--to-layer L] [--within D]:
    /// via sites off every pad, with --for each with its stub from the pad,
    /// shortest stub first; --designator REF: places round the part, 0°
    /// then 90°, clear of pads' mask, other silk and the outline; --part
    /// REF --near (REF | PAD | X,Y) [--within D]: the legaliser's places at
    /// each quarter turn, shortest routing to its nets' other pads first,
    /// nearest first for a point. Where there is none, `blocked` counts
    /// what stopped the places tried. --count K (1 to 8, 3 by default).
    FindSite {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long, conflicts_with_all = ["designator", "part"])]
        via: bool,
        #[arg(long, value_name = "REF", conflicts_with = "part")]
        designator: Option<String>,
        #[arg(long, value_name = "REF")]
        part: Option<String>,
        #[arg(long)]
        net: Option<String>,
        #[arg(long = "for", value_name = "PAD")]
        for_pad: Option<String>,
        #[arg(long, allow_hyphen_values = true)]
        near: Option<String>,
        #[arg(long)]
        within: Option<String>,
        #[arg(long = "to-layer")]
        to_layer: Option<String>,
        #[arg(long)]
        count: Option<u64>,
    },
    /// The board in words, for an agent that can't see a render: each
    /// part's neighbours by side (n, e, s, w within 5 mm, with gaps),
    /// crowding, other nets' tracks over it, its designator (where, how it
    /// reads, over pads?) and open connections; each net's tracks, vias,
    /// layers and pours; the board's open connections, findings by code,
    /// copper density per 5 mm cell and free squares. --ref and --net
    /// narrow it, each repeatable; a REF may also follow the board
    /// (`board describe B U2`).
    Describe {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// Parts or pads, as --ref names them.
        #[arg(value_name = "REF")]
        items: Vec<String>,
        #[arg(long = "ref")]
        refs: Vec<String>,
        #[arg(long = "net")]
        nets: Vec<String>,
    },
    /// Swap a placed part's library component (--of) or footprint
    /// (--footprint, one of its library component's). The part keeps its
    /// place, rotation, side, constraints and designator. Copper at its old
    /// pads stays where it still touches the new pad of its net and DRC
    /// adds no error on it; the rest goes back to its junctions, but locked
    /// copper and junctions stay, answered as stranded. The answer
    /// lists what stayed and went, the pads whose net changed, and every
    /// connection left open, as `board route --connection` takes it. One
    /// change: `undo` puts both the component and the copper back.
    #[command(allow_missing_positional = true)]
    Swap {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(value_name = "REF")]
        reference: String,
        #[arg(long)]
        of: Option<String>,
        #[arg(long)]
        footprint: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove copper back to its junctions and leave its connections as
    /// ratsnest: a part's (C4, or its occurrence s1/c4) or a pad's (C4/2)
    /// tracks and vias, a track
    /// or via by ID (track/<id>, via/<id>) to its junctions both ways, or
    /// every unlocked track and via of a net (--net). A junction (a track
    /// or via meeting three items or more, touching a pour, or locked)
    /// stays. The answer lists what went and the open connections, as
    /// `board route --connection` takes them. One change: `undo` puts it
    /// back.
    Unroute {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        what: Vec<String>,
        #[arg(long = "net")]
        nets: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Escape pads to vias (no route beyond each pad's own stub): a
    /// part's pads on plane nets (a pour on an inner layer), or with
    /// --net / --class those nets' pads (on the parts, when named too).
    /// Each pad not already on a via or track gets one via, at its
    /// array's escape pattern's site (two rows, quad, grid) or the
    /// nearest legal one, reaching --layer (else the net's nearest
    /// plane, else the far side), with its stub; the board rules'
    /// fanout.direction, .stub_max and .pads apply. Where there is room a
    /// via keeps lint's pcb_via_near_pad.gap_min (0.25 mm by default; `board
    /// lint configure --param` changes it) from the surface pads of its net,
    /// or DRC's same_net.smd_pad/via where that is more; where there isn't,
    /// it keeps DRC's figure alone, and `nearer` lists each such pad.
    /// --via-in-pad PAD lets one pad (an exposed pad) take its via in its
    /// own copper. What DRC passes is written as one change; the rest is
    /// listed under `left` with why. --id P names the pad's copper P-<pad>-….
    Fanout {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(value_name = "REF")]
        parts: Vec<String>,
        #[arg(long = "net")]
        nets: Vec<String>,
        #[arg(long = "class")]
        classes: Vec<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long = "via-in-pad", value_name = "PAD")]
        via_in_pad: Vec<String>,
        /// Name what it writes: each pad's stub tracks <ID>-<pad>-0,
        /// -1 … and its via <ID>-<pad>-v0, the pad as an ID (U3/57 as
        /// u3-57), so a script can name them later.
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// The unrouted connections of the board's open nets: for each, the
    /// nearest link joining two of its islands, with each end's reference,
    /// layer and point. --net for one net, --ref for a part's.
    Ratsnest {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// Only these nets' connections; repeatable.
        #[arg(long)]
        net: Vec<String>,
        #[arg(long = "ref")]
        reference: Option<String>,
    },
    /// Waive a finding by ID with --reason (kept with its measurement as a
    /// limit: a finding that gets worse counts again), or --remove its
    /// waiver; or with --from-import every finding that import's source
    /// carried, each limited by its recorded measurement. Shorts can't be
    /// waived.
    Waive {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The finding's ID; required unless --from-import.
        finding: Option<String>,
        #[arg(long)]
        reason: Option<String>,
        #[arg(long, conflicts_with = "reason")]
        remove: bool,
        /// Waive what this import's source carried (`import list` names
        /// them): `board drc` marks those findings `from_source`. Each
        /// waiver's reason is written for you (`carried from <source>`), so
        /// give no --reason.
        #[arg(
            long = "from-import",
            value_name = "IMPORT",
            conflicts_with_all = ["finding", "reason", "remove"]
        )]
        from_import: Option<String>,
        /// Only findings of these codes, with --from-import (repeatable).
        #[arg(long = "code", requires = "from_import")]
        codes: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Parts placed, nets routed and open, findings by code.
    Status {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
    },
    /// The board's mechanical description into --out (ryueda 9.B): its
    /// PCBA document `<board>.pcba.json`, for `ryucad import`, and the
    /// STEP models it names as `models/<blake3>.step`. The outline is the
    /// effective one (parts' edge cuts included); vias' holes only with
    /// --vias. With --check FILE nothing is written: it answers whether
    /// FILE is what would be written now (mcad_stale names what differs).
    /// ryucad v0.12.0 or later imports it (`ryucad import <board>.pcba.json`)
    /// and refreshes an import (`ryucad import <file> --update <name>`);
    /// running ryucad's installer again updates ryucad.
    Mcad {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The folder to write into; required unless --check.
        #[arg(long, required_unless_present = "check")]
        out: Option<PathBuf>,
        /// Vias' holes in the bare board too.
        #[arg(long)]
        vias: bool,
        /// A PCBA document to compare with what would be written now.
        #[arg(long, conflicts_with = "out")]
        check: Option<PathBuf>,
    },
    /// What the 3D board draws (ryueda 19.F): the stackup's heights,
    /// each part's models (their keys and poses) or its placeholder and
    /// why (no_model, scaled, no_mesher, mesher_too_old, mesh_failed),
    /// and each mesh's state; mesher_error says which ryucad is needed. Models not yet meshed are meshed by ryucad (RYUCAD_EXE,
    /// beside ryueda, or on PATH) in the background; ask again, or watch
    /// for model3d.meshed. With --out, model3d.json and each meshed
    /// model as <key>.mesh (ryucad.mesh.1) and <key>.looks.json.
    Model3d {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// A folder to write the answer and the meshes into.
        #[arg(long)]
        out: Option<PathBuf>,
        /// The token of an earlier answer: an unchanged board answers its
        /// meshes alone.
        #[arg(long)]
        since: Option<String>,
    },
    /// One model's mesh into --out as ryucad.mesh.1, by the key board
    /// model3d gives; its colours in the answer's looks (ryueda 19.F).
    ModelMesh {
        key: String,
        #[arg(long)]
        out: PathBuf,
    },
    /// The fabrication package into --out: Gerber X2 per layer, Excellon
    /// drills, the BOM and pick and place, each of the board's documents
    /// as a PDF, and manifest.json. Refused
    /// (drc_failed) while the board has a DRC error, unless
    /// --allow-errors, which the manifest records.
    ///
    /// Pick and place rotations are the placements' own: no fabricator's
    /// per-package offsets are applied, so confirm them in its preview. A
    /// bottom part's row says bottom; X and Y are as seen from the top and
    /// its rotation is the placement's.
    Export {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// A new or empty folder, or one an earlier export wrote (its
        /// files are replaced).
        #[arg(long)]
        out: PathBuf,
        /// What to write: `gerber` (the fabrication package: Gerbers,
        /// drills, BOM and pick and place; the default) or `ipc2581`
        /// (`<board>.ipc2581.xml`, IPC-2581 revision C); give it twice
        /// for both.
        #[arg(long = "format")]
        formats: Vec<String>,
        /// The IPC-2581 file's time (`2026-11-30T12:00:00Z`); else the
        /// last commit's when the board is as committed, else now.
        #[arg(long)]
        time_stamp: Option<String>,
        /// Leave the board's documents (`board document`) out; by default
        /// each is written as `<board>-<document>.pdf`.
        #[arg(long)]
        no_documents: bool,
    },
}

#[derive(Subcommand)]
enum TrackCmd {
    /// A track: --net, --layer and --path, or --ops for several (all or nothing); refused, as route is, when it adds a DRC error (--allow-errors writes anyway).
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The net: sda, s1/<net>, rail:gnd (`board show --pads` gives each pad's).
        #[arg(long)]
        net: Option<String>,
        /// top, in1 … or bottom (`board show` lists the board's layers).
        #[arg(long)]
        layer: Option<String>,
        /// A length; the preset's default when left out.
        #[arg(long)]
        width: Option<String>,
        /// Two or more points: X,Y (lengths), or a pad (R1/1) or via (via/<id>) for its centre.
        /// A point with a negative coordinate goes through --ops. A point on
        /// another track joins it: copper that touches is connected.
        #[arg(long, num_args = 2.., value_name = "P")]
        path: Vec<String>,
        #[arg(long)]
        id: Option<String>,
        /// JSON: [{net, layer, width?, path: [[x, y] | "R1/1", ...] | {start, edges:
        /// [{type: line, to} | {type: arc, mid, to}]}, id?}]: a path with arcs is
        /// an object; integers are nanometres, strings lengths.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["net", "layer", "width", "path", "id"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a track's net, layer, width or path; refused, as route is, when it adds a DRC error (--allow-errors writes anyway).
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        track: String,
        #[arg(long)]
        net: Option<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long)]
        width: Option<String>,
        #[arg(long, num_args = 2.., value_name = "P")]
        path: Vec<String>,
        /// JSON: one ask {net?, layer?, width?, path?: [["x", "y"] | "R1/1", ...] | {start,
        /// edges: [{type: line, to} | {type: arc, mid, to}]}}, for points with a
        /// negative coordinate or arcs; integers are nanometres, strings lengths.
        /// A list of exactly one is taken too; a second is refused (`ryueda batch` runs several).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["net", "layer", "width", "path"])]
        ops: Option<String>,
        /// Lock it: a shove never moves it.
        #[arg(long, conflicts_with = "unlock")]
        lock: bool,
        /// Unlock it.
        #[arg(long)]
        unlock: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete tracks by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        tracks: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Move one segment of a track across itself (ryueda 8.B).
    ///
    /// Segment --segment K (from 0) moves by --by DX,DY, or so its line
    /// passes --to X,Y; the part along the segment is dropped. Its
    /// neighbours rejoin at 45°, and the track's ends stay where they
    /// are. Other nets' unlocked copper in the way is shoved aside on
    /// the side it lies on (--mode shove, the default; answered in
    /// shoved), or refuses (--mode walkaround or strict). A locked track
    /// is refused (unlock it first). Legal by DRC or refused; --dry-run
    /// answers without writing.
    #[command(allow_missing_positional = true)]
    Drag {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        track: String,
        /// Which segment, from 0 (the first by default).
        #[arg(long)]
        segment: Option<u64>,
        /// DX,DY: how far to move it (lengths).
        #[arg(
            long,
            value_name = "DX,DY",
            allow_hyphen_values = true,
            conflicts_with = "to"
        )]
        by: Option<String>,
        /// X,Y: a point its line passes through afterwards.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        to: Option<String>,
        /// shove (the default), walkaround or strict.
        #[arg(long)]
        mode: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum ViaCmd {
    /// A via: --net and --at (through the board unless --from or --to), or --ops for several (all or nothing); refused, as route is, when it adds a DRC error (--allow-errors writes anyway).
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        net: Option<String>,
        /// X,Y (lengths), or a pad's reference for its centre.
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        at: Option<String>,
        #[arg(long)]
        drill: Option<String>,
        #[arg(long)]
        diameter: Option<String>,
        /// The first copper layer it joins (top by default): top, in1 …
        #[arg(long)]
        from: Option<String>,
        /// The last (bottom by default).
        #[arg(long)]
        to: Option<String>,
        #[arg(long)]
        id: Option<String>,
        /// A diameter on one copper layer, LAYER=SIZE (in1=0.45mm); repeat it.
        #[arg(long = "diameter-on", value_name = "LAYER=SIZE")]
        diameter_on: Vec<String>,
        /// Its copper where nothing of its net connects: keep (default), remove, remove_keep_ends.
        #[arg(long)]
        unused: Option<String>,
        /// One of its net's `via_styles`: its drill, diameter and span
        /// where --drill, --diameter, --from and --to aren't given (the
        /// first style's sizes by default).
        #[arg(long = "via-style", value_name = "ID")]
        via_style: Option<String>,
        /// Back-drilled from the far surface down to LAYER, the layer its
        /// barrel still reaches (ryueda 16.F).
        #[arg(long, value_name = "LAYER")]
        backdrill: Option<String>,
        /// The back-drill's diameter (the drill and 0.2 mm by default).
        #[arg(long = "backdrill-drill", value_name = "SIZE", requires = "backdrill")]
        backdrill_drill: Option<String>,
        /// JSON: [{net, at, drill?, diameter?, from?, to?, id?, diameter_on?: {layer: size}, unused?, via_style?, backdrill?, backdrill_drill?}];
        /// integers are nanometres, strings lengths.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["net", "at", "drill", "diameter", "from", "to", "id", "diameter_on", "unused", "via_style", "backdrill", "backdrill_drill"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Move a via to --to X,Y (ryueda 8.B).
    ///
    /// Each track ending on it follows, its last leg built again (an
    /// axis segment and a 45° one); other nets' unlocked copper in the
    /// way is shoved aside (--mode shove, the default; answered in
    /// shoved), or refuses (--mode walkaround or strict). A locked via,
    /// or one a locked track ends on, is refused. Legal by DRC or
    /// refused; --dry-run answers without writing.
    #[command(allow_missing_positional = true)]
    Move {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        via: String,
        /// X,Y: where it goes (lengths).
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        to: String,
        /// shove (the default), walkaround or strict.
        #[arg(long)]
        mode: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Lock a via against shoves (--lock), or unlock it (--unlock); set its
    /// per-layer diameters (--diameter-on) or unused rule (--unused).
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        via: String,
        /// Lock it: a shove never moves it.
        #[arg(long, conflicts_with = "unlock")]
        lock: bool,
        /// Unlock it.
        #[arg(long)]
        unlock: bool,
        /// A diameter on one copper layer, LAYER=SIZE; LAYER= takes it out. Repeat it.
        #[arg(long = "diameter-on", value_name = "LAYER=SIZE")]
        diameter_on: Vec<String>,
        /// keep, remove or remove_keep_ends.
        #[arg(long)]
        unused: Option<String>,
        /// Move it to another net (a net, rail:<name> or an instance
        /// path's net), judged by DRC.
        #[arg(long)]
        net: Option<String>,
        /// Back-drill it from the far surface down to LAYER, the layer its
        /// barrel still reaches (ryueda 16.F); refused where its net
        /// meets it on a layer drilled out.
        #[arg(long, value_name = "LAYER", conflicts_with = "no_backdrill")]
        backdrill: Option<String>,
        /// The back-drill's diameter (the drill and 0.2 mm by default).
        #[arg(long = "backdrill-drill", value_name = "SIZE", requires = "backdrill")]
        backdrill_drill: Option<String>,
        /// Take its back-drill out.
        #[arg(long = "no-backdrill")]
        no_backdrill: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete vias by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        vias: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum HoleCmd {
    /// A hole of no part: --at and --drill, unplated, or --plated with --pad (its ring) and an optional --net (a stitched mounting hole); or --ops for several (all or nothing); refused, as route is, when it adds a DRC error (--allow-errors writes anyway).
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        at: Option<String>,
        #[arg(long)]
        drill: Option<String>,
        /// Plated through, with a ring of --pad on every copper layer.
        #[arg(long, requires = "pad")]
        plated: bool,
        /// The ring's diameter: a plated hole's copper (with --plated).
        #[arg(long, requires = "plated")]
        pad: Option<String>,
        /// The plated hole's net (with --plated); none for copper of no net.
        #[arg(long, requires = "plated")]
        net: Option<String>,
        /// Its ring where nothing of its net connects (with --plated): keep (default), remove, remove_keep_ends.
        #[arg(long, requires = "plated")]
        unused: Option<String>,
        /// Its ring under the solder mask on both sides (with --plated); left out, the mask opens over it.
        #[arg(long, requires = "plated")]
        tented: bool,
        #[arg(long)]
        id: Option<String>,
        /// JSON: [{at, drill, plated?, pad?, net?, unused?, tented?, id?}]; integers are nanometres, strings lengths.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["at", "drill", "plated", "pad", "net", "unused", "tented", "id"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete holes by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        holes: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum TextCmd {
    /// Text centred on --at on --layer (silk.top, silk.bottom, fab.*, mask.*,
    /// drawings, comments, eco.1, eco.2, user.N, copper.top, copper.inN,
    /// copper.bottom); on a bottom layer it reads from below. On a copper
    /// layer it is copper of no net.
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        layer: String,
        #[arg(long, value_name = "X,Y", allow_hyphen_values = true)]
        at: String,
        #[arg(long)]
        text: String,
        /// Character height and width (1mm by default).
        #[arg(long)]
        size: Option<String>,
        /// Stroke width (a seventh of the size, at least 0.1mm, by default).
        #[arg(long)]
        thickness: Option<String>,
        /// Degrees counterclockwise.
        #[arg(long, allow_hyphen_values = true)]
        rotation: Option<String>,
        /// Read mirrored (true) or not (false), whatever its layer; left
        /// out, a bottom layer's text reads mirrored, from below (#1814).
        #[arg(long, value_name = "true|false")]
        mirror: Option<bool>,
        /// Align the lines of a text of several to its left or right edge,
        /// as it reads; left out, each is centred. --at stays the centre
        /// of them all (#2191).
        #[arg(long, value_name = "left|right")]
        justify: Option<ryueda::footprint::Justify>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum DrawingCmd {
    /// Drawings from --ops, all or nothing.
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// JSON: [{layer, type: line|rect|arc|circle|polygon|bezier|text, …,
        /// id?}] as a footprint's graphics; integers are nanometres, strings
        /// lengths; a text's rotation in degrees as "rotation". One object
        /// alone is a list of one. On copper.top, copper.inN or
        /// copper.bottom it is copper of no net.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change a drawing's keys: --ops is one JSON object of them.
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        drawing: String,
        /// One JSON object of the keys to change ({"text": "REV B"},
        /// {"start": ["1 mm", "1 mm"]}), as `drawing add` writes them; a
        /// list of one is read as it, and `ryueda batch` takes several.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete drawings by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        drawings: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum DocumentCmd {
    /// A complete document in one call, laid out: fabrication (views,
    /// dimensions, datum, drill/stackup/impedance/files tables, notes),
    /// assembly (top and bottom views of the parts, BOM and DNP tables,
    /// notes) or custom (a sheet).
    Create {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long = "type", default_value = "fabrication", value_parser = ["fabrication", "assembly", "custom"])]
        kind: String,
        #[arg(long)]
        name: Option<String>,
        /// ansi_a … ansi_e, iso_a4 … iso_a0.
        #[arg(long)]
        size: Option<String>,
        #[arg(long, value_parser = ["landscape", "portrait"])]
        orientation: Option<String>,
        #[arg(long, value_parser = ["asme", "iso"])]
        standard: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// The board's documents: ID, name, type and sheets.
    List {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
    },
    /// The document, its tables' rows, places, and fields its notes lack;
    /// with --items, every sheet's drawn items and who drew them.
    #[command(allow_missing_positional = true)]
    Show {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[arg(long)]
        items: bool,
    },
    /// Each sheet in words.
    #[command(allow_missing_positional = true)]
    Describe {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
    },
    /// Ops, all or nothing: [{"op":"add","kind":"annotation","value":{…}},
    /// {"op":"set","id":"v1","fields":{…}}, {"op":"move","id":"t1","at":["300mm","200mm"]},
    /// {"op":"remove","id":"d2"}].
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        /// JSON, @FILE or - for stdin.
        #[arg(long)]
        ops: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Every place and scale chosen again.
    #[command(allow_missing_positional = true)]
    Layout {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// One sheet as PNG or SVG (by --out's extension, or --format).
    #[command(allow_missing_positional = true)]
    Render {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long)]
        sheet: Option<String>,
        #[arg(long, value_parser = ["png", "svg"])]
        format: Option<String>,
        /// Pixels a millimetre, 0.5 to 40 (PNG).
        #[arg(long)]
        scale: Option<f32>,
    },
    /// The document as PDF, or one sheet as SVG or DXF (by --out's
    /// extension, or --format).
    #[command(allow_missing_positional = true)]
    Export {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, value_parser = ["pdf", "svg", "dxf"])]
        format: Option<String>,
        #[arg(long)]
        sheet: Option<String>,
    },
    /// The drawing lint: each document's findings (each with `fixes`,
    /// op batches for `board document edit`) and each sheet's score, 100
    /// less its findings' points; --explain CODE for one rule. Weights and
    /// severities are lint.json's (`ryueda lint configure`).
    Lint {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// One document; every one of the board's without it.
        document: Option<String>,
        #[arg(long)]
        explain: Option<String>,
    },
    /// Delete documents by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        documents: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Give a document a new ID.
    Rename {
        /// [BOARD] DOCUMENT TO: the board's ID, the project's only board
        /// when left out, the document and its new ID.
        #[arg(value_names = ["BOARD", "DOCUMENT", "TO"], num_args = 2..=3, required = true)]
        words: Vec<String>,
        #[arg(skip)]
        board: Option<String>,
        #[arg(skip)]
        document: String,
        #[arg(skip)]
        to: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// A dimension, as an add op.
    #[command(subcommand)]
    Dim(DocumentDimCmd),
    /// A note, as an add op.
    #[command(subcommand)]
    Note(DocumentNoteCmd),
    /// A derived table, as an add op.
    #[command(subcommand)]
    Table(DocumentTableCmd),
}

#[derive(Subcommand)]
enum DocumentDimCmd {
    /// A dimension on a view: linear (--a and --b, or --a outline
    /// --extent x|y), ordinate (--of), radius or diameter (--of).
    #[command(allow_missing_positional = true)]
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[arg(long, value_parser = ["linear", "ordinate", "radius", "diameter"])]
        r#type: String,
        #[arg(long)]
        view: String,
        /// A board reference: outline, outline/e2, cutout/c1, hole/h1,
        /// via/v1, pad/U1/1, part/R1.
        #[arg(long)]
        a: Option<String>,
        #[arg(long)]
        b: Option<String>,
        #[arg(long)]
        of: Option<String>,
        #[arg(long, value_parser = ["x", "y"])]
        extent: Option<String>,
        #[arg(long, value_parser = ["horizontal", "vertical", "aligned"])]
        along: Option<String>,
        #[arg(long)]
        datum: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum DocumentNoteCmd {
    /// A note on a sheet: --text with {field}s, or --template fab-notes.
    #[command(allow_missing_positional = true)]
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[arg(
            long,
            conflicts_with = "template",
            required_unless_present = "template"
        )]
        text: Option<String>,
        /// fab-notes.
        #[arg(long)]
        template: Option<String>,
        #[arg(long, default_value = "s1")]
        sheet: String,
        /// The first line's start on the sheet, X,Y (millimetres unless a unit is given).
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum DocumentTableCmd {
    /// A table read from the board: drill, stackup, impedance or layers.
    #[command(allow_missing_positional = true)]
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        document: String,
        #[arg(long, value_parser = ["drill", "stackup", "impedance", "layers"])]
        table: String,
        #[arg(long, default_value = "s1")]
        sheet: String,
        #[arg(long)]
        at: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum EnvelopeCmd {
    /// Apply an envelope: the board's outline and cutouts, its circles as
    /// NPTH holes (larger than the preset's largest drill: routed cutouts) and
    /// its keepouts. Applied again, it replaces what the last one wrote and
    /// nothing else. --check answers envelope_unapplied when it isn't applied.
    /// The envelope is written by `ryucad envelope`, in ryucad v0.12.0 or
    /// later.
    #[command(allow_missing_positional = true)]
    Apply {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The envelope's file.
        file: PathBuf,
        #[arg(long)]
        check: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Take the envelope's marks off: the shapes stay, and ryueda's commands
    /// edit them again.
    Detach {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
// Parsed once a run: a channel's flags (ryueda 16.G's --drive) outgrow `run`'s.
#[allow(clippy::large_enum_variant)]
enum SiCmd {
    /// Channels: a net or a pair between two ends, in
    /// boards/<b>/channels/<id>.json.
    #[command(subcommand)]
    Channel(ChannelCmd),
    /// Run a board's channels (or --channel one): each's S-parameters on
    /// its band (DC to 10 GHz in 1,001 points by default), closed by its
    /// terminations; its TDR (impedance along the path, one way, with the
    /// stretches off its target), its TDT (delay, and a pair's skew), its
    /// losses; under a drive, its far end's waveform (far: top, base,
    /// peak, ringback, flight, slope); and the findings (si_impedance,
    /// si_return_loss, si_insertion_loss, si_stub, si_skew, si_open,
    /// si_out_of_range, and under a drive si_overshoot, si_undershoot,
    /// si_signal_top, si_signal_base, si_flight_time, si_slope), with the
    /// board's waivers; `passed` is false when one is an error not waived.
    Run {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        channel: Option<String>,
        /// Write each channel's <id>.sNp, .tdr.csv, .s.csv and their plots
        /// (.svg and .png) into DIR (made when missing), and list them.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Touchstone files in library/touchstone/.
    #[command(subcommand)]
    Touchstone(TouchstoneCmd),
}

#[derive(Subcommand)]
enum PiCmd {
    /// Solve a board's rails (or --rail one) for their DC drop: each rail's
    /// copper (pads, pours, tracks, vias) meshed, its sources (pi.sources)
    /// held at its voltage and its loads (pi.loads, else its power-input
    /// pins sharing its current) drawing current, refined until halving the
    /// cell moves a load under 1 mV. Findings: pi_ir_drop (past pi.drop_max,
    /// 3 % by default), pi_current_density (past IPC-2221's capacity for
    /// pi.rise_max, 10 °C), pi_decoupling_far (a capacitor's loop past
    /// pi.decoupling_loop_max, 10 mm), pi_no_data and pi_unconverged, with
    /// the board's waivers; `passed` is false when one is an error not
    /// waived.
    Run {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        rail: Option<String>,
        /// Write each rail's pi-<rail>.csv and its drop map per layer
        /// (.svg and .png) into DIR (made when missing), and list them.
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum TouchstoneCmd {
    /// A Touchstone file read and checked: version, ports, references,
    /// band and points, passivity (largest singular value) and causality
    /// (Kramers-Kronig residual) with their worst frequencies. FILE is a
    /// name in library/touchstone/, or lib/<alias>/touchstone/<name>.
    Check {
        file: String,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum ChannelCmd {
    /// A channel: --net N or --pair P (a pair by its p half), --from and
    /// --to its ends' pads (REF/PAD; a pair's p pad then its n pad,
    /// comma-separated). --from-model or --to-model puts that end's part
    /// in as its Touchstone file (its library component's si binding);
    /// --from-termination and --to-termination close the ends (an
    /// impedance per conductor, 50 ohm by default). --band and --limits
    /// as JSON. --all-controlled writes one channel per controlled net
    /// and pair that has none, between the pads its routed length runs
    /// between.
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long, conflicts_with = "pair")]
        net: Option<String>,
        #[arg(long)]
        pair: Option<String>,
        #[arg(long, value_delimiter = ',')]
        from: Vec<String>,
        #[arg(long, value_delimiter = ',')]
        to: Vec<String>,
        #[arg(long)]
        from_model: bool,
        #[arg(long)]
        to_model: bool,
        #[arg(long)]
        from_termination: Option<String>,
        #[arg(long)]
        to_termination: Option<String>,
        /// JSON: {"to": "5 GHz", "points": 2001}, or none.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        band: Option<String>,
        /// JSON: {"impedance_tolerance_ppm": 100000, "return_loss": [{"to":
        /// "480 MHz", "db": "10"}], "insertion_loss": [{"to": "1 GHz",
        /// "db": "3"}]}, or none. Return loss must be at least, insertion
        /// loss at most, its decibels up to its frequency.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        limits: Option<String>,
        /// JSON: {"impedance": "25 ohm", "rise": "500 ps", "swing": "3.3 V",
        /// "low": "0 V"}, or none: a single-ended driver at from, whose
        /// impedance closes from. The far end's waveform under it is
        /// judged by the limits overshoot_max_ppm, undershoot_max_ppm,
        /// top_min_ppm, base_max_ppm, flight_max and slope_min_v_per_ns,
        /// which need it. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        drive: Option<String>,
        #[arg(long, conflicts_with_all = ["net", "pair", "from", "to", "id"])]
        all_controlled: bool,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Replace a channel's fields: each given one. --from-termination none
    /// takes a termination off; --band none and --limits none take those
    /// off.
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        channel: String,
        #[arg(long, conflicts_with = "pair")]
        net: Option<String>,
        #[arg(long)]
        pair: Option<String>,
        #[arg(long, value_delimiter = ',')]
        from: Vec<String>,
        #[arg(long, value_delimiter = ',')]
        to: Vec<String>,
        #[arg(long)]
        from_model: Option<bool>,
        #[arg(long)]
        to_model: Option<bool>,
        #[arg(long)]
        from_termination: Option<String>,
        #[arg(long)]
        to_termination: Option<String>,
        /// The band as JSON ({"to": "5 GHz", "points": 2001}), or none to
        /// take it off. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        band: Option<String>,
        /// The whole limits object as JSON, as `channel add --limits` takes
        /// it, or none to take them off. @FILE reads it from FILE, - from
        /// stdin.
        #[arg(long, value_name = "JSON")]
        limits: Option<String>,
        /// The whole drive as JSON, as `channel add --drive` takes it, or
        /// none to take it off (refused while driven limits remain).
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        drive: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete channels by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        channels: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A board's channels: each's kind, net, ends and faults.
    List {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[command(flatten)]
        rev: Rev,
    },
    /// A channel's document and faults.
    #[command(allow_missing_positional = true)]
    Show {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        channel: String,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum RoomCmd {
    /// A room by --rect X0,Y0,X1,Y1 or --contour JSON, holding the parts
    /// --parts names (a query over parts, such as {"part": "U*"}).
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// The room's contour as JSON: {start, edges}, as an outline is
        /// written. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with = "rect")]
        contour: Option<String>,
        #[arg(long, value_name = "X0,Y0,X1,Y1", allow_hyphen_values = true)]
        rect: Option<String>,
        /// The parts that belong in it: a query over parts (category,
        /// footprint, part, all, any, not, everything) as JSON.
        #[arg(long, value_name = "QUERY")]
        parts: Option<String>,
        /// The sides it holds: top, bottom or both (both by default).
        #[arg(long, value_delimiter = ',')]
        sides: Vec<String>,
        /// Keep every part --parts doesn't name out.
        #[arg(long)]
        strict: bool,
        #[arg(long)]
        id: Option<String>,
        /// JSON: [{contour | rect: [x0, y0, x1, y1], parts, sides?, strict?, id?}].
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "OPS", conflicts_with_all = ["contour", "rect", "parts", "sides", "strict", "id"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Replace a room's contour (--rect or --contour), sides, parts or
    /// strictness.
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        room: String,
        /// The room's new contour as JSON: {start, edges}, as an outline is
        /// written. @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with = "rect")]
        contour: Option<String>,
        #[arg(long, value_name = "X0,Y0,X1,Y1", allow_hyphen_values = true)]
        rect: Option<String>,
        #[arg(long, value_name = "QUERY")]
        parts: Option<String>,
        /// top, bottom or both.
        #[arg(long, value_delimiter = ',')]
        sides: Vec<String>,
        #[arg(long, conflicts_with = "no_strict")]
        strict: bool,
        /// Let other parts in again.
        #[arg(long)]
        no_strict: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete rooms by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        rooms: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum KeepoutCmd {
    /// A keepout by --rect X0,Y0,X1,Y1 or --contour JSON, keeping --keep
    /// kinds (copper, tracks, vias, pads, pours, placements, holes; repeat)
    /// out of --layer layers (top, in1 …, bottom, all; repeat; all by
    /// default). Placements are kept off the side whose outer layer it
    /// names. --ops for several, all or nothing.
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// JSON: {start: [x, y], edges: [{type: line, to} | {type: arc, mid, to}]}.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with = "rect")]
        contour: Option<String>,
        #[arg(long, value_name = "X0,Y0,X1,Y1", allow_hyphen_values = true)]
        rect: Option<String>,
        /// The layers it keeps clear: top, in1 …, bottom, or all (the default).
        /// Several by commas, or repeat --layer.
        #[arg(long = "layer", value_delimiter = ',')]
        layers: Vec<String>,
        #[arg(long = "keep")]
        keeps: Vec<String>,
        /// Keep out parts taller than this (a length; 0 keeps out every part):
        /// judged against footprints' heights (ryueda 9.C).
        #[arg(long)]
        max_height: Option<String>,
        /// The side a height keepout judges parts on: top or bottom (both by
        /// default).
        #[arg(long)]
        side: Option<String>,
        #[arg(long)]
        id: Option<String>,
        /// JSON: [{contour | rect: [x0, y0, x1, y1], layer?: [..], keep: [..],
        /// max_height?, side?, id?}]; one object alone is a list of one.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["contour", "rect", "layers", "keeps", "id"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Replace a keepout's contour (--rect or --contour), layers or kinds.
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        keepout: String,
        /// The keepout's contour as JSON, as `keepout add --contour` takes it.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with = "rect")]
        contour: Option<String>,
        #[arg(long, value_name = "X0,Y0,X1,Y1", allow_hyphen_values = true)]
        rect: Option<String>,
        /// The layers it keeps clear, in place of those it has: top, in1 …,
        /// bottom, or all. Several by commas, or repeat --layer.
        #[arg(long = "layer", value_delimiter = ',')]
        layers: Vec<String>,
        #[arg(long = "keep")]
        keeps: Vec<String>,
        /// A height keepout's height (a length), or none.
        #[arg(long)]
        max_height: Option<String>,
        /// top, bottom, or both.
        #[arg(long)]
        side: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete keepouts by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        keepouts: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

/// A pour's boundary: the whole board, a rectangle or a contour.
#[derive(Subcommand)]
enum PourCmd {
    /// A pour of --net on --layer over --whole board, --rect X0,Y0,X1,Y1
    /// or --contour JSON. --ops for several, all or nothing.
    Add {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(long)]
        net: Option<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long, group = "boundary")]
        whole: bool,
        #[arg(
            long,
            value_name = "X0,Y0,X1,Y1",
            allow_hyphen_values = true,
            group = "boundary"
        )]
        rect: Option<String>,
        /// JSON: {start: [x, y], edges: [{type: line, to} | {type: arc, mid, to}]}.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", group = "boundary")]
        contour: Option<String>,
        /// Higher pours fill first; a lower one clears them.
        #[arg(long, allow_hyphen_values = true)]
        priority: Option<i64>,
        /// To other nets' copper (a length); the rules' when absent.
        #[arg(long)]
        clearance: Option<String>,
        /// No neck narrower than this is left (a length).
        #[arg(long)]
        min_width: Option<String>,
        /// How it meets its net's pads and vias: thermal (the default),
        /// solid or none.
        #[arg(long)]
        connect: Option<String>,
        #[arg(long)]
        thermal_gap: Option<String>,
        #[arg(long)]
        thermal_spoke: Option<String>,
        /// The spokes each pad keeps at most and wants: 2, 3 or 4 (ryueda
        /// 16.C).
        #[arg(long)]
        spokes: Option<String>,
        /// The spokes' turn off the pads' axes: 0 or 45 (degrees).
        #[arg(long)]
        spoke_angle: Option<String>,
        /// What it does with copper its net doesn't reach: remove (the
        /// default) or keep.
        #[arg(long)]
        islands: Option<String>,
        #[arg(long)]
        id: Option<String>,
        /// JSON: [{net, layer, whole | rect | contour, priority?, clearance?, …, id?}];
        /// one object alone is a list of one.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", conflicts_with_all = ["net", "layer", "whole", "rect", "contour", "id"])]
        ops: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Replace a pour's fields: its layer, boundary (--whole, --rect or
    /// --contour), --cutouts JSON list of contours, or settings.
    #[command(allow_missing_positional = true)]
    Edit {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        pour: String,
        /// Move it to another net (a net, rail:<name> or an instance
        /// path's net), judged by DRC.
        #[arg(long)]
        net: Option<String>,
        #[arg(long)]
        layer: Option<String>,
        #[arg(long, group = "boundary")]
        whole: bool,
        #[arg(
            long,
            value_name = "X0,Y0,X1,Y1",
            allow_hyphen_values = true,
            group = "boundary"
        )]
        rect: Option<String>,
        /// The pour's contour as JSON, as `pour add --contour` takes it.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON", group = "boundary")]
        contour: Option<String>,
        /// A JSON list of the pour's cutouts; [] clears them.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(long, value_name = "JSON")]
        cutouts: Option<String>,
        /// Higher pours fill first; a lower one clears them.
        #[arg(long, allow_hyphen_values = true)]
        priority: Option<i64>,
        /// To other nets' copper (a length); the rules' when absent.
        #[arg(long)]
        clearance: Option<String>,
        /// No neck narrower than this is left (a length).
        #[arg(long)]
        min_width: Option<String>,
        /// How it meets its net's pads and vias: thermal (the default),
        /// solid or none.
        #[arg(long)]
        connect: Option<String>,
        #[arg(long)]
        thermal_gap: Option<String>,
        #[arg(long)]
        thermal_spoke: Option<String>,
        /// The spokes each pad keeps at most and wants: 2, 3 or 4 (ryueda
        /// 16.C).
        #[arg(long)]
        spokes: Option<String>,
        /// The spokes' turn off the pads' axes: 0 or 45 (degrees).
        #[arg(long)]
        spoke_angle: Option<String>,
        /// What it does with copper its net doesn't reach: remove (the
        /// default) or keep.
        #[arg(long)]
        islands: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete pours by ID.
    #[command(allow_missing_positional = true)]
    Delete {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        #[arg(required = true)]
        pours: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

/// `X0,Y0,X1,Y1` as four values.
fn quad_arg(flag: &str, text: &str) -> Result<Vec<String>> {
    let parts: Vec<String> = text.split(',').map(|x| x.trim().to_owned()).collect();
    if parts.len() != 4 || parts.iter().any(String::is_empty) {
        return Err(Error::new(
            Code::InvalidParam,
            format!("{flag} is four values, X0,Y0,X1,Y1"),
        )
        .with("flag", flag));
    }
    Ok(parts)
}

#[derive(Subcommand)]
enum GroupCmd {
    /// Each group and its members.
    List {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
    },
    /// Move every member --by DX,DY, or turn them --rotate A degrees about
    /// --about X,Y (the members' places' box centre by default). Tracks
    /// don't follow: the DRC delta says what moved under them.
    #[command(allow_missing_positional = true)]
    Move {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        group: String,
        #[arg(long, value_name = "DX,DY", allow_hyphen_values = true)]
        by: Option<String>,
        #[arg(long, allow_hyphen_values = true, conflicts_with = "by")]
        rotate: Option<String>,
        #[arg(
            long,
            value_name = "X,Y",
            allow_hyphen_values = true,
            requires = "rotate"
        )]
        about: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Turn every member over to the other side, mirrored about the
    /// members' box's vertical centre line.
    #[command(allow_missing_positional = true)]
    Flip {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        group: String,
        #[command(flatten)]
        expect: Expect,
    },
}

/// --through and --via as a route's steps, in the order given (#1707):
/// `order` holds true for a via and false for a waypoint, as `main` read
/// them. Without it (a request built without a command line), waypoints
/// come first, as before. `via_at` reads a via's place.
fn steps_of(
    through: &[String],
    via: &[String],
    to_layer: &[String],
    order: &[bool],
    via_at: impl Fn(&String) -> Result<ryueda::board::asks::Spot>,
) -> Result<Vec<ryueda::board::asks::Step>> {
    if via.len() != to_layer.len() {
        return Err(
            Error::new(Code::Usage, "give one --to-layer for each --via")
                .with("flag", "--to-layer"),
        );
    }
    let first: Vec<bool> = std::iter::repeat_n(false, through.len())
        .chain(std::iter::repeat_n(true, via.len()))
        .collect();
    let order = if order.len() == through.len() + via.len() {
        order
    } else {
        &first
    };
    let (mut t, mut v) = (through.iter(), via.iter().zip(to_layer));
    order
        .iter()
        .map(|is_via| {
            if *is_via {
                let (at, l) = v.next().expect("counted");
                Ok(ryueda::board::asks::Step {
                    via: Some(via_at(at)?),
                    to_layer: Some(l.clone()),
                    ..ryueda::board::asks::Step::default()
                })
            } else {
                let p = t.next().expect("counted");
                through_arg(p).map(|p| ryueda::board::asks::Step {
                    through: Some(p),
                    ..ryueda::board::asks::Step::default()
                })
            }
        })
        .collect()
}

/// Which of a route's or pair's --through and --via came first (#1707):
/// true for a via, in command-line order.
fn step_order(r: &clap::ArgMatches) -> Vec<bool> {
    let mut at: Vec<(usize, bool)> = r
        .indices_of("through")
        .into_iter()
        .flatten()
        .map(|i| (i, false))
        .chain(r.indices_of("via").into_iter().flatten().map(|i| (i, true)))
        .collect();
    at.sort_unstable();
    at.into_iter().map(|(_, v)| v).collect()
}

/// `cli` with its route's or pair's step order read from `m` (#1707).
fn with_step_order(mut cli: Cli, m: &clap::ArgMatches) -> Cli {
    if let Command::Board(BoardCmd::Route { order, .. } | BoardCmd::Pair { order, .. }) =
        &mut cli.command
        && let Some((_, b)) = m.subcommand()
        && let Some((_, r)) = b.subcommand()
    {
        *order = step_order(r);
    }
    cli
}

/// `board lint rule add|edit|remove` read as `lint rule`'s own (ryueda
/// 16.I), so a rule is written one way.
fn as_lint_rule(mut cli: Cli) -> Cli {
    if let Command::Board(BoardCmd::Lint { action, .. }) = &mut cli.command {
        match action.take() {
            Some(BoardLintCmd::Rule(cmd)) => match cmd.into_lint() {
                Ok(c) => {
                    cli.command = Command::Lint {
                        explain: None,
                        action: Some(LintCmd::Rule(Box::new(c))),
                    }
                }
                Err(c) => *action = Some(BoardLintCmd::Rule(c)),
            },
            other => *action = other,
        }
    }
    cli
}

/// The command line read: clap's parse, the route's step order, and the
/// board commands whose board may be left out before more than one
/// positional (ryueda 15.D: `board measure [BOARD] A B`, `board document
/// rename`, `board rules add` and `edit`) split.
fn parse_cli(args: &[String]) -> std::result::Result<Cli, clap::Error> {
    use clap::FromArgMatches;
    let mut cmd = command();
    let m = cmd.try_get_matches_from_mut(args)?;
    let cli = as_lint_rule(with_step_order(Cli::from_arg_matches(&m)?, &m));
    split_board_words(cli).map_err(|e| cmd.error(clap::error::ErrorKind::WrongNumberOfValues, e))
}

/// [`parse_cli`]'s split: the leading words, the board first when there
/// is one more than the command takes.
fn split_board_words(mut cli: Cli) -> std::result::Result<Cli, String> {
    type Lead = (Option<String>, Vec<String>);
    fn lead(words: &[String], n: usize, usage: &str) -> std::result::Result<Lead, String> {
        match words.len() {
            k if k == n => Ok((None, words.to_vec())),
            k if k == n + 1 => Ok((Some(words[0].clone()), words[1..].to_vec())),
            _ => Err(format!("usage: {usage}")),
        }
    }
    /// A rule's words: the ones before the first KEY=VALUE are [BOARD]
    /// ID.
    fn rule_words(
        words: &[String],
        usage: &str,
    ) -> std::result::Result<(Option<String>, String, Vec<String>), String> {
        let k = words
            .iter()
            .position(|w| w.contains('='))
            .unwrap_or(words.len());
        let (bd, v) = lead(&words[..k], 1, usage)?;
        Ok((bd, v[0].clone(), words[k..].to_vec()))
    }
    match &mut cli.command {
        Command::Board(BoardCmd::Measure {
            words, board, a, b, ..
        }) => {
            let (bd, v) = lead(words, 2, "ryueda board measure [BOARD] <A> <B>")?;
            (*board, *a, *b) = (bd, v[0].clone(), v[1].clone());
        }
        Command::Board(BoardCmd::Document(DocumentCmd::Rename {
            words,
            board,
            document,
            to,
            ..
        })) => {
            let usage = "ryueda board document rename [BOARD] <DOCUMENT> <TO>";
            let (bd, v) = lead(words, 2, usage)?;
            (*board, *document, *to) = (bd, v[0].clone(), v[1].clone());
        }
        Command::Board(BoardCmd::Rules(RulesCmd::Add {
            words,
            board,
            id,
            set,
            ..
        })) => {
            let usage = "ryueda board rules add [BOARD] <ID> <KEY=VALUE>...";
            (*board, *id, *set) = rule_words(words, usage)?;
            if set.is_empty() {
                return Err(format!("usage: {usage}"));
            }
        }
        Command::Board(BoardCmd::Rules(RulesCmd::Edit {
            words,
            board,
            id,
            set,
            ..
        })) => {
            let usage = "ryueda board rules edit [BOARD] <ID> [KEY=VALUE]...";
            (*board, *id, *set) = rule_words(words, usage)?;
        }
        // `board place R1`: one word is the part, the board left out.
        Command::Board(BoardCmd::Place {
            board, r#ref, ops, ..
        }) if r#ref.is_none() && ops.is_none() => {
            *r#ref = board.take();
            if r#ref.is_none() {
                return Err("usage: ryueda board place [BOARD] <REF> (or --ops)".into());
            }
        }
        // `board waive F1`: one word is the finding, the board left out.
        Command::Board(BoardCmd::Waive {
            board,
            finding,
            from_import,
            ..
        }) if finding.is_none() && from_import.is_none() => {
            *finding = board.take();
            if finding.is_none() {
                return Err(
                    "usage: ryueda board waive [BOARD] <FINDING> --reason <R> (or --from-import <IMPORT>)"
                        .into(),
                );
            }
        }
        _ => {}
    }
    Ok(cli)
}

/// A point on the command line: `X,Y` as two lengths, else a reference.
fn point_arg(flag: &str, text: &str) -> Result<serde_json::Value> {
    // An anchor (`R1/1`, `via/<id>`, `track/<id>@X,Y`) is passed whole:
    // only a bare `X,Y` is a point (ryueda 8.D, round 1).
    if text.contains(',') && !text.contains('/') {
        Ok(serde_json::json!(pair_arg(flag, text)?))
    } else {
        Ok(serde_json::json!(text))
    }
}

/// `point_arg`'s reading, typed: a bare `X,Y` is a point, anything else
/// (`R1/1`, `via/<id>`, `track/<id>@X,Y`) a reference.
fn spot_arg(flag: &str, text: &str) -> Result<ryueda::board::asks::Spot> {
    use ryueda::board::asks::Spot;
    use ryueda::input::Length;
    if text.contains(',') && !text.contains('/') {
        let [x, y] = pair_arg(flag, text)?;
        Ok(Spot::At([Length::Text(x), Length::Text(y)]))
    } else {
        Ok(Spot::Ref(text.to_owned()))
    }
}

fn spots_arg(flag: &str, list: &[String]) -> Result<Vec<ryueda::board::asks::Spot>> {
    list.iter().map(|p| spot_arg(flag, p)).collect()
}

/// `--through X,Y`: a waypoint is a point, never a reference.
fn through_arg(text: &str) -> Result<ryueda::board::asks::Point> {
    match spot_arg("--through", text)? {
        ryueda::board::asks::Spot::At(p) => Ok(p),
        ryueda::board::asks::Spot::Ref(_) => Err(Error::new(
            Code::InvalidParam,
            format!("--through is X,Y, not {text}"),
        )
        .with("flag", "--through")),
    }
}

/// A flag's word read as the enum its JSON field is (`--mode
/// walkaround`): a fault names the flag and the words known.
fn word_arg<T: serde::de::DeserializeOwned>(flag: &str, text: &str) -> Result<T> {
    ryueda::input::read::<T>(Value::String(text.to_owned()), "").map_err(|e| {
        let mut err =
            Error::new(Code::InvalidParam, format!("{flag}: {}", e.message)).with("flag", flag);
        for k in ["known", "wanted"] {
            if let Some(v) = e.details.get(k) {
                err = err.with(k, v.clone());
            }
        }
        err
    })
}

/// `--lock` and `--unlock` as the request's `lock`.
fn lock_arg(lock: bool, unlock: bool) -> Option<bool> {
    match (lock, unlock) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => None,
    }
}

fn path_arg(list: &[String]) -> Result<Vec<serde_json::Value>> {
    list.iter().map(|p| point_arg("--path", p)).collect()
}

/// A JSON flag that also takes the bare word `none` (taking a field off):
/// that word, or its JSON (`@FILE`, `-` or inline) read as an object or
/// `"none"` (ryueda 15.C).
fn json_typed_or_none<T: serde::de::DeserializeOwned>(
    flag: &str,
    at: &str,
    text: &str,
) -> Result<ryueda::input::OrNone<T>> {
    if text.trim() == "none" {
        return Ok(ryueda::input::OrNone::None);
    }
    json_typed(flag, at, text)
}

/// A JSON flag read as its type: a fault is `invalid_param` naming the
/// flag, with the pointer to the field at fault (ryueda 15.C).
fn json_typed<T: serde::de::DeserializeOwned>(flag: &str, at: &str, text: &str) -> Result<T> {
    let value = json_arg(flag, text)?;
    ryueda::input::read(value, at).map_err(|mut e| {
        e.message = format!("{flag} {}", e.message);
        e.with("flag", flag)
    })
}

/// JSON given on the command line, or in `@FILE` or stdin (`-`, #1196),
/// or `invalid_param` naming the flag.
fn json_arg(flag: &str, text: &str) -> Result<serde_json::Value> {
    let text = flag_text(flag, text).map_err(|e| match e.code {
        Code::InvalidParam => e,
        _ => Error::new(Code::InvalidParam, format!("{flag}: {}", e.message)).with("flag", flag),
    })?;
    serde_json::from_str(&text).map_err(|e| {
        Error::new(Code::InvalidParam, format!("{flag} isn't JSON: {e}")).with("flag", flag)
    })
}

/// A value that is JSON, or else a string (`merge resolve --value`,
/// `config set`): the text, or `@FILE` or `-` read as [`json_text`] reads
/// them, a file's last line ending dropped (it isn't part of a string).
fn loose_json(flag: &str, given: &str) -> Result<Value> {
    let read = given == "-" || given.starts_with('@');
    let t = json_text(given)
        .map_err(|e| Error::new(Code::InvalidParam, format!("{flag}: {e}")).with("flag", flag))?;
    let t = if read {
        t.trim_end_matches(['\r', '\n']).to_owned()
    } else {
        t
    };
    Ok(serde_json::from_str(&t).unwrap_or(Value::String(t)))
}

/// `preset edit`'s KEY=VALUE pairs with a JSON value given as `@FILE` or
/// `-` read here (ryueda 15.C), so `stackup=@stackup.json` works; the
/// wire still carries KEY=VALUE text. Lengths (`*_nm`), `blind_vias`
/// and `via_in_pad` aren't JSON and stay as given; a JSON value never
/// starts with `@` or is `-` alone, so no meaning changes.
fn preset_sets(set: &[String]) -> Result<Vec<String>> {
    set.iter()
        .map(|kv| {
            let Some((k, v)) = kv.split_once('=') else {
                return Ok(kv.clone());
            };
            let json = !(k.ends_with("_nm") || k == "blind_vias" || k == "via_in_pad");
            if json && (v == "-" || v.starts_with('@')) {
                let text = json_text(v).map_err(|e| {
                    Error::new(Code::InvalidParam, format!("{k}: {e}")).with("param", "set")
                })?;
                Ok(format!("{k}={text}"))
            } else {
                Ok(kv.clone())
            }
        })
        .collect()
}

thread_local! {
    /// A batch file's own dry_run, brief and allow_errors (ryueda 15.B),
    /// joined to the global flags.
    static BATCH_PREVIEW: std::cell::Cell<(bool, bool, bool)> =
        const { std::cell::Cell::new((false, false, false)) };
}

thread_local! {
    /// The folder the command runs as (`-C`'s, else the current one):
    /// where `@FILE` is read from (ryueda 15.C, #1196).
    static HERE: std::cell::RefCell<std::path::PathBuf> =
        std::cell::RefCell::new(std::path::PathBuf::from("."));
}

/// Whether a flag of this command has read stdin (`-`): only one may.
static STDIN_READ: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `-C`'s folder from the raw arguments, for the value parsers clap runs
/// before `run` knows it.
fn dash_c(args: &[String]) -> Option<std::path::PathBuf> {
    let mut dir = None;
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        if a == "--" {
            break;
        }
        if a == "-C" {
            dir = it.next().map(std::path::PathBuf::from);
        } else if let Some(d) = a.strip_prefix("-C") {
            dir = Some(std::path::PathBuf::from(d.strip_prefix('=').unwrap_or(d)));
        }
    }
    dir
}

/// A JSON-valued flag's text (#1196), through ryu-doc's reader: `@FILE`
/// read relative to the folder the command runs as, `-` from stdin once
/// a command, else the text itself.
fn flag_text(flag: &str, given: &str) -> Result<String> {
    let here = HERE.with(|h| h.borrow().clone());
    let mut used = STDIN_READ.load(std::sync::atomic::Ordering::SeqCst);
    let text = ryu_doc::arg::json_text(flag, given, &here, &mut used);
    STDIN_READ.store(used, std::sync::atomic::Ordering::SeqCst);
    text
}

/// A value parser's text: [`flag_text`], its fault as clap's words.
fn json_text(given: &str) -> std::result::Result<String, String> {
    flag_text("", given).map_err(|e| e.message)
}

/// `A,B` split once at the comma.
fn pair_arg(flag: &str, text: &str) -> Result<[String; 2]> {
    let (a, b) = text.split_once(',').ok_or_else(|| {
        Error::new(Code::InvalidParam, format!("{flag} is two values, A,B")).with("flag", flag)
    })?;
    Ok([a.trim().to_owned(), b.trim().to_owned()])
}

#[derive(Subcommand)]
enum AnnotateCmd {
    /// Keep components' designators (by designator, or <block>/<component>).
    Lock {
        #[arg(required = true)]
        refs: Vec<String>,
        #[arg(long)]
        design: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Let annotate renumber them again.
    Unlock {
        #[arg(required = true)]
        refs: Vec<String>,
        #[arg(long)]
        design: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

/// A component's fields; an edit keeps those left out.
#[derive(Args)]
struct ComponentArgs {
    /// The library component: <id>, or lib/<alias>/libcomp/<id>.
    #[arg(long)]
    of: Option<String>,
    #[arg(long)]
    refdes: Option<String>,
    /// One of the library component's footprints.
    #[arg(long)]
    footprint: Option<String>,
    #[arg(long)]
    value: Option<String>,
    /// name=value; repeat for more.
    #[arg(long = "param", value_parser = pair)]
    params: Vec<(String, String)>,
    /// Remove this parameter; repeat for more.
    #[arg(long = "unset-param", value_name = "NAME")]
    unset: Vec<String>,
    /// A jumper's state: open, bridged, or default for its library
    /// component's (ryueda 16.E).
    #[arg(long = "jumper-state", value_parser = ["open", "bridged", "default"])]
    jumper_state: Option<String>,
}

impl ComponentArgs {
    fn fields(&self) -> ryueda::partcmd::ComponentFields {
        let mut params = serde_json::Map::new();
        for (k, v) in &self.params {
            params.insert(k.clone(), json!(v));
        }
        for k in &self.unset {
            params.insert(k.clone(), Value::Null);
        }
        ryueda::partcmd::ComponentFields {
            of: self.of.clone(),
            refdes: self.refdes.clone(),
            footprint: self.footprint.clone(),
            value: self.value.clone(),
            parameters: (!params.is_empty()).then_some(params),
            jumper_state: self.jumper_state.clone(),
        }
    }
}

#[derive(Subcommand)]
enum ComponentCmd {
    /// Place a library component (--of) in a block.
    Add {
        block: String,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        fields: ComponentArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// Replace the fields given (<block>/<component>).
    Edit {
        component: String,
        #[command(flatten)]
        fields: ComponentArgs,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a component.
    Delete {
        component: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// A component with its connections and faults.
    Show {
        component: String,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum NetCmd {
    /// A net in a block, its ID random unless given.
    Add {
        block: String,
        name: String,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        intent: IntentFlags,
        #[command(flatten)]
        expect: Expect,
    },
    /// A net's (<block>/<net>) class, intent and pair.
    Edit {
        net: String,
        #[command(flatten)]
        intent: IntentFlags,
        /// The pair's other net, of the same block.
        #[arg(long = "pair-with")]
        pair_with: Option<String>,
        /// p or n: this net's half (the other takes the other).
        #[arg(long)]
        polarity: Option<String>,
        /// Unpair the net.
        #[arg(long = "no-pair", conflicts_with = "pair_with")]
        no_pair: bool,
        /// A new ID for the net, renamed everywhere it is named: pins,
        /// ports, buses, pairs, layouts, every board's tracks, vias, pours,
        /// channels and waivers, sims, review records, comments and ERC
        /// waivers (one change, one undo).
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Rename a net.
    Rename {
        net: String,
        name: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Move every pin on NET onto INTO (a net of its block, or
    /// rail:<name>), and delete NET.
    Join {
        net: String,
        into: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete a net with no pins.
    Delete {
        net: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// A net with the pins on it.
    Show {
        net: String,
        #[command(flatten)]
        rev: Rev,
    },
}

#[derive(Subcommand)]
enum ErcCmd {
    /// Accept a finding (by its ID) with a reason, or --remove a waiver.
    Waive {
        finding: String,
        #[arg(long, required_unless_present = "remove")]
        reason: Option<String>,
        #[arg(long, conflicts_with = "reason")]
        remove: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Set codes' severities: CODE=error|warning|off|default; repeat.
    /// With --check-sims true, check runs every testbench (erc.json's
    /// check.sims, which only a ryueda with testbenches reads).
    #[command(group = clap::ArgGroup::new("what").required(true).multiple(true))]
    Configure {
        #[arg(long = "severity", value_parser = pair, group = "what")]
        severity: Vec<(String, String)>,
        #[arg(long, value_name = "BOOL", group = "what")]
        check_sims: Option<bool>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum HarnessCmd {
    /// Type ID in this project's library: each --member NAME:net,
    /// NAME:bus (its name bus notation, LED[1..3]), NAME:bus=NOTATION or
    /// NAME:harness=TYPE (another type, <id> or <alias>/<id>), in order.
    Create {
        id: String,
        #[arg(long)]
        name: String,
        #[arg(long = "member", value_name = "NAME:KIND")]
        member: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A new name, --remove-member by name, --member added at the end.
    Edit {
        id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long = "member", value_name = "NAME:KIND")]
        member: Vec<String>,
        #[arg(long = "remove-member", value_name = "NAME")]
        remove_member: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A type (<id> or <alias>/<id>), its leaves (SPI.SCK, LED1) and what
    /// names it.
    Show { id: String },
    /// Every type the project's libraries hold.
    List,
    /// Remove a type no other type and no block names.
    Remove {
        id: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum TitleBlockCmd {
    /// Write template ID into this project's library from --json (a file
    /// as @FILE, - for stdin, or the text). Cells read properties as
    /// {name}, the style's fields as {title} {number} {revision} {date}
    /// {organisation}, and {page} {pages} {paper} {sheet} {sheets}
    /// {design_block} {sheet_of} {commit_date} {output_date}. Lengths
    /// are nanometres from the block's lower left. Each --logo (PNG
    /// copied beside it; SVG converted to shapes) goes into the
    /// --logo-rect after it, on --variant (first by default).
    Put {
        id: String,
        /// The template, as JSON: the text, @FILE reads it from FILE, -
        /// from stdin.
        #[arg(long, value_name = "JSON")]
        json: String,
        #[arg(long = "logo", value_name = "FILE")]
        logo: Vec<PathBuf>,
        #[arg(long = "logo-rect", value_name = "X0,Y0,X1,Y1")]
        logo_rect: Vec<String>,
        #[arg(long, value_parser = ["first", "continuation"])]
        variant: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// A template (<id>, <alias>/<id> or ryu), with whether the style
    /// draws it.
    Show { id: String },
    /// Every template this project's libraries hold, and the built-in one.
    List,
    /// Remove a template and its logos from this project's library.
    Remove {
        id: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum StyleCmd {
    /// An object's properties (by designator, net name, rail:NAME,
    /// port:NAME or a region's title) and where each came from.
    Explain {
        target: String,
        #[arg(long)]
        block: String,
        #[arg(long)]
        sheet: Option<String>,
    },
    /// Set properties (NAME=VALUE: colour=hv, fill=#ffffff/#202020,
    /// line_weight=heavy, text_size=large, emphasis=true, dash=true,
    /// visible.pin_numbers=false) on an object (by the agent's name, with
    /// --block; rail:NAME without) or on the rule of a selector
    /// (tag=hv,kind=net).
    Set {
        target: String,
        #[arg(value_parser = pair, required = true, value_name = "NAME=VALUE")]
        set: Vec<(String, String)>,
        #[arg(long)]
        block: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Take properties off an object's override or a selector's rule.
    Unset {
        target: String,
        #[arg(required = true)]
        names: Vec<String>,
        #[arg(long)]
        block: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Add a rule (a selector and NAME=VALUE...) or remove one by index.
    Rule {
        #[command(subcommand)]
        cmd: StyleRuleCmd,
    },
    /// Set a palette colour: NAME #light/#dark, or NAME default.
    Palette {
        #[command(subcommand)]
        cmd: StylePaletteCmd,
    },
    /// The title block: each field (title, number, revision, date,
    /// organisation, and the template drawn), its value and where it came
    /// from (builtin, organisation, project). Fields are text read as
    /// {name} properties: {project_title}, {doc_number}; `number` alone is
    /// a designator's built-in, so a document number is {doc_number}.
    #[command(name = "title-block")]
    TitleBlock {
        #[command(subcommand)]
        cmd: Option<StyleTitleCmd>,
    },
    /// In an organisation's library project: lock what projects may not
    /// set (a property, palette.<name>, title_block[.<field>],
    /// lint.weights.<code>, lint.severity.<code>).
    Lock {
        #[arg(required = true)]
        locks: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Unlock them again.
    Unlock {
        #[arg(required = true)]
        locks: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// The organisation's locks, each with what it pins (in `style`'s
    /// answer: locks and lock_details).
    Locks,
}

#[derive(Subcommand)]
enum StyleTitleCmd {
    /// FIELD=TEXT... (title, number, revision, date, organisation), and
    /// --template ID (<id>, <alias>/<id>, or ryu) for the block drawn.
    Set {
        #[arg(value_parser = pair, value_name = "FIELD=TEXT")]
        set: Vec<(String, String)>,
        #[arg(long)]
        template: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Fields (or template) back to the organisation's or the built-in.
    Unset {
        #[arg(required = true)]
        fields: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum StyleRuleCmd {
    /// A rule at the end: a selector (tag=hv,kind=net) and NAME=VALUE...
    Add {
        select: String,
        #[arg(value_parser = pair, required = true, value_name = "NAME=VALUE")]
        set: Vec<(String, String)>,
        #[command(flatten)]
        expect: Expect,
    },
    /// The rule at INDEX (from 0) removed.
    Remove {
        index: usize,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum StylePaletteCmd {
    /// A palette colour: NAME #light/#dark, or NAME default.
    Set {
        name: String,
        value: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
enum StandardsCmd {
    /// Change this project's own standards by a JSON merge patch:
    /// '{"shapes": "iec"}', '{"classes": {"ic": {"max_pins_per_unit": 100}}}';
    /// null puts a field back.
    Set {
        /// The merge patch, as JSON.
        /// @FILE reads it from FILE, - from stdin.
        #[arg(value_name = "JSON")]
        patch: String,
        #[command(flatten)]
        expect: Expect,
    },
}

#[derive(Subcommand)]
#[allow(clippy::large_enum_variant)]
enum BoardLintCmd {
    /// Set the board's lint preferences (boards/<board>/lint.json): rules'
    /// weights, severities and thresholds, and the score's normaliser;
    /// `default` for a value puts it back; repeat each. The answer is the
    /// score before and after, and the findings that came and went.
    #[command(group = clap::ArgGroup::new("what").required(true).multiple(true))]
    Configure {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
        /// A rule's points a unit.
        #[arg(long = "weight", value_parser = pair, value_name = "CODE=N", group = "what")]
        weight: Vec<(String, String)>,
        /// error (it then fails `check`), warning or off.
        #[arg(long = "severity", value_parser = pair, value_name = "CODE=LEVEL", group = "what")]
        severity: Vec<(String, String)>,
        /// A rule's threshold: a length as people write it (5mm), an angle
        /// (45deg) or a whole number; shares are per mille. `board lint
        /// --explain CODE` lists a rule's.
        #[arg(long = "param", value_parser = pair, value_name = "CODE.NAME=VALUE", group = "what")]
        param: Vec<(String, String)>,
        /// The parts the score's points are spread over, at the least.
        #[arg(long, value_name = "N", group = "what")]
        normalise_per: Option<String>,
        /// The scoped preference these settings are of (ryueda 16.I): one
        /// rule's, where --scope holds. Highest --priority wins, setting
        /// by setting, and any beats the board's own.
        #[arg(long, group = "what", conflicts_with = "normalise_per")]
        id: Option<String>,
        /// Where it holds: a JSON query ('{"region": "power"}'), @FILE, or
        /// - for stdin; a rule takes the terms its subject answers.
        #[arg(long, value_name = "JSON", requires = "id")]
        scope: Option<String>,
        /// One above the highest when left out of a new one.
        #[arg(long, requires = "id", value_name = "N")]
        priority: Option<i64>,
        #[arg(long, requires = "id", value_name = "TEXT")]
        label: Option<String>,
        /// Take a scoped preference out, by its ID; repeat for more.
        #[arg(long, value_name = "ID", group = "what")]
        remove: Vec<String>,
        /// A rule whose findings are DRC errors (lint_mandatory), which no
        /// layer below turns off, weighs or loosens: with --project or --org.
        #[arg(long, value_name = "CODE", group = "what")]
        mandatory: Vec<String>,
        /// Make a mandatory rule an ordinary one again.
        #[arg(long, value_name = "CODE", group = "what")]
        not_mandatory: Vec<String>,
        /// Every board's of the project, in its lint.json.
        #[arg(long, conflicts_with_all = ["org", "board"])]
        project: bool,
        /// Every board's of the organisation, in its style.json (the
        /// library schematic.style_from names, or this one).
        #[arg(long, conflicts_with = "board")]
        org: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// Rules of your own for boards (ryueda 16.I): written as `lint rule`
    /// writes them, listed and tried on a board.
    #[command(subcommand)]
    Rule(Box<BoardRuleCmd>),
}

#[derive(Subcommand)]
enum BoardRuleCmd {
    /// Add a rule, as `lint rule add` does: --json '{…}'|@FILE|-, or its
    /// fields as flags. With --dry-run, each board's score before and
    /// after, and nothing written.
    Add {
        #[command(flatten)]
        layer: RuleLayer,
        /// Start from a comment (comment/ID) or a recorded review finding
        /// (FINDING or REVIEW/FINDING): its words as what, what it is
        /// pinned to or names as select; give --require.
        #[arg(long, value_name = "FROM")]
        from_comment: Option<String>,
        #[command(flatten)]
        body: RuleBody,
        #[command(flatten)]
        expect: Expect,
    },
    /// Set fields of a rule by its full ID, as `lint rule edit` does.
    Edit {
        full: String,
        #[command(flatten)]
        body: RuleBody,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove a rule by its full ID, as `lint rule remove` does.
    Remove {
        full: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// The board rules by layer (built-in, org, each library's, project,
    /// me), with their state and findings on a board.
    List {
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
    },
    /// One rule judged on a board, saving nothing: its findings and the
    /// score it would give. By its full ID, or as JSON ('{…}', @FILE or
    /// -), taken as a project rule.
    Test {
        rule: String,
        /// The board's ID; the project's only board when left out.
        board: Option<String>,
    },
}

impl BoardRuleCmd {
    /// Where a rule is written is `lint rule`'s to say: one way for both.
    fn into_lint(self) -> std::result::Result<LintRuleCmd, Box<BoardRuleCmd>> {
        Ok(match self {
            BoardRuleCmd::Add {
                layer,
                from_comment,
                body,
                expect,
            } => LintRuleCmd::Add {
                layer,
                from_comment,
                body,
                expect,
            },
            BoardRuleCmd::Edit { full, body, expect } => LintRuleCmd::Edit { full, body, expect },
            BoardRuleCmd::Remove { full, expect } => LintRuleCmd::Remove { full, expect },
            other => return Err(Box::new(other)),
        })
    }
}

#[derive(Subcommand)]
enum LintCmd {
    /// Set rules' weights (CODE=N) and severities (CODE=error|warning|off),
    /// and preferred styles (resistor=us|iec, local_nets=wires|labels|grouped);
    /// `default` for a value puts it back; repeat each.
    Configure {
        /// A rule's weight: how much its findings count in the score of
        /// the drawn sheet. Weights don't steer the router or the layout:
        /// to draw a net another way, give `place` an instruction (`net
        /// N wire force` draws a wire the crowding and length limits
        /// refused).
        #[arg(long = "weight", value_parser = pair, value_name = "CODE=N")]
        weight: Vec<(String, String)>,
        #[arg(long = "severity", value_parser = pair, value_name = "CODE=LEVEL")]
        severity: Vec<(String, String)>,
        #[arg(long = "prefer", value_parser = pair, value_name = "STYLE=VALUE")]
        prefer: Vec<(String, String)>,
        /// Answer what the preferences would change (each laid-out
        /// sheet's score before and after, the findings that come and
        /// go); write nothing.
        #[arg(long)]
        dry_run: bool,
        #[command(flatten)]
        expect: Expect,
    },
    /// User rules (ryueda 18.D): add, edit, remove and show them in the
    /// organisation's, a library's, the project's or your own layer.
    #[command(subcommand)]
    Rule(Box<LintRuleCmd>),
    /// Run each rule's test cases: rules/<id>.test/<case>/, a project
    /// for each case its examples name, with an expect.json of the
    /// findings it should give; all file rules', or RULEs' by full ID.
    Test { rules: Vec<String> },
}

/// Which layer a rule is written into: the project's by default.
#[derive(Args)]
#[group(multiple = false)]
struct RuleLayer {
    /// The organisation's library (schematic.style_from).
    #[arg(long)]
    org: bool,
    /// A library project by its alias.
    #[arg(long, value_name = "ALIAS")]
    library: Option<String>,
    /// This project's own rules/ (the default).
    #[arg(long)]
    project: bool,
    /// Your own rules, in this machine's preferences (lint.rules).
    #[arg(long)]
    personal: bool,
}

impl RuleLayer {
    fn name(&self) -> String {
        match (&self.library, self.org) {
            (Some(a), _) => format!("lib/{a}"),
            (None, true) => "org".into(),
            _ => "project".into(),
        }
    }
}

/// A rule's fields: its whole JSON, or each by a flag (over the JSON
/// when both are given).
#[derive(Args)]
struct RuleBody {
    /// The rule as JSON: '{…}', @FILE or - (stdin).
    #[arg(long, value_name = "JSON")]
    json: Option<String>,
    #[arg(long)]
    id: Option<String>,
    /// What it selects: query text (kind=net) or JSON.
    #[arg(long, value_name = "QUERY")]
    select: Option<String>,
    /// What it requires, as JSON ('{"name":"*_N"}').
    /// @FILE reads it from FILE, - from stdin.
    #[arg(long, value_name = "JSON")]
    require: Option<String>,
    #[arg(long)]
    what: Option<String>,
    #[arg(long)]
    why: Option<String>,
    #[arg(long)]
    fix: Option<String>,
    /// off, warning or error.
    #[arg(long)]
    severity: Option<String>,
    #[arg(long)]
    weight: Option<i64>,
    /// design (as it is drawn) or review (in design review only).
    #[arg(long)]
    when: Option<String>,
}

impl RuleBody {
    /// The fields given, as a rule's JSON object.
    fn value(&self) -> Result<Value> {
        let mut v = match &self.json {
            Some(t) => Value::Object(json_typed::<serde_json::Map<String, Value>>(
                "--json", "/rule", t,
            )?),
            None => json!({}),
        };
        let o = v.as_object_mut().expect("a rule is an object");
        let text = [
            ("id", &self.id),
            ("what", &self.what),
            ("why", &self.why),
            ("fix", &self.fix),
            ("severity", &self.severity),
            ("when", &self.when),
        ];
        for (k, x) in text {
            if let Some(x) = x {
                o.insert(k.into(), json!(x));
            }
        }
        if let Some(w) = self.weight {
            o.insert("weight".into(), json!(w));
        }
        if let Some(q) = &self.select {
            let given = if q.trim_start().starts_with(['{', '[', '@']) || q == "-" {
                json_arg("--select", q)?
            } else {
                json!(q)
            };
            let q = ryueda::select::read(&given)?;
            o.insert("select".into(), serde_json::to_value(q).unwrap_or_default());
        }
        if let Some(r) = &self.require {
            let r: ryueda::rulelang::require::Require = json_typed("--require", "/require", r)?;
            o.insert(
                "require".into(),
                serde_json::to_value(r).expect("inputs serialize"),
            );
        }
        Ok(v)
    }
}

#[derive(Subcommand)]
enum LintRuleCmd {
    /// Add a rule: --json '{…}'|@FILE|-, or its fields as flags.
    Add {
        #[command(flatten)]
        layer: RuleLayer,
        /// Start from a recorded review finding (FINDING or
        /// REVIEW/FINDING) or a comment (comment/ID): its words as what, an
        /// ID from them, what it names or is pinned to as select; give
        /// --require.
        #[arg(long, value_name = "FROM")]
        from_comment: Option<String>,
        #[command(flatten)]
        body: RuleBody,
        #[command(flatten)]
        expect: Expect,
    },
    /// Set fields of a rule by its full ID (project:led_left, org:…,
    /// lib/<alias>:…, me:…); in --json, null takes a field off.
    Edit {
        full: String,
        #[command(flatten)]
        body: RuleBody,
        #[command(flatten)]
        expect: Expect,
    },
    /// Remove a rule by its full ID.
    Remove {
        full: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// One rule in effect by its full ID, with its settings after the
    /// layers.
    Show { full: String },
    /// Every rule by layer (built-in, org, each library's, project, me),
    /// with its state and its findings over the laid-out blocks.
    List,
    /// One rule judged over every laid-out block, saving nothing: by its
    /// full ID, or as JSON ('{…}', @FILE or -), taken as a project rule.
    Test { rule: String },
}

impl LintRuleCmd {
    /// Whether it writes the person's own rules: on this machine, never
    /// through a session.
    fn personal(&self) -> bool {
        match self {
            LintRuleCmd::Add { layer, .. } => layer.personal,
            LintRuleCmd::Edit { full, .. } | LintRuleCmd::Remove { full, .. } => {
                full.starts_with("me:")
            }
            LintRuleCmd::Show { .. } | LintRuleCmd::List | LintRuleCmd::Test { .. } => false,
        }
    }
}

/// Properties set and removed, as flags.
#[derive(Args)]
struct PropertyFlags {
    /// NAME=VALUE: a property (text) to set; repeat for more. Text on
    /// sheets and designator formats read it as {NAME}.
    #[arg(long = "property", value_parser = pair, value_name = "NAME=VALUE")]
    set: Vec<(String, String)>,
    /// A property to remove; repeat for more.
    #[arg(long = "unset-property", value_name = "NAME")]
    unset: Vec<String>,
}

impl PropertyFlags {
    fn map(&self) -> serde_json::Map<String, Value> {
        settings(&self.set, &self.unset)
    }
}

#[derive(Subcommand)]
enum ProjectCmd {
    /// Set the project's properties (the outermost level every block's
    /// text and designator formats read) and its schematic sheet.
    Edit {
        #[command(flatten)]
        properties: PropertyFlags,
        /// The paper every sheet is laid out to fit: a4, a3, a2, a1, a0,
        /// ansi_a to ansi_e (a3 by default).
        #[arg(long, value_name = "SIZE")]
        sheet_size: Option<String>,
        /// landscape (the default) or portrait.
        #[arg(long)]
        orientation: Option<String>,
        /// Paper fit: each sheet on the smallest of --sizes that holds it
        /// (true, the default), or every sheet on --sheet-size (false).
        #[arg(long, value_name = "true|false")]
        fit: Option<bool>,
        /// The papers paper fit takes, comma separated, up to
        /// --sheet-size (a4,a3 by default).
        #[arg(long, value_name = "SIZES")]
        sizes: Option<String>,
        /// The library project (an alias) whose style.json is the
        /// organisation's style; "" for none.
        #[arg(long)]
        style_from: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
}

/// A JSON enum value as typed.
fn named<T: serde::de::DeserializeOwned>(what: &str, s: &str, choices: &str) -> Result<T> {
    serde_json::from_value(json!(s))
        .map_err(|_| Error::new(Code::Usage, format!("{s:?} isn't a {what}: {choices}")))
}

/// How an instance's occurrences' designators are named, as flags.
#[derive(Args)]
struct ChannelFlags {
    /// A designator format ("{refdes}_{stack_letter}",
    /// "{prefix}{number + stack_index * 100}{rest}") or a preset:
    /// suffix_letter, suffix_index, offset_hundreds, prefix_block.
    #[arg(long, conflicts_with_all = ["suffix", "offset"])]
    refdes: Option<String>,
    /// Reference designators of this instance's occurrences take this
    /// suffix (R5 becomes R5_A).
    #[arg(long, conflicts_with = "offset")]
    suffix: Option<String>,
    /// ... or have this added to their number (R5 becomes R105).
    #[arg(long)]
    offset: Option<u32>,
}

impl ChannelFlags {
    fn format(&self) -> Option<String> {
        use ryueda::conn::Channel;
        match (&self.refdes, &self.suffix, self.offset) {
            (Some(f), _, _) => Some(f.clone()),
            (None, Some(s), _) => Some(Channel::Suffix(s.clone()).format()),
            (None, None, Some(n)) => Some(Channel::Offset(n).format()),
            (None, None, None) => None,
        }
    }
}

#[derive(Subcommand)]
enum InstanceCmd {
    /// Place block --of in a block.
    Add {
        block: String,
        #[arg(long)]
        of: String,
        #[arg(long)]
        id: Option<String>,
        /// PORT=NET: a port of the placed block onto a net here (by ID or
        /// name, rail:<name>, port:<name>, nc); repeat for more.
        #[arg(long = "port", value_parser = pair)]
        ports: Vec<(String, String)>,
        #[command(flatten)]
        channel: ChannelFlags,
        #[command(flatten)]
        expect: Expect,
    },
    /// Change an instance's (<block>/<instance>) ports, channel rule and
    /// overrides.
    Edit {
        instance: String,
        #[arg(long = "port", value_parser = pair)]
        ports: Vec<(String, String)>,
        /// Leave this port unconnected; repeat for more.
        #[arg(long = "unport", value_name = "PORT")]
        unport: Vec<String>,
        #[command(flatten)]
        channel: ChannelFlags,
        /// Drop the channel rule.
        #[arg(long = "no-refdes")]
        no_refdes: bool,
        /// PATH=REFDES: an occurrence below the instance; repeat for more.
        #[arg(long = "override", value_parser = pair)]
        overrides: Vec<(String, String)>,
        #[arg(long = "unoverride", value_name = "PATH")]
        unoverride: Vec<String>,
        #[command(flatten)]
        properties: PropertyFlags,
        #[command(flatten)]
        expect: Expect,
    },
    /// Delete an instance.
    Delete {
        instance: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// An instance with its connections and faults.
    Show { instance: String },
}

/// `NAME=VALUE` pairs and names to drop as a JSON object of strings and
/// nulls.
fn settings(set: &[(String, String)], drop: &[String]) -> serde_json::Map<String, Value> {
    let mut m = serde_json::Map::new();
    for (k, v) in set {
        m.insert(k.clone(), json!(v));
    }
    for k in drop {
        m.insert(k.clone(), Value::Null);
    }
    m
}

/// A port's direction, as typed.
fn direction(s: &str) -> Result<ryueda::conn::Direction> {
    serde_json::from_value(json!(s)).map_err(|_| {
        Error::new(
            Code::Usage,
            format!("{s:?} isn't a direction: in, out, bidirectional, power or passive"),
        )
    })
}

/// A list of nets as typed: `A,B,C`.
fn nets(s: &str) -> Vec<String> {
    s.split(',')
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

#[derive(Subcommand)]
enum GitCmd {
    /// Tell Git to read ryueda's files through ryueda: the textconv entry,
    /// in this repository's config with merge.renames=false, or with
    /// --global in yours (the installers do that).
    Install {
        #[arg(long)]
        global: bool,
    },
    /// Print a ryueda file as one line per value, for `git diff` (Git's
    /// textconv): plain text, not JSON.
    Textconv { file: PathBuf },
    /// The .gitattributes lines ryueda's drivers need, relative to a
    /// project folder, as JSON: what `init` and `git install` write, for a
    /// tool that sets up a clone itself (the hosted review service).
    Attributes,
    /// Merge three versions of a ryueda file value by value, for Git's
    /// merge (`merge.ryueda.driver`): writes the result over OURS and exits
    /// 0, or 1 when conflicts are left in it. Prints nothing.
    MergeDriver {
        /// The common ancestor's version (empty when both sides added it).
        base: PathBuf,
        /// Ours, which the result replaces.
        ours: PathBuf,
        theirs: PathBuf,
        /// The file's path in the repository, as Git names it.
        path: Option<String>,
    },
    /// The project's Git commits, newest first, and what is uncommitted.
    /// Read-only.
    Log {
        #[arg(long, default_value_t = 50)]
        limit: usize,
    },
}

#[derive(Subcommand)]
enum ReviewCmd {
    /// The pull request's checks, renders and threads (the branch's own
    /// pull request unless named).
    Status { pr: Option<u64> },
    /// Its comment threads; --open for those not resolved.
    Threads {
        pr: Option<u64>,
        #[arg(long)]
        open: bool,
    },
    /// Start a thread pinned to a thread anchor (<design>:<block>/<object>,
    /// or <design>:<block>/sheet:<id>).
    Comment {
        #[arg(value_name = "REF")]
        reference: String,
        text: String,
        #[arg(long)]
        pr: Option<u64>,
        /// The commit the anchor was read at (the pull request's head by
        /// default).
        #[arg(long)]
        commit: Option<String>,
        /// The project's folder in the repository, when two projects have
        /// the part (the service asks for it then).
        #[arg(long, value_name = "PATH")]
        project: Option<String>,
    },
    /// Reply in a thread.
    Reply { thread: String, text: String },
    /// Resolve a thread.
    Resolve { thread: String },
    /// Reopen a thread.
    Reopen { thread: String },
    /// Merge the base into the pull request's head with ryueda's driver
    /// (Merge in), when GitHub's line merge conflicts and ryueda's doesn't.
    Update { pr: Option<u64> },
    /// Download the sheets and boards before and after into a folder.
    Renders {
        pr: Option<u64>,
        #[arg(long, value_name = "DIR")]
        out: PathBuf,
    },
    /// What the release records the pull request proposes still need,
    /// and what blocks them.
    Approvals { pr: Option<u64> },
    /// A board's or a design's release package on the service: get it
    /// (download and verify it against this clone), have it built, or
    /// share it.
    #[command(subcommand)]
    Package(ReviewPackageCmd),
    /// A design's review brief (ryueda 12.F), the project's only design
    /// unless named: what a reviewer needs in one answer (blocks,
    /// components with their part data and datasheets, nets with their
    /// intent, ERC, testbench, and with --board DRC, SI and PI findings with
    /// waivers, the checklists' findings and coverage, recorded reviews).
    /// --out DIR writes each block's sheets and the board as SVG and PNG.
    /// --board alone briefs the board's design; a board of another design
    /// than --design is refused (invalid_param).
    /// Read-only; the same project gives the same brief, byte for byte.
    Brief {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        board: Option<String>,
        #[arg(long, value_name = "DIR")]
        out: Option<PathBuf>,
    },
    /// Design review's checklists (ryueda 12.F): the built-in checks every
    /// design gets and the project's checklist files.
    #[command(subcommand)]
    Checklist(ReviewChecklistCmd),
    /// Recorded reviews (ryueda 12.F): review/<id>.json, a reviewer's
    /// findings against stable references (<block>/<object>). `check`
    /// lists each open finding of severity error as an error, and one
    /// whose references no longer resolve as review_stale.
    #[command(subcommand)]
    Record(ReviewRecordCmd),
}

#[derive(Subcommand)]
enum CommentCmd {
    /// Pin a comment to references (<block>/<component>, <block>/<net>,
    /// <block>/<component>/<pin>, a board's <board>:<refdes>,
    /// <board>:<refdes>/<pad>, <board>:track/<id>, <board>:via/<id>,
    /// <board>:pour/<id>, <board>:net:<name>…) or an area
    /// (--area <board>:X0,Y0,X1,Y1 or <block>/<sheet>:X0,Y0,X1,Y1, in mm
    /// unless a unit is given). With --request it asks the agent to do
    /// or answer something, and --suggest gives one write it suggests
    /// (`{"method": …, "params": …}`: the text, @FILE, or - for stdin),
    /// checked as a dry run.
    Add {
        refs: Vec<String>,
        #[arg(long)]
        text: String,
        #[arg(long)]
        request: bool,
        #[arg(long, value_name = "WHERE")]
        area: Vec<String>,
        /// One write the comment suggests, `{"method": …, "params": …}`,
        /// checked as a dry run: the text, @FILE reads it from FILE, -
        /// from stdin.
        #[arg(long, value_name = "JSON")]
        suggest: Option<String>,
        #[arg(long)]
        id: Option<String>,
    },
    /// A comment whole, with where its pins are drawn now.
    Show { comment: String },
    /// Reply in a comment's thread.
    Reply {
        comment: String,
        #[arg(long)]
        text: String,
    },
    /// Take an open comment on: others see you working on it.
    Claim { comment: String },
    /// Settle a comment: --note what was done, --change the activity
    /// entry of the write that did it (`ryueda history` lists them), or
    /// --commit. An assumption takes --verdict confirmed (with
    /// --evidence) or corrected.
    Resolve {
        comment: String,
        #[arg(long)]
        note: Option<String>,
        #[arg(long = "change", value_name = "SEQ")]
        activity: Option<u64>,
        #[arg(long)]
        commit: Option<String>,
        #[arg(long)]
        verdict: Option<String>,
        #[arg(long)]
        evidence: Option<String>,
    },
    /// Reject a comment, saying why (--note).
    Reject {
        comment: String,
        #[arg(long)]
        note: String,
    },
    /// Open a settled or claimed comment again.
    Reopen { comment: String },
    /// Change your own open, unclaimed comment: its words, what confirms
    /// an assumption, or (with references) its pins.
    Edit {
        comment: String,
        refs: Vec<String>,
        #[arg(long)]
        text: Option<String>,
        /// An assumption's new words for what would confirm it.
        #[arg(long = "confirm-with", value_name = "TEXT")]
        confirm_with: Option<String>,
    },
    /// Delete your own open, unclaimed comment.
    Delete { comment: String },
    /// Make a request's suggested write and resolve the request, as one
    /// change; refused as comment_stale once the revisions it was made
    /// at have moved.
    Apply { comment: String },
}

/// A comment's type as the CLI names it.
fn comment_type(text: &str) -> Result<ryueda::comment::Type> {
    serde_json::from_value(json!(text)).map_err(|_| {
        Error::new(
            Code::InvalidParam,
            format!("{text} isn't a comment type: comment, request or assumption"),
        )
        .with("param", "type")
    })
}

/// `--area <board>:X0,Y0,X1,Y1` or `<block>/<sheet>:X0,Y0,X1,Y1`, lengths
/// in mm unless a unit is given.
fn comment_area(text: &str) -> Result<ryueda::comment::Asked> {
    let usage = || {
        Error::new(
            Code::InvalidParam,
            format!("{text} isn't an area: <board>:X0,Y0,X1,Y1 or <block>/<sheet>:X0,Y0,X1,Y1"),
        )
        .with("param", "area")
    };
    let (place, coords) = text.rsplit_once(':').ok_or_else(usage)?;
    let n: Vec<i64> = coords
        .split(',')
        .map(|c| ryueda::coord::nm(&json!(c.trim()), Unit::Mm))
        .collect::<Result<_>>()?;
    let [x0, y0, x1, y1] = <[i64; 4]>::try_from(n).map_err(|_| usage())?;
    let bbox = [[x0.min(x1), y0.min(y1)], [x0.max(x1), y0.max(y1)]];
    let area = match place.split_once('/') {
        Some((block, sheet)) => ryueda::comment::Area {
            board: None,
            block: Some(block.to_owned()),
            sheet: Some(sheet.to_owned()),
            bbox,
        },
        None => ryueda::comment::Area {
            board: Some(place.to_owned()),
            block: None,
            sheet: None,
            bbox,
        },
    };
    Ok(ryueda::comment::Asked {
        reference: None,
        area: Some(area),
        field: None,
    })
}

fn asked_refs(refs: &[String], field: Option<&String>) -> Vec<ryueda::comment::Asked> {
    refs.iter()
        .map(|r| ryueda::comment::Asked {
            reference: Some(r.clone()),
            area: None,
            field: field.cloned(),
        })
        .collect()
}

#[derive(Subcommand)]
enum ReviewRecordCmd {
    /// Open a review of a design (the project's only one unless named),
    /// by you (its author is your participant name: RYUEDA_PARTICIPANT,
    /// or `agent`): it notes the project's revision, and --board's.
    Add {
        #[arg(long)]
        design: Option<String>,
        #[arg(long)]
        board: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Record a finding in a review, open: --code any check's (ERC's,
    /// the built-in checks', DRC's, SI's, PI's, sim_measure), a
    /// checklist's (review_bus_pullup, …, review_checklist) or review_note,
    /// --severity error or warning (warning by default), --ref what it is
    /// about (repeat; each must resolve: <block>/<component>,
    /// <block>/<component>/<pin>, <block>/<net>, a check finding's
    /// <design>:<path> or <design>:<path>/<pin>, or a board's object as
    /// its findings name it: <board>:<refdes>, <board>:<refdes>/<pad>,
    /// <board>:track/<id>, <board>:via/<id>, …), --message what you found.
    /// Or --from a check finding's ID (as `check` or `review brief`
    /// lists it) to adopt it: its code, severity, refs and message come
    /// with it (--severity and --message override), and the record says
    /// where it came from; --board names the board whose findings it is
    /// in (the review's, or the project's one board, by default).
    /// --dry-run judges it without recording it.
    Finding {
        review: String,
        #[arg(long, required_unless_present = "from", conflicts_with = "from")]
        code: Option<String>,
        #[arg(long)]
        severity: Option<String>,
        #[arg(
            long = "ref",
            value_name = "REF",
            required_unless_present = "from",
            conflicts_with = "from"
        )]
        refs: Vec<String>,
        #[arg(long, required_unless_present = "from")]
        message: Option<String>,
        #[arg(long)]
        id: Option<String>,
        #[arg(long, value_name = "FINDING")]
        from: Option<String>,
        #[arg(long)]
        board: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Edit a recorded finding in place, its ID kept: --code, --severity,
    /// --message, --ref (repeat; replaces its refs), --add-ref and
    /// --remove-ref. Its refs must resolve as `finding`'s do. An adopted
    /// finding (`--from`) whose code or refs change is unlinked: your
    /// own finding from then on. --dry-run judges it without writing.
    Edit {
        review: String,
        finding: String,
        #[arg(long)]
        code: Option<String>,
        #[arg(long)]
        severity: Option<String>,
        #[arg(long)]
        message: Option<String>,
        #[arg(
            long = "ref",
            value_name = "REF",
            conflicts_with_all = ["add_refs", "remove_refs"]
        )]
        refs: Vec<String>,
        #[arg(long = "add-ref", value_name = "REF")]
        add_refs: Vec<String>,
        #[arg(long = "remove-ref", value_name = "REF")]
        remove_refs: Vec<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Give a review's verdict: ready, ready_with_changes or not_ready,
    /// with --summary why, at the files' revisions now (given again, it
    /// replaces the last). The design's newest not_ready verdict is an
    /// error in `check` and stops a release until a new verdict is given;
    /// a verdict reads stale once the files move.
    Verdict {
        review: String,
        #[arg(value_parser = ["ready", "ready_with_changes", "not_ready"])]
        verdict: String,
        #[arg(long)]
        summary: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Resolve a recorded finding (it was fixed), optionally saying how.
    Resolve {
        review: String,
        finding: String,
        #[arg(long)]
        reason: Option<String>,
        #[command(flatten)]
        expect: Expect,
    },
    /// Waive a recorded finding: accepted as it is, with --reason.
    Waive {
        review: String,
        finding: String,
        #[arg(long)]
        reason: String,
        #[command(flatten)]
        expect: Expect,
    },
    /// Each recorded review: its author, design and findings' counts.
    List,
    /// A recorded review whole, each finding with any references that no
    /// longer resolve.
    Show { review: String },
}

#[derive(Subcommand)]
enum ReviewChecklistCmd {
    /// Run a design's checklists (the project's only design unless named):
    /// each finding (review_bus_pullup, review_reset_floating,
    /// review_regulator_caps, review_crystal_load, review_usb_c_cc,
    /// review_connector_esd, review_unused_input, review_led_current,
    /// review_divider_ratio, review_checklist), all warnings, and each
    /// check's coverage: what it judged and what it skipped for want of
    /// data. With --board, `near` checks measure on that board; without
    /// one they are skipped no_board. Read-only.
    Run {
        #[arg(long)]
        design: Option<String>,
        /// The board `near` checks measure distances on.
        #[arg(long)]
        board: Option<String>,
    },
    /// The built-in checks' codes and the project's checklist files
    /// (review/checklists/<id>.json), each with its checks and faults.
    List,
}

#[derive(Subcommand)]
enum ReviewPackageCmd {
    /// Download a release's package and verify it against this clone, offline.
    Get {
        part: String,
        label: String,
        /// The zip to write; <part>-<label>.zip here if left out.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Have the service build a release's package that has none, or retry
    /// one that hit a limit (repo admin).
    Build { part: String, label: String },
    /// An expiring link to a release's package for someone without access
    /// (repo write): a fabricator gets the board's files this way.
    Share {
        part: String,
        label: String,
        /// How long it lasts, 1 to 30 days (7 if left out).
        #[arg(long)]
        days: Option<u64>,
    },
}

#[derive(Subcommand)]
enum MergeCmd {
    /// Everything that blocks the merge's commit: conflicts in files'
    /// records, paths Git left unmerged and layouts to merge, each with the
    /// side that caused it, its choices and its repairs.
    Status {
        /// As Git's hooks run it: check every ryueda project the merge
        /// concerns, print what is unresolved for people, and exit 1 if
        /// anything is. Outside a merge it exits 0 at once.
        #[arg(long)]
        hook: bool,
        /// Every entry of `already_failing` under `items`, beside its
        /// groups by code.
        #[arg(long)]
        full: bool,
    },
    /// Settle conflicts with one side's value, a value of your own, or a
    /// planned repair, as one logged, undoable change: every ID given takes
    /// the same choice (a block's layout areas are settled together).
    /// Marking files resolved (git add) and committing are yours.
    #[command(group = clap::ArgGroup::new("how").required(true))]
    Resolve {
        /// Conflict IDs, as `merge status` gives them.
        #[arg(required = true)]
        conflicts: Vec<String>,
        #[arg(long, group = "how")]
        ours: bool,
        #[arg(long, group = "how")]
        theirs: bool,
        /// A JSON value to put in place (text that isn't JSON is a string).
        /// @FILE reads it from FILE, - from stdin (a string starting with @ is written as JSON, '"@x"').
        #[arg(long, group = "how", value_name = "JSON")]
        value: Option<String>,
        /// A planned repair's ID.
        #[arg(long, group = "how", value_name = "ID")]
        repair: Option<String>,
        /// Fail with `conflict` unless the first conflict's board (for a
        /// board item or a file under boards/), block, or the project (for
        /// any other file) is still at this revision.
        /// Refused (`invalid_param`) while ryueda.json holds a conflict
        /// record: the project has no revision until it is settled.
        #[arg(long = "expect", value_name = "REVISION")]
        expect: Option<String>,
    },
}

#[derive(Subcommand)]
enum DaemonCmd {
    /// Serve the project (the CLI starts this itself).
    Run {
        /// Seconds idle before it exits.
        #[arg(long)]
        idle_timeout: Option<u64>,
    },
    /// Whether the project's daemon is running, and its details.
    Status {
        /// What the daemon spent by request method: time waiting for its
        /// lock, holding it, and publishing.
        #[arg(long)]
        timings: bool,
    },
    Stop {
        /// Every ryueda daemon of this user.
        #[arg(long)]
        all: bool,
    },
}

fn pair(s: &str) -> core::result::Result<(String, String), String> {
    s.split_once('=')
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .ok_or_else(|| format!("{s:?} isn't name=value"))
}

fn unit(s: &str) -> core::result::Result<Unit, String> {
    Unit::parse(s).ok_or_else(|| format!("unknown unit {s:?}: m, cm, mm, um, in or ft"))
}

/// The request a command sends, for those that are requests.
/// `p` as an absolute path, relative to `here` (where the CLI runs as if
/// started), for the daemon, which has no folder of the caller's.
fn absolute(here: &std::path::Path, p: &std::path::Path) -> String {
    let joined = here.join(p);
    let p = joined.canonicalize().unwrap_or(joined);
    ryueda::source::plain(p).to_string_lossy().into_owned()
}

fn request(cmd: &Command, here: &std::path::Path) -> Result<Option<Request>> {
    let all = |list: &[PathBuf]| list.iter().map(|p| absolute(here, p)).collect::<Vec<_>>();
    Ok(Some(match cmd {
        Command::Import(ImportCmd::Kicad {
            paths,
            footprints,
            models,
            spice,
            into,
            dry_run,
            expect,
        }) => Request::ImportKicad {
            paths: all(paths),
            footprints: all(footprints),
            models: all(models),
            spice: all(spice),
            into: into.clone(),
            dry_run: *dry_run,
            expected_revision: expect.expect.clone(),
        },
        Command::Import(ImportCmd::Altium {
            paths,
            id,
            continuation,
            mechanical,
            into,
            dry_run,
            expect,
        }) => Request::ImportAltium {
            paths: all(paths),
            id: id.clone(),
            continuation: continuation.as_ref().map(|c| all(std::slice::from_ref(c)).remove(0)),
            mechanical: mechanical
                .iter()
                .map(|m| match m.split_once('=') {
                    Some((n, l)) => (n.trim().to_owned(), l.trim().to_owned()),
                    None => (m.clone(), String::new()),
                })
                .collect(),
            into: into.clone(),
            dry_run: *dry_run,
            expected_revision: expect.expect.clone(),
        },
        Command::Import(ImportCmd::Design {
            path,
            format,
            name,
            layout,
            design,
            board,
            pcb,
            dry_run,
            expect,
            ..
        }) => Request::ImportDesign {
            design: design.clone(),
            board: board.clone(),
            pcb: pcb.as_ref().map(|p| absolute(here, p)),
            path: absolute(here, path),
            format: format.clone(),
            name: name.clone(),
            layout: match layout.as_deref() {
                Some("fresh") => ryueda::import::record::Layout::Fresh,
                _ => ryueda::import::record::Layout::Keep,
            },
            dry_run: *dry_run,
            expected_revision: expect.expect.clone(),
        },
        Command::Import(ImportCmd::Update {
            name,
            take,
            files,
            dry_run,
            expect,
            ..
        }) => Request::ImportUpdate {
            name: name.clone(),
            take_all: take.is_some() && files.is_empty(),
            take_source: if take.is_some() { files.clone() } else { Vec::new() },
            dry_run: *dry_run,
            expected_revision: expect.expect.clone(),
        },
        Command::Import(ImportCmd::Check { name, .. }) => Request::ImportCheck { name: name.clone() },
        Command::Import(ImportCmd::List) => Request::ImportList {},
        Command::Import(ImportCmd::Show { name, check }) => Request::ImportShow {
            name: name.clone(),
            check: *check,
        },
        Command::Import(ImportCmd::Forget { name, expect }) => Request::ImportForget {
            name: name.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Info => Request::ProjectInfo {},
        Command::Project(ProjectCmd::Edit {
            properties,
            sheet_size,
            orientation,
            fit,
            sizes,
            style_from,
            expect,
        }) => Request::ProjectEdit {
            style_from: style_from.clone(),
            fit: *fit,
            sizes: sizes
                .as_deref()
                .map(|list| {
                    list.split(',')
                        .map(|s| {
                            ryueda::project::PaperSize::parse(s.trim()).ok_or_else(|| {
                                Error::new(
                                    Code::InvalidParam,
                                    format!("{s:?} isn't a paper size: a4, a3, a2, a1, a0, ansi_a, ansi_b, ansi_c, ansi_d, ansi_e"),
                                )
                            })
                        })
                        .collect::<Result<Vec<_>>>()
                })
                .transpose()?,
            properties: properties.map(),
            sheet_size: sheet_size
                .as_deref()
                .map(|s| {
                    named(
                        "sheet size",
                        s,
                        "a4, a3, a2, a1, a0, ansi_a, ansi_b, ansi_c, ansi_d, ansi_e",
                    )
                })
                .transpose()?,
            orientation: orientation
                .as_deref()
                .map(|s| named("orientation", s, "landscape or portrait"))
                .transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Lib(LibCmd::Add {
            alias,
            path,
            url,
            in_repo,
            expect,
        }) => Request::LibAdd {
            alias: alias.clone(),
            path: path.clone().or_else(|| in_repo.clone()).unwrap_or_default(),
            url: url.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Lib(LibCmd::Fetch { aliases }) => Request::LibFetch {
            aliases: aliases.clone(),
        },
        Command::Lib(LibCmd::Update {
            aliases,
            to,
            offline,
            dry_run,
            expect,
        }) => Request::LibUpdate {
            aliases: aliases.clone(),
            to: to.clone(),
            offline: *offline,
            dry_run: *dry_run,
            expected_revision: expect.expect.clone(),
        },
        Command::Lib(LibCmd::List) => Request::LibList {},
        Command::Lib(LibCmd::Outdated) => Request::LibOutdated {},
        Command::Lib(LibCmd::Uses { rev }) => Request::LibUses {
            rev: rev.rev.clone(),
        },
        Command::Lib(LibCmd::Parts { alias }) => Request::LibParts {
            alias: alias.clone(),
        },
        Command::Lib(LibCmd::Pin {
            components,
            label,
            latest,
            working,
            style,
            expect,
        }) => Request::LibPin {
            components: components.clone(),
            label: label.clone(),
            latest: *latest,
            working: *working,
            style: *style,
            expected_revision: expect.expect.clone(),
        },
        Command::Lib(LibCmd::Check {
            library,
            symbol,
            footprint,
            summary,
            codes,
            rev,
        }) => Request::LibCheck {
            library: library.clone(),
            symbol: symbol.clone(),
            footprint: footprint.clone(),
            summary: *summary,
            codes: codes.clone(),
            rev: rev.rev.clone(),
        },
        Command::Symbol(SymbolCmd::Create {
            name,
            id,
            units,
            ops,
            class,
            template,
            pins,
            from_pins,
            expect,
        }) => {
            let pin_table = match from_pins {
                Some(f) => {
                    let path = here.join(f);
                    let text =
                        std::fs::read_to_string(&path).map_err(|e| Error::io(&path, &e))?;
                    ryueda::pintable::read(&text)?
                }
                None => Vec::new(),
            };
            Request::SymbolCreate {
                name: name.clone(),
                id: id.clone(),
                units: *units,
                ops: json_typed("--ops", "/ops", ops)?,
                class: class.clone(),
                template: template.clone(),
                pins: json_typed("--pins", "/pins", pins)?,
                pin_table,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Symbol(SymbolCmd::Edit {
            symbol,
            name,
            units,
            ops,
            class,
            expect,
        }) => Request::SymbolEdit {
            symbol: symbol.clone(),
            name: name.clone(),
            units: *units,
            ops: json_typed("--ops", "/ops", ops)?,
            class: class.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Symbol(SymbolCmd::Show { symbol, rev }) => Request::SymbolShow {
            symbol: symbol.clone(),
            rev: rev.rev.clone(),
        },
        Command::Symbol(SymbolCmd::List { library }) => Request::SymbolList {
            library: library.clone(),
        },
        Command::Symbol(SymbolCmd::Scene { symbol, theme }) => Request::SymbolScene {
            symbol: symbol.clone(),
            theme: theme
                .as_deref()
                .map(|t| named("theme", t, "light, dark"))
                .transpose()?,
        },
        Command::Symbol(SymbolCmd::Render {
            symbol,
            out,
            theme,
            scale,
            format,
        }) => Request::SymbolRender {
            symbol: symbol.clone(),
            theme: theme
                .as_deref()
                .map(|t| named("theme", t, "light, dark"))
                .transpose()?,
            scale: *scale,
            format: picture_format(format.as_deref(), out)?,
        },
        Command::Symbol(SymbolCmd::Delete { symbol, expect }) => Request::SymbolDelete {
            symbol: symbol.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::History { limit, before } => Request::ActivityLog {
            limit: *limit,
            before: *before,
        },
        Command::Participants => Request::ParticipantList {},
        Command::Git(GitCmd::Log { limit }) => Request::HistoryLog {
            limit: Some(*limit),
        },
        Command::Compare { rev: None, off: false, participant } => Request::CompareGet {
            participant: participant.clone(),
        },
        Command::Compare { rev, off, participant } => Request::CompareSet {
            rev: rev.clone(),
            off: *off,
            participant: participant.clone(),
        },
        Command::Comment(c) => match c {
            CommentCmd::Add {
                refs,
                text,
                request,
                area,
                suggest,
                id,
            } => {
                let mut pins = asked_refs(refs, None);
                for a in area {
                    pins.push(comment_area(a)?);
                }
                if pins.is_empty() {
                    return Err(Error::new(
                        Code::Usage,
                        "pin the comment to references or an --area",
                    ));
                }
                Request::CommentAdd {
                    kind: Some(if *request || suggest.is_some() {
                        ryueda::comment::Type::Request
                    } else {
                        ryueda::comment::Type::Comment
                    }),
                    text: text.clone(),
                    confirm: None,
                    pins,
                    view: None,
                    suggest: suggest
                        .as_deref()
                        .map(|s| json_typed("--suggest", "/suggest", s))
                        .transpose()?,
                    id: id.clone(),
                }
            }
            CommentCmd::Show { comment } => Request::CommentShow {
                comment: comment.clone(),
            },
            CommentCmd::Reply { comment, text } => Request::CommentReply {
                comment: comment.clone(),
                text: text.clone(),
            },
            CommentCmd::Claim { comment } => Request::CommentClaim {
                comment: comment.clone(),
            },
            CommentCmd::Resolve {
                comment,
                note,
                activity,
                commit,
                verdict,
                evidence,
            } => Request::CommentResolve {
                comment: comment.clone(),
                note: note.clone(),
                activity: *activity,
                commit: commit.clone(),
                verdict: verdict
                    .as_deref()
                    .map(|v| {
                        serde_json::from_value(json!(v)).map_err(|_| {
                            Error::new(
                                Code::InvalidParam,
                                format!("{v} isn't a verdict: confirmed or corrected"),
                            )
                            .with("param", "verdict")
                        })
                    })
                    .transpose()?,
                evidence: evidence.clone(),
            },
            CommentCmd::Reject { comment, note } => Request::CommentReject {
                comment: comment.clone(),
                note: note.clone(),
            },
            CommentCmd::Reopen { comment } => Request::CommentReopen {
                comment: comment.clone(),
            },
            CommentCmd::Edit {
                comment,
                refs,
                text,
                confirm_with,
            } => Request::CommentEdit {
                comment: comment.clone(),
                text: text.clone(),
                confirm: confirm_with.clone(),
                pins: (!refs.is_empty()).then(|| asked_refs(refs, None)),
            },
            CommentCmd::Delete { comment } => Request::CommentDelete {
                comment: comment.clone(),
            },
            CommentCmd::Apply { comment } => Request::CommentApply {
                comment: comment.clone(),
            },
        },
        Command::Comments {
            open,
            kind,
            by,
            reference,
        } => Request::CommentList {
            open: *open,
            kind: kind.as_deref().map(comment_type).transpose()?,
            by: by.clone(),
            reference: reference.clone(),
        },
        Command::Assume {
            refs,
            text,
            field,
            id,
        } => Request::CommentAdd {
            kind: Some(ryueda::comment::Type::Assumption),
            text: text.clone(),
            // `--confirm` is the global flag's, filled in by `run`.
            confirm: None,
            pins: asked_refs(refs, field.as_ref()),
            view: None,
            suggest: None,
            id: id.clone(),
        },
        Command::Select {
            refs,
            add,
            remove,
            clear,
            query,
            board,
            block,
        } => {
            if (refs.is_empty() && query.is_none()) != *clear {
                return Err(Error::new(
                    Code::Usage,
                    "name references to select, or --clear, not both",
                ));
            }
            Request::SelectionSet {
                refs: refs.clone(),
                query: query.clone().map(serde_json::Value::String),
                board: board.clone(),
                block: block.clone(),
                mode: if *add {
                    SelectMode::Add
                } else if *remove {
                    SelectMode::Remove
                } else {
                    SelectMode::Replace
                },
            }
        }
        Command::Selection { of } => Request::SelectionGet {
            participant: of.clone(),
        },
        Command::Highlight {
            refs,
            style,
            label,
            clear,
        } => {
            let style = style
                .as_deref()
                .map(|s| named("style", s, "pending, changed, note"))
                .transpose()?;
            match (*clear, refs.is_empty()) {
                (true, true) => Request::HighlightClear { style },
                (false, false) => Request::HighlightSet {
                    refs: refs.clone(),
                    style: style.unwrap_or_default(),
                    label: label.clone(),
                },
                _ => {
                    return Err(Error::new(
                        Code::Usage,
                        "name references to highlight, or --clear, not both",
                    ));
                }
            }
        }
        Command::Status { text, refs } => Request::ActivitySet {
            status: text.clone(),
            refs: refs.clone(),
        },
        Command::View { cmd: None, of } => Request::ViewGet {
            participant: of.clone(),
        },
        Command::View {
            cmd:
                Some(ViewCmd::Set {
                    design,
                    block,
                    sheet,
                    layer,
                    centre,
                    zoom,
                }),
            ..
        } => Request::ViewSet {
            design: design.clone(),
            block: block.clone(),
            sheet: sheet.clone(),
            layer: layer.clone(),
            board: None,
            camera: match (centre, zoom) {
                (Some(c), Some(z)) => Some(ryueda::view::Camera {
                    centre_nm: point_nm(c)?,
                    zoom_nm_per_pt: *z,
                }),
                _ => None,
            },
        },
        Command::View {
            cmd:
                Some(ViewCmd::Show {
                    reference,
                    participant,
                }),
            ..
        } => Request::ViewShow {
            reference: reference.clone(),
            participant: participant.clone(),
        },
        Command::Batch { file, expect, .. } => {
            let given = if file == "-" {
                "-".to_owned()
            } else {
                format!("@{}", here.join(file).display())
            };
            let text = flag_text("batch", &given).map_err(|e| e.with("path", file))?;
            let f = ryueda::batch::read(&text)?;
            let mut params = json!({"ops": f.ops});
            if let Some(e) = expect.expect.clone().or(f.expect) {
                params["expect"] = json!(e);
            }
            ryueda::client::absolute_params("batch", &mut params, here);
            // The file's own preview joins the global flags (`run`).
            BATCH_PREVIEW.with(|p| p.set((f.dry_run, f.brief, f.allow_errors)));
            Request::from_rpc("batch", Some(params))?
        }
        Command::Undo { entry } => Request::Undo { entry: *entry },
        Command::Redo { entry } => Request::Redo { entry: *entry },
        Command::Footprint(FootprintCmd::Show { footprint }) => Request::FootprintShow {
            footprint: footprint.clone(),
        },
        Command::Footprint(FootprintCmd::Create { name, id, from, mount, height, ops, expect }) => {
            Request::FootprintCreate {
                name: name.clone(),
                id: id.clone(),
                from: from.clone(),
                mount: mount.clone(),
                height: height.clone(),
                ops: json_typed("--ops", "/ops", ops)?,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Footprint(FootprintCmd::Edit {
            footprint, name, description, tags, no_tags, mount, flags, no_flags, height, ops, expect,
        }) => {
            let list = |none: bool, v: &Vec<String>| match (none, v.is_empty()) {
                (true, _) => Some(Vec::new()),
                (false, true) => None,
                (false, false) => Some(v.clone()),
            };
            Request::FootprintEdit {
                footprint: footprint.clone(),
                name: name.clone(),
                description: description.clone(),
                tags: list(*no_tags, tags),
                mount: mount.clone(),
                flags: list(*no_flags, flags),
                height: height.clone(),
                ops: json_typed("--ops", "/ops", ops)?,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Footprint(FootprintCmd::Delete { footprint, expect }) => Request::FootprintDelete {
            footprint: footprint.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Footprint(FootprintCmd::Render { footprint, out, layers, side, size, format }) => {
            Request::FootprintRender {
                footprint: footprint.clone(),
                layers: layers.clone(),
                side: side.clone(),
                size: *size,
                format: match picture_format(format.as_deref(), out)? {
                    ryueda::schemcmd::Format::Png => "png",
                    ryueda::schemcmd::Format::Svg => "svg",
                }
                .to_owned(),
            }
        }
        Command::Footprint(FootprintCmd::List { library }) => Request::FootprintList {
            library: library.clone(),
        },
        Command::Footprint(FootprintCmd::Scene { footprint }) => Request::FootprintScene {
            footprint: footprint.clone(),
        },
        Command::Libcomp(LibcompCmd::Create {
            name,
            id,
            fields,
            with,
            pins,
            allow_findings,
            dry_run,
            expect,
            ..
        }) => {
            let mut fields = fields.fields()?;
            // `--footprint kicad:<lib>:<name>` names a KiCad footprint to
            // import (#1593).
            let kicad_fp = fields
                .footprints
                .as_ref()
                .and_then(|l| l.first())
                .and_then(|f| f.footprint.strip_prefix("kicad:"))
                .map(str::to_owned);
            if kicad_fp.is_some() {
                fields.footprints = None;
            }
            // `--symbol kicad:<lib>:<name>` likewise its symbol, redrawn
            // to the project's standards (#1901).
            let kicad_sym = fields
                .symbol
                .take_if(|s| s.starts_with("kicad:"))
                .map(|s| s["kicad:".len()..].to_owned());
            let w = with
                .clone()
                .unwrap_or_else(|| vec!["symbol".into(), "footprint".into(), "model".into()]);
            for x in &w {
                if !["symbol", "footprint", "model", "none"].contains(&x.as_str()) {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("--with takes symbol, footprint, model or none, not {x}"),
                    )
                    .with("param", "with"));
                }
            }
            let none = w.iter().all(|x| x == "none");
            let make = if fields.from.is_some() && !none {
                let pin_table = match pins {
                    Some(f) => {
                        let path = here.join(f);
                        let text =
                            std::fs::read_to_string(&path).map_err(|e| Error::io(&path, &e))?;
                        Some(ryueda::pintable::read(&text)?)
                    }
                    None => None,
                };
                Some(ryueda::libcmd::Make {
                    ask: ryueda::partmake::Ask {
                        symbol: w.iter().any(|x| x == "symbol"),
                        footprint: w.iter().any(|x| x == "footprint"),
                        model: w.iter().any(|x| x == "model"),
                        pins: pin_table,
                        footprint_name: kicad_fp,
                        symbol_name: kicad_sym,
                        has_symbol: false,
                    },
                    allow_findings: *allow_findings,
                    dry_run: *dry_run,
                })
            } else if kicad_fp.is_some() {
                return Err(Error::new(
                    Code::InvalidParam,
                    "a kicad: footprint is made with --from",
                )
                .with("param", "footprint"));
            } else if kicad_sym.is_some() {
                return Err(Error::new(
                    Code::InvalidParam,
                    "a kicad: symbol is made with --from",
                )
                .with("param", "symbol"));
            } else {
                None
            };
            Request::LibcompCreate {
                name: name.clone(),
                id: id.clone(),
                fields,
                make,
                dry_run: *dry_run,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Libcomp(LibcompCmd::Edit {
            libcomp,
            fields,
            expect,
        }) => Request::LibcompEdit {
            libcomp: libcomp.clone(),
            fields: fields.fields()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Libcomp(LibcompCmd::Show { libcomp, rev }) => Request::LibcompShow {
            libcomp: libcomp.clone(),
            rev: rev.rev.clone(),
        },
        Command::Libcomp(LibcompCmd::List { library }) => Request::LibcompList {
            library: library.clone(),
        },
        Command::Libcomp(LibcompCmd::Datasheet { libcomp, .. }) => Request::LibcompDatasheet {
            libcomp: libcomp.clone(),
        },
        Command::Libcomp(LibcompCmd::Delete { libcomp, expect }) => Request::LibcompDelete {
            libcomp: libcomp.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Sim(SimCmd::Model {
            cmd:
                SimModelCmd::Check {
                    file,
                    library,
                    rev,
                },
        }) => Request::SimModelCheck {
            file: file.clone(),
            library: library.clone(),
            rev: rev.rev.clone(),
        },
        Command::Sim(SimCmd::List { rev }) => Request::SimList {
            rev: rev.rev.clone(),
        },
        Command::Sim(SimCmd::Show { sim, rev }) => Request::SimShow {
            sim: sim.clone(),
            rev: rev.rev.clone(),
        },
        Command::Sim(SimCmd::Nets { design, scope, rev }) => Request::SimNets {
            design: design.clone(),
            scope: scope.clone(),
            rev: rev.rev.clone(),
        },
        Command::Sim(SimCmd::Create {
            name,
            design,
            ground,
            scope,
            id,
            ops,
            expect,
        }) => Request::SimCreate {
            name: name.clone(),
            design: design.clone(),
            ground: ground.clone(),
            scope: scope.clone(),
            id: id.clone(),
            ops: json_typed("--ops", "/ops", ops)?,
            expected_revision: expect.expect.clone(),
        },
        Command::Sim(SimCmd::Edit {
            sim,
            name,
            ops,
            expect,
        }) => Request::SimEdit {
            sim: sim.clone(),
            name: name.clone(),
            ops: json_typed("--ops", "/ops", ops)?,
            expected_revision: expect.expect.clone(),
        },
        Command::Sim(SimCmd::Run {
            sim,
            out,
            suggest,
            long: _,
        }) => Request::SimRun {
            sim: sim.clone(),
            brief: false,
            files: out.is_some(),
            suggest: *suggest,
        },
        Command::Sim(SimCmd::Netlist { sim, out: _, rev }) => Request::SimNetlist {
            sim: sim.clone(),
            rev: rev.rev.clone(),
        },
        Command::Sim(SimCmd::Delete { sim, expect }) => Request::SimDelete {
            sim: sim.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Libcomp(LibcompCmd::Si { cmd }) => match cmd {
            LibcompSiCmd::Set {
                libcomp,
                file,
                ports,
                expect,
            } => Request::LibcompSiSet {
                libcomp: libcomp.clone(),
                file: file.clone(),
                ports: ports.clone(),
                expected_revision: expect.expect.clone(),
            },
            LibcompSiCmd::Clear { libcomp, expect } => Request::LibcompSiClear {
                libcomp: libcomp.clone(),
                expected_revision: expect.expect.clone(),
            },
        },
        Command::Libcomp(LibcompCmd::Sim { cmd }) => match cmd {
            LibcompSimCmd::Set {
                libcomp,
                builtin,
                model,
                exclude,
                pins,
                params,
                expect,
            } => Request::LibcompSimSet {
                libcomp: libcomp.clone(),
                fields: ryueda::libcmd::SimFields {
                    builtin: builtin.clone(),
                    model: model.clone(),
                    exclude: *exclude,
                    pins: pins.clone(),
                    params: params.iter().cloned().collect(),
                },
                expected_revision: expect.expect.clone(),
            },
            LibcompSimCmd::Clear { libcomp, expect } => Request::LibcompSimClear {
                libcomp: libcomp.clone(),
                expected_revision: expect.expect.clone(),
            },
            LibcompSimCmd::Show { libcomp, rev } => Request::LibcompSimShow {
                libcomp: libcomp.clone(),
                rev: rev.rev.clone(),
            },
        },
        Command::Parts(PartsCmd::Sync { source, .. }) => Request::PartsSync {
            source: source.clone(),
        },
        Command::Parts(PartsCmd::Sources) => Request::PartsSources {},
        Command::Parts(PartsCmd::Refresh { force, .. }) => Request::PartsRefresh { force: *force },
        Command::Release(ReleaseCmd::Propose {
            parts,
            all,
            note,
            dry_run,
            expect,
        }) => Request::ReleasePropose {
            parts: parts.clone(),
            all: *all,
            note: note.clone(),
            expected_revision: expect.expect.clone(),
            dry_run: *dry_run,
        },
        Command::Release(ReleaseCmd::Obsolete {
            part,
            label,
            note,
            expect,
        }) => Request::ReleaseObsolete {
            part: part.clone(),
            label: label.clone(),
            note: note.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Release(ReleaseCmd::List { part }) => Request::ReleaseList { part: part.clone() },
        Command::Release(ReleaseCmd::Check { results }) => {
            Request::ReleaseCheck { results: *results }
        }
        Command::Release(ReleaseCmd::Sync) => Request::ReleaseSync {},
        Command::Release(ReleaseCmd::Package {
            cmd: Some(PackageCmd::Verify { file, rebuild, .. }),
            ..
        }) => Request::ReleasePackageVerify {
            file: here.join(file).to_string_lossy().into_owned(),
            rebuild: *rebuild,
        },
        Command::Release(ReleaseCmd::Package {
            cmd: None,
            args,
        }) => Request::ReleasePackage {
            part: args.part.clone().unwrap_or_default(),
            label: args.label.clone(),
            formats: args.formats.clone(),
            with_children: args.with_children,
        },
        Command::Bom { cmd: None, show } => Request::BomGet {
            design: show.design.clone(),
            rev: show.rev.clone(),
            format: show
                .format
                .clone()
                .or_else(|| show.out.as_ref().map(|_| "csv".to_owned())),
            build: show.build,
            by_block: show.by_block,
        },
        Command::Bom { cmd: Some(BomCmd::Diff { design, from, to }), .. } => Request::BomDiff {
            design: design.clone(),
            from: from.clone(),
            to: to.clone(),
        },
        Command::WhereUsed {
            part,
            label,
            working,
            direct,
            within,
            no_dependents,
            org: false,
        } => Request::BomWhereUsed {
            part: part.clone(),
            label: label.clone(),
            working: *working,
            direct: *direct,
            within: all(within),
            no_dependents: *no_dependents,
        },
        Command::Pdm(PdmCmd::Init) => Request::PdmInit {},
        Command::Pdm(PdmCmd::NewId { expect }) => Request::PdmNewId {
            expected_revision: expect.expect.clone(),
        },
        Command::Pdm(PdmCmd::Config) => Request::PdmConfig {},
        Command::Pdm(PdmCmd::Configure {
            revisions,
            release_branch,
            pattern,
            properties,
            remove,
            approvals,
            no_approvals,
            bump,
            force,
            expect,
        }) => Request::PdmConfigure {
            revisions: revisions.clone(),
            release_branch: release_branch.clone(),
            pattern: pattern.clone(),
            properties: properties
                .iter()
                .map(|kv| {
                    let (name, json) = kv.split_once('=').ok_or_else(|| {
                        Error::new(Code::Usage, format!("--property {kv:?} isn't NAME=JSON"))
                            .with("flag", "--property")
                    })?;
                    let at = format!("/properties/{name}");
                    Ok((name.to_owned(), Some(json_typed("--property", &at, json)?)))
                })
                .chain(remove.iter().map(|n| Ok((n.clone(), None))))
                .collect::<Result<_>>()?,
            approvals: if *no_approvals {
                Some(Value::Bool(false))
            } else {
                // An object, read whole by ryupdm (`approvals_schema`).
                approvals
                    .as_deref()
                    .map(|a| {
                        json_typed::<serde_json::Map<String, Value>>("--approvals", "/approvals", a)
                            .map(Value::Object)
                    })
                    .transpose()?
            },
            bump: bump.clone(),
            force: *force,
            expected_revision: expect.expect.clone(),
        },
        Command::Props(PropsCmd::Show { part }) => Request::PropsGet { part: part.clone() },
        Command::Props(PropsCmd::Set {
            part,
            values,
            expect,
        }) => Request::PropsSet {
            part: part.clone(),
            properties: values
                .iter()
                .map(|(k, v)| {
                    let v = if v.is_empty() { Value::Null } else { json!(v) };
                    (k.clone(), v)
                })
                .collect(),
            expected_revision: expect.expect.clone(),
        },
        Command::Parts(PartsCmd::Configure {
            assembly,
            build_quantity,
            sources,
            no_sources,
            severity,
            expect,
        }) => Request::PartsConfigure {
            assembly: assembly.as_deref().map(|a| json!(a)),
            build_quantity: build_quantity
                .as_deref()
                .map(|b| b.parse::<u64>().map_or_else(|_| json!(b), |n| json!(n))),
            sources: if *no_sources {
                Some(Vec::new())
            } else {
                (!sources.is_empty()).then(|| sources.clone())
            },
            severity: severity
                .iter()
                .map(|(k, v)| (k.clone(), json!(v)))
                .collect(),
            expected_revision: expect.expect.clone(),
        },
        Command::Parts(PartsCmd::Show {
            key,
            refresh,
            offline,
            ..
        }) => Request::PartsShow {
            key: key.clone(),
            refresh: *refresh,
            offline: *offline,
        },
        Command::Cancel { token } => Request::RequestCancel {
            token: token.clone(),
            name: None,
        },
        Command::Parts(PartsCmd::Search {
            terms,
            sources,
            stock,
            basic,
            limit,
            like,
            offline,
            ..
        }) => {
            // A first word with no operator in it is the category.
            let (category, conditions) = match terms.split_first() {
                Some((first, rest)) if !first.contains(['=', '<', '>', '~', '^']) => {
                    (Some(first.clone()), rest.to_vec())
                }
                _ => (None, terms.clone()),
            };
            Request::PartsSearch {
                search: ryueda::parts::Search {
                    category,
                    conditions,
                    sources: sources.clone(),
                    stock: *stock,
                    basic: *basic,
                    limit: *limit,
                    like: like.clone(),
                    offline: *offline,
                },
            }
        }
        Command::Block(BlockCmd::Create {
            name,
            id,
            description,
            expect,
        }) => Request::BlockCreate {
            name: name.clone(),
            id: id.clone(),
            description: description.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Block(BlockCmd::Edit {
            block,
            name,
            description,
            add_port,
            rename_port,
            port_direction,
            port_voltage,
            remove_port,
            add_bus,
            bus_nets,
            rename_bus,
            remove_bus,
            add_harness,
            bind,
            remove_harness,
            properties,
            expect,
        }) => {
            use ryueda::topcmd::{BusOp, HarnessOp, PortOp};
            if !bind.is_empty() && add_harness.len() != 1 {
                return Err(Error::new(
                    Code::Usage,
                    "--bind binds the leaves of one --add-harness",
                ));
            }
            // Removes first, so a harness is replaced in one call.
            let mut harnesses: Vec<HarnessOp> = remove_harness
                .iter()
                .map(|h| HarnessOp::Remove { harness: h.clone() })
                .collect();
            harnesses.extend(add_harness.iter().map(|(name, ty)| HarnessOp::Add {
                name: name.clone(),
                ty: ty.clone(),
                bind: bind.iter().cloned().collect(),
                id: None,
            }));
            let mut ports = Vec::new();
            for a in add_port {
                let (name, dir) = a.split_once(':').ok_or_else(|| {
                    Error::new(
                        Code::Usage,
                        format!("--add-port {a:?} isn't NAME:DIRECTION"),
                    )
                })?;
                // `NAME:harness=H` (plan 18.C).
                if let Some(h) = dir.strip_prefix("harness=") {
                    ports.push(PortOp::Add {
                        name: name.to_owned(),
                        direction: ryueda::conn::Direction::Bidirectional,
                        voltage: None,
                        id: None,
                        kind: ryueda::conn::PortKind::Harness,
                        harness: Some(h.to_owned()),
                    });
                    continue;
                }
                let bus = ryueda::busname::members(name, &Default::default()).is_some();
                ports.push(PortOp::Add {
                    name: name.to_owned(),
                    direction: direction(dir)?,
                    voltage: None,
                    id: None,
                    kind: if bus {
                        ryueda::conn::PortKind::Bus
                    } else {
                        ryueda::conn::PortKind::Net
                    },
                    harness: None,
                });
            }
            for (port, name) in rename_port {
                ports.push(PortOp::Set {
                    port: port.clone(),
                    name: Some(name.clone()),
                    direction: None,
                    voltage: None,
                });
            }
            for (port, dir) in port_direction {
                ports.push(PortOp::Set {
                    port: port.clone(),
                    name: None,
                    direction: Some(direction(dir)?),
                    voltage: None,
                });
            }
            for (port, v) in port_voltage {
                ports.push(PortOp::Set {
                    port: port.clone(),
                    name: None,
                    direction: None,
                    voltage: Some(v.clone()),
                });
            }
            for port in remove_port {
                ports.push(PortOp::Remove { port: port.clone() });
            }
            let mut buses = Vec::new();
            for a in add_bus {
                buses.push(match a.split_once('=') {
                    Some((name, list)) => BusOp::Add {
                        name: name.to_owned(),
                        nets: nets(list),
                        id: None,
                        expand: false,
                    },
                    // In notation (plan 18.C).
                    None => BusOp::Add {
                        name: a.clone(),
                        nets: Vec::new(),
                        id: None,
                        expand: true,
                    },
                });
            }
            for (bus, list) in bus_nets {
                buses.push(BusOp::Set {
                    bus: bus.clone(),
                    name: None,
                    nets: Some(nets(list)),
                });
            }
            for (bus, name) in rename_bus {
                buses.push(BusOp::Set {
                    bus: bus.clone(),
                    name: Some(name.clone()),
                    nets: None,
                });
            }
            for bus in remove_bus {
                buses.push(BusOp::Remove { bus: bus.clone() });
            }
            Request::BlockEdit {
                block: block.clone(),
                name: name.clone(),
                description: description.clone(),
                ports,
                buses,
                harnesses,
                properties: properties.map(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Block(BlockCmd::Show { block, rev }) => Request::BlockShow {
            block: block.clone(),
            rev: rev.rev.clone(),
        },
        Command::Block(BlockCmd::List) => Request::BlockList {},
        Command::Block(BlockCmd::Delete { block, expect }) => Request::BlockDelete {
            block: block.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Component(ComponentCmd::Add {
            block,
            id,
            fields,
            expect,
        }) => Request::ComponentAdd {
            block: block.clone(),
            id: id.clone(),
            fields: fields.fields(),
            expected_revision: expect.expect.clone(),
        },
        Command::Component(ComponentCmd::Edit {
            component,
            fields,
            expect,
        }) => Request::ComponentEdit {
            component: component.clone(),
            fields: fields.fields(),
            expected_revision: expect.expect.clone(),
        },
        Command::Component(ComponentCmd::Delete { component, expect }) => {
            Request::ComponentDelete {
                component: component.clone(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Component(ComponentCmd::Show { component, rev }) => Request::ComponentShow {
            component: component.clone(),
            rev: rev.rev.clone(),
        },
        Command::Connect {
            pin,
            net,
            new,
            expect,
        } => Request::Connect {
            pin: pin.clone(),
            net: net.clone(),
            new: *new,
            expected_revision: expect.expect.clone(),
        },
        Command::Disconnect { pin, expect } => Request::Disconnect {
            pin: pin.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Nc { pin, expect } => Request::Nc {
            pin: pin.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Net(NetCmd::Add {
            block,
            name,
            id,
            intent,
            expect,
        }) => Request::NetAdd {
            block: block.clone(),
            name: name.clone(),
            id: id.clone(),
            intent: intent.args(),
            expected_revision: expect.expect.clone(),
        },
        Command::Net(NetCmd::Edit {
            net,
            intent,
            pair_with,
            polarity,
            no_pair,
            id,
            expect,
        }) => Request::NetEdit {
            id: id.clone(),
            net: net.clone(),
            intent: intent.args(),
            pair_with: if *no_pair {
                Some(String::new())
            } else {
                pair_with.clone()
            },
            polarity: polarity
                .as_deref()
                .map(|p| {
                    serde_json::from_value(json!(p))
                        .map_err(|_| Error::new(Code::Usage, format!("--polarity {p:?} is p or n")))
                })
                .transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Net(NetCmd::Rename { net, name, expect }) => Request::NetRename {
            net: net.clone(),
            name: name.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Net(NetCmd::Join { net, into, expect }) => Request::NetJoin {
            net: net.clone(),
            into: into.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Net(NetCmd::Delete { net, expect }) => Request::NetDelete {
            net: net.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Net(NetCmd::Show { net, rev }) => Request::NetShow {
            net: net.clone(),
            rev: rev.rev.clone(),
        },
        Command::Instance(InstanceCmd::Add {
            block,
            of,
            id,
            ports,
            channel,
            expect,
        }) => Request::InstanceAdd {
            block: block.clone(),
            of: of.clone(),
            id: id.clone(),
            ports: settings(ports, &[]),
            refdes: channel.format(),
            expected_revision: expect.expect.clone(),
        },
        Command::Instance(InstanceCmd::Edit {
            instance,
            ports,
            unport,
            channel,
            no_refdes,
            overrides,
            unoverride,
            properties,
            expect,
        }) => Request::InstanceEdit {
            instance: instance.clone(),
            fields: ryueda::partcmd::InstanceFields {
                ports: settings(ports, unport),
                refdes: channel.format(),
                no_refdes: *no_refdes,
                overrides: settings(overrides, unoverride),
                properties: properties.map(),
            },
            expected_revision: expect.expect.clone(),
        },
        Command::Instance(InstanceCmd::Delete { instance, expect }) => Request::InstanceDelete {
            instance: instance.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Instance(InstanceCmd::Show { instance }) => Request::InstanceShow {
            instance: instance.clone(),
        },
        Command::Netlist { design, rev } => Request::Netlist {
            design: design.clone(),
            rev: rev.rev.clone(),
        },
        Command::Lint {
            action: None,
            explain,
        } => Request::LintGet {
            explain: explain.clone(),
        },
        Command::Lint {
            explain: _,
            action:
                Some(LintCmd::Configure {
                    weight,
                    severity,
                    prefer,
                    dry_run,
                    expect,
                }),
        } => {
            let map = |list: &[(String, String)], number: bool| -> serde_json::Map<String, Value> {
                list.iter()
                    .map(|(k, v)| {
                        let v = match v.as_str() {
                            "default" => Value::Null,
                            v if number => v.parse::<i64>().map_or_else(|_| json!(v), |n| json!(n)),
                            v => json!(v),
                        };
                        (k.clone(), v)
                    })
                    .collect()
            };
            Request::LintConfigure {
                weights: map(weight, true),
                severity: map(severity, false),
                prefer: map(prefer, false),
                expected_revision: expect.expect.clone(),
                dry_run: *dry_run,
            }
        }
        Command::Lint {
            explain: _,
            action: Some(LintCmd::Test { rules }),
        } => Request::LintTest {
            rules: rules.clone(),
        },
        Command::Lint {
            explain: _,
            action: Some(LintCmd::Rule(cmd)),
        } => match &**cmd {
            c if c.personal() => return Ok(None),
            LintRuleCmd::Add {
                layer,
                from_comment,
                body,
                expect,
            } => Request::LintRuleAdd {
                layer: layer.name(),
                rule: body.value()?,
                expected_revision: expect.expect.clone(),
                dry_run: false,
                from_comment: from_comment.clone(),
            },
            LintRuleCmd::Edit { full, body, expect } => Request::LintRuleEdit {
                full: full.clone(),
                set: body.value()?,
                expected_revision: expect.expect.clone(),
                dry_run: false,
            },
            LintRuleCmd::Remove { full, expect } => Request::LintRuleRemove {
                full: full.clone(),
                expected_revision: expect.expect.clone(),
            },
            LintRuleCmd::Show { full } => Request::LintRuleShow { full: full.clone() },
            LintRuleCmd::List => Request::LintRuleList {},
            LintRuleCmd::Test { rule } => Request::LintRuleTest {
                rule: if ryueda::rulelang::layers::is_full(rule) {
                    json!(rule)
                } else {
                    json_arg("rule", rule)?
                },
            },
        },
        Command::TitleBlock {
            cmd:
                TitleBlockCmd::Put {
                    id,
                    json,
                    logo,
                    logo_rect,
                    variant,
                    expect,
                },
        } => {
            if logo.len() != logo_rect.len() {
                return Err(Error::new(
                    Code::Usage,
                    "give each --logo a --logo-rect X0,Y0,X1,Y1 after it",
                ));
            }
            let mut logos = Vec::new();
            for (path, rect) in logo.iter().zip(logo_rect) {
                let r: Vec<i64> = rect
                    .split(',')
                    .map(|x| x.trim().parse::<i64>())
                    .collect::<std::result::Result<_, _>>()
                    .map_err(|_| {
                        Error::new(
                            Code::InvalidParam,
                            format!("--logo-rect {rect:?} is X0,Y0,X1,Y1 in nanometres"),
                        )
                        .with("flag", "--logo-rect")
                    })?;
                let [x0, y0, x1, y1] = r[..] else {
                    return Err(Error::new(
                        Code::InvalidParam,
                        format!("--logo-rect {rect:?} is four numbers"),
                    )
                    .with("flag", "--logo-rect"));
                };
                let abs = std::path::absolute(path).unwrap_or_else(|_| path.clone());
                logos.push(ryueda::title_cmd::Logo {
                    path: abs.to_string_lossy().into_owned(),
                    rect: [x0, y0, x1, y1],
                    variant: match variant.as_deref() {
                        Some("continuation") => Some(ryueda::title_block::Variant::Continuation),
                        Some(_) => Some(ryueda::title_block::Variant::First),
                        None => None,
                    },
                });
            }
            Request::TitleBlockPut {
                id: id.clone(),
                template: json_typed("--json", "/template", json)?,
                logos,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::TitleBlock {
            cmd: TitleBlockCmd::Show { id },
        } => Request::TitleBlockShow { id: id.clone() },
        Command::Harness {
            cmd:
                HarnessCmd::Create {
                    id,
                    name,
                    member,
                    expect,
                },
        } => Request::HarnessCreate {
            id: id.clone(),
            name: name.clone(),
            members: member
                .iter()
                .map(|m| ryueda::harnesscmd::member(m))
                .collect::<Result<_>>()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Harness {
            cmd:
                HarnessCmd::Edit {
                    id,
                    name,
                    member,
                    remove_member,
                    expect,
                },
        } => Request::HarnessEdit {
            id: id.clone(),
            name: name.clone(),
            add: member
                .iter()
                .map(|m| ryueda::harnesscmd::member(m))
                .collect::<Result<_>>()?,
            remove: remove_member.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Harness {
            cmd: HarnessCmd::Show { id },
        } => Request::HarnessShow { id: id.clone() },
        Command::Harness {
            cmd: HarnessCmd::List,
        } => Request::HarnessList {},
        Command::Harness {
            cmd: HarnessCmd::Remove { id, expect },
        } => Request::HarnessRemove {
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::TitleBlock {
            cmd: TitleBlockCmd::List,
        } => Request::TitleBlockList {},
        Command::TitleBlock {
            cmd: TitleBlockCmd::Remove { id, expect },
        } => Request::TitleBlockRemove {
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style { cmd: None } => Request::StyleGet {},
        Command::Style {
            cmd: Some(StyleCmd::Locks),
        } => Request::StyleGet {},
        Command::Style {
            cmd: Some(StyleCmd::TitleBlock { cmd: None }),
        } => Request::StyleTitleBlock {},
        Command::Style {
            cmd:
                Some(StyleCmd::TitleBlock {
                    cmd:
                        Some(StyleTitleCmd::Set {
                            set,
                            template,
                            expect,
                        }),
                }),
        } => {
            let mut set = set.clone();
            if let Some(t) = template {
                set.push(("template".into(), t.clone()));
            }
            Request::StyleTitleBlockSet {
                set,
                unset: Vec::new(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Style {
            cmd:
                Some(StyleCmd::TitleBlock {
                    cmd: Some(StyleTitleCmd::Unset { fields, expect }),
                }),
        } => Request::StyleTitleBlockSet {
            set: Vec::new(),
            unset: fields.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd: Some(StyleCmd::Lock { locks, expect }),
        } => Request::StyleLock {
            add: locks.clone(),
            remove: Vec::new(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd: Some(StyleCmd::Unlock { locks, expect }),
        } => Request::StyleLock {
            add: Vec::new(),
            remove: locks.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd:
                Some(StyleCmd::Set {
                    target,
                    set,
                    block,
                    expect,
                }),
        } => Request::StyleSet {
            target: target.clone(),
            block: block.clone(),
            set: set.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd:
                Some(StyleCmd::Unset {
                    target,
                    names,
                    block,
                    expect,
                }),
        } => Request::StyleUnset {
            target: target.clone(),
            block: block.clone(),
            names: names.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd:
                Some(StyleCmd::Rule {
                    cmd: StyleRuleCmd::Add { select, set, expect },
                }),
        } => Request::StyleRule {
            op: "add".into(),
            select: Some(select.clone()),
            set: set.clone(),
            index: None,
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd:
                Some(StyleCmd::Rule {
                    cmd: StyleRuleCmd::Remove { index, expect },
                }),
        } => Request::StyleRule {
            op: "remove".into(),
            select: None,
            set: Vec::new(),
            index: Some(*index),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd:
                Some(StyleCmd::Palette {
                    cmd: StylePaletteCmd::Set { name, value, expect },
                }),
        } => Request::StylePalette {
            name: name.clone(),
            value: value.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Style {
            cmd:
                Some(StyleCmd::Explain {
                    target,
                    block,
                    sheet,
                }),
        } => Request::StyleExplain {
            target: target.clone(),
            block: block.clone(),
            sheet: sheet.clone(),
        },
        Command::Standards {
            library,
            action: None,
        } => Request::StandardsGet {
            library: library.clone(),
        },
        Command::Standards {
            library: _,
            action: Some(StandardsCmd::Set { patch, expect }),
        } => Request::StandardsSet {
            patch: json_typed("PATCH", "/patch", patch)?,
            expected_revision: expect.expect.clone(),
        },
        Command::Erc {
            design,
            rev,
            action: None,
        } => Request::Erc {
            design: design.clone(),
            rev: rev.rev.clone(),
        },
        Command::Erc {
            action:
                Some(ErcCmd::Waive {
                    finding,
                    reason,
                    remove,
                    expect,
                }),
            ..
        } => Request::ErcWaive {
            finding: finding.clone(),
            reason: reason.clone(),
            remove: *remove,
            expected_revision: expect.expect.clone(),
        },
        Command::Erc {
            action:
                Some(ErcCmd::Configure {
                    severity,
                    check_sims,
                    expect,
                }),
            ..
        } => Request::ErcConfigure {
            check_sims: *check_sims,
            severity: severity
                .iter()
                .map(|(code, level)| {
                    let v = match level.as_str() {
                        "default" => Value::Null,
                        l => json!(l),
                    };
                    (code.clone(), v)
                })
                .collect(),
            expected_revision: expect.expect.clone(),
        },
        Command::Check {
            offline,
            against,
            rev,
            sims,
        } => Request::Check {
            offline: *offline,
            against: against.clone(),
            rev: rev.rev.clone(),
            sims: *sims,
            brief: false,
        },
        Command::Diff {
            from,
            to,
            design,
            block,
            netlist,
            layout,
            library,
            all,
            boards,
            board,
            drc,
        } => Request::Diff {
            from: from.clone(),
            to: to.clone(),
            design: design.clone(),
            block: block.clone(),
            netlist: *netlist,
            layout: *layout,
            library: *library,
            all: *all,
            boards: *boards,
            board: board.clone(),
            drc: *drc,
        },
        Command::Layout {
            design,
            block,
            relayout,
            dry_run,
            render,
            format,
            scale,
            fit,
            sheet,
            expect,
        } => Request::Layout {
            design: design.clone(),
            block: block.clone(),
            relayout: relayout.clone(),
            dry_run: *dry_run,
            expected_revision: expect.expect.clone(),
            render: match render {
                None => None,
                Some(out) => Some(ryueda::schemcmd::RenderAsk {
                    format: picture_format(format.as_deref(), out)?,
                    scale: *scale,
                    fit: *fit,
                    sheet: sheet.clone(),
                }),
            },
        },
        Command::Place {
            block, list: true, ..
        } => Request::LayoutInstructions {
            block: block.clone(),
        },
        Command::Place {
            block,
            instructions,
            moves,
            dry_run,
            skip_fix_trials,
            render,
            format,
            scale,
            fit,
            sheet,
            expect,
            ..
        } => Request::LayoutPlace {
            block: block.clone(),
            instructions: instructions.clone(),
            moves: moves.clone(),
            dry_run: *dry_run,
            skip_fix_trials: *skip_fix_trials,
            expected_revision: expect.expect.clone(),
            render: match render {
                None => None,
                Some(out) => Some(ryueda::schemcmd::RenderAsk {
                    format: picture_format(format.as_deref(), out)?,
                    scale: *scale,
                    fit: *fit,
                    sheet: sheet.clone(),
                }),
            },
        },
        Command::Describe {
            design,
            block,
            sheet,
            rev,
        } => Request::Describe {
            design: design.clone(),
            block: block.clone(),
            sheet: sheet.clone(),
            rev: rev.rev.clone(),
        },
        Command::Render {
            design,
            block,
            sheet,
            layer,
            format,
            scale,
            fit,
            comments,
            paper,
            no_paper,
            theme,
            compare,
            frame,
            out,
            rev,
        } => {
            let format = picture_format(format.as_deref(), out)?;
            Request::Render {
                comments: *comments,
                paper: match (*paper, *no_paper) {
                    (true, _) => Some(true),
                    (_, true) => Some(false),
                    _ => None,
                },
                compare: compare.clone(),
                frame: frame.clone(),
                design: design.clone(),
                block: block.clone(),
                sheet: sheet.clone(),
                layer: layer.clone(),
                format: Some(format),
                scale: *scale,
                fit: *fit,
                theme: theme
                    .as_deref()
                    .map(|t| named("theme", t, "light, dark"))
                    .transpose()?,
                rev: rev.rev.clone(),
            }
        }
        Command::Output {
            design,
            layers,
            compare,
            date,
            out: _,
            rev,
        } => Request::Output {
            date: date.clone(),
            design: design.clone(),
            compare: compare.clone(),
            rev: rev.rev.clone(),
            layers: match layers.as_deref() {
                None => None,
                Some("all") => Some(ryueda::output::Layers::All),
                Some("first") => Some(ryueda::output::Layers::First),
                Some(l) => {
                    return Err(Error::new(
                        Code::Usage,
                        format!("{l:?} isn't a choice of layers: all or first"),
                    ));
                }
            },
        },
        Command::Scene {
            design,
            block,
            sheet,
            layer,
            theme,
            compare,
            rev,
        } => Request::Scene {
            compare: compare.clone(),
            rev: rev.rev.clone(),
            design: design.clone(),
            block: block.clone(),
            sheet: sheet.clone(),
            layer: layer.clone(),
            theme: theme
                .as_deref()
                .map(|t| named("theme", t, "light, dark"))
                .transpose()?,
        },
        Command::Resolve { refs, any, rev } => Request::Resolve {
            refs: refs.clone(),
            rev: rev.rev.clone(),
            any: *any,
        },
        Command::Query { query, board, block, json, rev } => Request::Query {
            query: if query.trim_start().starts_with('{') {
                serde_json::from_str(query).map_err(|e| {
                    Error::new(Code::QueryInvalid, format!("the JSON query doesn't read: {e}"))
                        .with("term", query.as_str())
                })?
            } else {
                serde_json::Value::String(query.clone())
            },
            board: board.clone(),
            block: block.clone(),
            parse_only: *json,
            rev: rev.rev.clone(),
        },
        Command::Rail(RailCmd::Add {
            name,
            id,
            intent,
            expect,
        }) => Request::RailAdd {
            name: name.clone(),
            id: id.clone(),
            intent: intent.args(),
            expected_revision: expect.expect.clone(),
        },
        Command::Rail(RailCmd::Edit {
            rail,
            name,
            intent,
            id,
            expect,
        }) => Request::RailEdit {
            rail: rail.clone(),
            id: id.clone(),
            name: name.clone(),
            intent: intent.args(),
            expected_revision: expect.expect.clone(),
        },
        Command::Rail(RailCmd::Delete {
            rail,
            reassign,
            expect,
        }) => Request::RailDelete {
            rail: rail.clone(),
            reassign: reassign.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Rail(RailCmd::List) => Request::RailList {},
        // Its --dry-run is the global one (ryueda 15.A): a flag of its own
        // hid the global from `annotate lock` and `unlock`; the preview
        // sets the request's own field.
        Command::Annotate {
            design,
            order,
            reset,
            expect,
            cmd: None,
        } => Request::Annotate {
            design: design.clone(),
            order: match order.as_deref() {
                None => None,
                Some("down") => Some(ryueda::annotate::Order::Down),
                Some("across") => Some(ryueda::annotate::Order::Across),
                Some(o) => {
                    return Err(Error::new(
                        Code::Usage,
                        format!("{o:?} isn't an order: down or across"),
                    ));
                }
            },
            reset: match reset.as_deref() {
                None => None,
                Some("unannotated") => Some(ryueda::annotate::Reset::Unannotated),
                Some("all") => Some(ryueda::annotate::Reset::All),
                Some(r) => {
                    return Err(Error::new(
                        Code::Usage,
                        format!("{r:?} isn't a reset: unannotated or all"),
                    ));
                }
            },
            dry_run: false,
            expected_revision: expect.expect.clone(),
        },
        Command::Annotate {
            cmd:
                Some(AnnotateCmd::Lock {
                    refs,
                    design,
                    expect,
                }),
            ..
        } => Request::AnnotateLock {
            design: design.clone(),
            refs: refs.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Annotate {
            cmd:
                Some(AnnotateCmd::Unlock {
                    refs,
                    design,
                    expect,
                }),
            ..
        } => Request::AnnotateUnlock {
            design: design.clone(),
            refs: refs.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Tag {
            target,
            block,
            add,
            remove,
            expect,
        } => Request::Tag {
            target: target.clone(),
            block: block.clone(),
            add: add.clone(),
            remove: remove.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Class(ClassCmd::Add {
            name,
            id,
            description,
            expect,
        }) => Request::ClassAdd {
            name: name.clone(),
            id: id.clone(),
            description: description.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Class(ClassCmd::Edit {
            class,
            name,
            description,
            expect,
        }) => Request::ClassEdit {
            class: class.clone(),
            name: name.clone(),
            description: description.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Class(ClassCmd::Delete { class, expect }) => Request::ClassDelete {
            class: class.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Class(ClassCmd::List { members }) => Request::ClassList { members: *members },
        Command::Design(DesignCmd::Create {
            name,
            root,
            id,
            expect,
        }) => Request::DesignCreate {
            name: name.clone(),
            root: root.clone(),
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Design(DesignCmd::Edit {
            design,
            name,
            root,
            expect,
        }) => Request::DesignEdit {
            design: design.clone(),
            name: name.clone(),
            root: root.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Design(DesignCmd::Delete { design, expect }) => Request::DesignDelete {
            design: design.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Design(DesignCmd::List) => Request::DesignList {},
        Command::Preset(PresetCmd::List) => Request::PresetList {},
        Command::Preset(PresetCmd::Show { name }) => Request::PresetShow { name: name.clone() },
        Command::Preset(PresetCmd::Stackups { name }) => Request::PresetStackups { name: name.clone() },
        Command::Preset(PresetCmd::Create { name, from, expect }) => Request::PresetCreate {
            name: name.clone(),
            from: from.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Preset(PresetCmd::Edit { name, set, expect }) => Request::PresetEdit {
            name: name.clone(),
            set: preset_sets(set)?,
            expected_revision: expect.expect.clone(),
        },
        Command::Preset(PresetCmd::Delete { name, expect }) => Request::PresetDelete {
            name: name.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Create {
            name,
            design,
            rect,
            outline,
            envelope,
            layers,
            preset,
            id,
            expect,
        }) => Request::BoardCreate {
            name: name.clone(),
            design: design.clone(),
            rect: rect.as_deref().map(|r| pair_arg("--rect", r)).transpose()?,
            outline: outline
                .as_deref()
                .map(|o| json_typed("--outline", "/outline", o))
                .transpose()?,
            envelope: envelope.as_ref().map(|e| absolute(here, e)),
            layers: *layers,
            preset: preset.clone(),
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Edit {
            board,
            name,
            outline,
            cutouts,
            layers,
            stackup,
            preset,
            expect,
        }) => Request::BoardEdit {
            preset: preset.clone(),
            board: board.clone().into(),
            name: name.clone(),
            outline: outline
                .as_deref()
                .map(|o| json_typed("--outline", "/outline", o))
                .transpose()?,
            cutouts: cutouts
                .as_deref()
                .map(|c| json_typed("--cutouts", "/cutouts", c))
                .transpose()?,
            layers: *layers,
            stackup: stackup
                .as_deref()
                .map(|s| match s.strip_prefix("template:") {
                    Some(_) => Ok(ryueda::board::asks::StackupArg::Template(s.to_owned())),
                    None => json_typed("--stackup", "/stackup", s).map(ryueda::board::asks::StackupArg::Stack),
                })
                .transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Delete { board, expect }) => Request::BoardDelete {
            board: board.clone().into(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Place {
            board,
            r#ref,
            at,
            rotation,
            side,
            near,
            edge,
            within,
            hold_side,
            unconstrain,
            group,
            ungroup,
            ref_at,
            ref_at_board,
            ref_rotation,
            ref_hide,
            ref_show,
            ref_mirror,
            ops,
            prefer,
            expect,
        }) => Request::BoardPlace {
            board: board.clone().into(),
            r#ref: r#ref.clone(),
            at: at.as_deref().map(|a| pair_arg("--at", a)).transpose()?,
            rotation: rotation.clone(),
            side: side.clone(),
            near: near.clone(),
            edge: edge.clone(),
            within: within.clone(),
            hold_side: *hold_side,
            unconstrain: *unconstrain,
            group: group.clone(),
            ungroup: *ungroup,
            ref_at: ref_at
                .as_deref()
                .map(|a| pair_arg("--ref-at", a))
                .transpose()?,
            ref_at_board: ref_at_board
                .as_deref()
                .map(|a| pair_arg("--ref-at-board", a))
                .transpose()?,
            ref_rotation: ref_rotation.clone(),
            ref_hide: *ref_hide,
            ref_show: *ref_show,
            ref_mirror: *ref_mirror,
            ops: ops
                .as_deref()
                .map(|o| json_typed("--ops", "/ops", o))
                .transpose()?,
            prefer: *prefer,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Render {
            board,
            out,
            layers,
            side,
            net,
            window,
            size,
            format,
            ratsnest,
            findings,
            comments,
            compare,
            frame,
            rev,
        }) => Request::BoardRender {
            rev: rev.rev.clone(),
            compare: compare.clone(),
            frame: frame.clone(),
            ratsnest: *ratsnest,
            findings: *findings,
            comments: *comments,
            board: board.clone().into(),
            layers: layers.clone(),
            side: side.clone(),
            net: net.clone(),
            window: window
                .as_deref()
                .map(|w| {
                    let v: Vec<String> = w.split(',').map(|s| s.trim().to_owned()).collect();
                    <[String; 4]>::try_from(v).map_err(|_| {
                        Error::new(Code::InvalidParam, "--window is X0,Y0,X1,Y1")
                            .with("param", "window")
                    })
                })
                .transpose()?,
            size: *size,
            format: match picture_format(format.as_deref(), out)? {
                ryueda::schemcmd::Format::Png => "png",
                ryueda::schemcmd::Format::Svg => "svg",
            }
            .to_owned(),
        },
        Command::Board(BoardCmd::Unplace {
            board,
            r#ref,
            expect,
        }) => Request::BoardUnplace {
            board: board.clone().into(),
            r#ref: r#ref.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::List { rev }) => Request::BoardList {
            rev: rev.rev.clone(),
        },
        Command::Board(BoardCmd::Show {
            board,
            pads,
            pours,
            tracks,
            vias,
            at,
            net,
            near,
            rev,
        }) => Request::BoardShow {
            board: board.clone().into(),
            pads: *pads,
            pours: *pours,
            tracks: *tracks,
            vias: *vias,
            at: at.clone(),
            net: net.clone(),
            near: near.clone(),
            rev: rev.rev.clone(),
        },
        Command::Board(BoardCmd::Route {
            board, net, from, to, connection, layer, through, via, to_layer, width, corners, radius, posture, mode, id, search, candidates, via_style, search_layers, prefer, ops, expect, order,
        }) => {
            use ryueda::board::asks;
            use ryueda::input::{Length, One};
            let ask = match ops {
                Some(o) => json_typed::<One<asks::RouteAsk>>("--ops", "/ops", o)?,
                None => {
                    let steps = steps_of(through, via, to_layer, order, |v| {
                        if v.starts_with("near:") { Ok(asks::Spot::Ref(v.clone())) } else { spot_arg("--via", v) }
                    })?;
                    One(asks::RouteAsk {
                        net: net.clone(),
                        from: from.as_deref().map(|t| spot_arg("--from", t)).transpose()?,
                        to: to.as_deref().map(|t| spot_arg("--to", t)).transpose()?,
                        connection: connection.clone(),
                        layer: layer.clone(),
                        steps: (!steps.is_empty()).then_some(steps),
                        width: width.clone().map(Length::Text),
                        corners: corners.as_deref().map(|c| word_arg("--corners", c)).transpose()?,
                        radius: radius.clone().map(Length::Text),
                        posture: posture.as_deref().map(|p| word_arg("--posture", p)).transpose()?,
                        mode: mode.as_deref().map(|m| word_arg("--mode", m)).transpose()?,
                        id: id.clone(),
                        search: search.as_deref().map(|s| word_arg("--search", s)).transpose()?,
                        candidates: *candidates,
                        prefer: *prefer,
                        via_style: via_style.clone(),
                        search_layers: search_layers
                            .as_deref()
                            .map(|l| l.split(',').map(|s| s.trim().to_owned()).collect()),
                    })
                }
            };
            Request::BoardRoute {
                board: board.clone().into(),
                ask,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Tune {
            board, net, track, segment, target, match_, amplitude, spacing, side, pair, skew, expect,
        }) => Request::BoardTune {
            board: board.clone().into(),
            ask: serde_json::json!({
                "net": net, "track": track, "segment": segment, "target": target,
                "match": match_, "amplitude": amplitude, "spacing": spacing, "side": side,
                "pair": pair, "skew": skew,
            }),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Pair {
            board, net, from, to, layer, through, via, to_layer, corners, radius, posture, mode, id, via_style, ops, expect, order,
        }) => {
            use ryueda::board::asks;
            use ryueda::input::{Length, One};
            let One(mut ask) = match ops {
                Some(o) => json_typed::<One<asks::PairAsk>>("--ops", "/ops", o)?,
                None => {
                    let steps = steps_of(through, via, to_layer, order, |v| spot_arg("--via", v))?;
                    One(asks::PairAsk {
                        net: None,
                        from: from.clone(),
                        to: to.clone(),
                        layer: layer.clone(),
                        steps: (!steps.is_empty()).then_some(steps),
                        corners: corners.as_deref().map(|c| word_arg("--corners", c)).transpose()?,
                        radius: radius.clone().map(Length::Text),
                        posture: posture.as_deref().map(|p| word_arg("--posture", p)).transpose()?,
                        mode: mode.as_deref().map(|m| word_arg("--mode", m)).transpose()?,
                        id: id.clone(),
                        via_style: via_style.clone(),
                    })
                }
            };
            ask.net = Some(net.clone());
            Request::BoardPair { board: board.clone().into(), ask: One(ask), expected_revision: expect.expect.clone() }
        }
        Command::Board(BoardCmd::Lanes {
            board, net, through, from, to, ends, order, pitch, layer, width, corners, posture, mode, search_layers, id, ops, expect,
        }) => {
            use ryueda::board::asks;
            use ryueda::input::{Length, One};
            let ask = match ops {
                Some(o) => json_typed::<One<asks::LanesAsk>>("--ops", "/ops", o)?,
                None => {
                    let each = |flag: &str, list: &[String]| -> Result<Vec<Option<asks::Spot>>> {
                        if list.is_empty() {
                            return Ok(vec![None; net.len()]);
                        }
                        if list.len() != net.len() {
                            return Err(Error::new(
                                Code::Usage,
                                format!("give one {flag} for each --net, in order, or none"),
                            )
                            .with("flag", flag));
                        }
                        list.iter().map(|t| spot_arg(flag, t).map(Some)).collect()
                    };
                    let (from, to) = (each("--from", from)?, each("--to", to)?);
                    One(asks::LanesAsk {
                        nets: net
                            .iter()
                            .zip(from.into_iter().zip(to))
                            .map(|(n, (from, to))| asks::LaneNet { net: n.clone(), from, to })
                            .collect(),
                        through: through.iter().map(|t| through_arg(t)).collect::<Result<_>>()?,
                        ends: ends.as_deref().map(|e| word_arg("--ends", e)).transpose()?,
                        order: order.as_deref().map(|o| word_arg("--order", o)).transpose()?,
                        pitch: pitch.clone().map(Length::Text),
                        layer: layer.clone(),
                        width: width.clone().map(Length::Text),
                        corners: corners.as_deref().map(|c| word_arg("--corners", c)).transpose()?,
                        posture: posture.as_deref().map(|p| word_arg("--posture", p)).transpose()?,
                        mode: mode.as_deref().map(|m| word_arg("--mode", m)).transpose()?,
                        search_layers: search_layers
                            .as_deref()
                            .map(|l| l.split(',').map(|s| s.trim().to_owned()).collect()),
                        id: id.clone(),
                    })
                }
            };
            Request::BoardLanes { board: board.clone().into(), ask, expected_revision: expect.expect.clone() }
        }
        Command::Board(BoardCmd::Track(TrackCmd::Add { board, net, layer, width, path, id, ops, expect })) => Request::BoardTrackAdd {
            board: board.clone().into(),
            net: net.clone(),
            layer: layer.clone(),
            width: width.clone(),
            path: path_arg(path)?,
            id: id.clone(),
            ops: ops.as_deref().map(|o| json_typed("--ops", "/ops", o)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Track(TrackCmd::Edit { board, track, net, layer, width, path, ops, lock, unlock, expect })) => {
            let edit = match ops {
                Some(o) => {
                    json_typed::<ryueda::input::One<ryueda::board::asks::TrackEdit>>("--ops", "/ops", o)?.0
                }
                None => ryueda::board::asks::TrackEdit {
                    net: net.clone(),
                    layer: layer.clone(),
                    width: width.clone(),
                    path: if path.is_empty() {
                        None
                    } else {
                        Some(ryueda::board::asks::Path::Points(spots_arg("--path", path)?))
                    },
                },
            };
            Request::BoardTrackEdit {
                board: board.clone().into(),
                track: track.clone(),
                net: edit.net,
                layer: edit.layer,
                width: edit.width,
                path: edit.path,
                lock: lock_arg(*lock, *unlock),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Track(TrackCmd::Drag { board, track, segment, by, to, mode, expect })) => Request::BoardTrackDrag {
            board: board.clone().into(),
            ask: serde_json::json!({
                "track": track,
                "segment": segment,
                "by": by.as_deref().map(|b| point_arg("--by", b)).transpose()?,
                "to": to.as_deref().map(|t| point_arg("--to", t)).transpose()?,
                "mode": mode,
            }),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Via(ViaCmd::Move { board, via, to, mode, expect })) => Request::BoardViaMove {
            board: board.clone().into(),
            ask: serde_json::json!({"via": via, "to": point_arg("--to", to)?, "mode": mode}),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Track(TrackCmd::Delete { board, tracks, expect })) => Request::BoardTrackDelete {
            board: board.clone().into(),
            tracks: tracks.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Via(ViaCmd::Add { board, net, at, drill, diameter, from, to, id, diameter_on, unused, via_style, backdrill, backdrill_drill, ops, expect })) => Request::BoardViaAdd {
            diameter_on: diameter_on.clone(),
            via_style: via_style.clone(),
            backdrill: backdrill.clone(),
            backdrill_drill: backdrill_drill.clone(),
            unused: unused.clone(),
            board: board.clone().into(),
            net: net.clone(),
            at: at.as_deref().map(|a| point_arg("--at", a)).transpose()?,
            drill: drill.clone(),
            diameter: diameter.clone(),
            from: from.clone(),
            to: to.clone(),
            id: id.clone(),
            ops: ops.as_deref().map(|o| json_typed("--ops", "/ops", o)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Via(ViaCmd::Edit { board, via, lock, unlock, diameter_on, unused, net, backdrill, backdrill_drill, no_backdrill, expect })) => Request::BoardViaEdit {
            backdrill: backdrill.clone(),
            backdrill_drill: backdrill_drill.clone(),
            no_backdrill: *no_backdrill,
            board: board.clone().into(),
            via: via.clone(),
            net: net.clone(),
            lock: lock_arg(*lock, *unlock),
            diameter_on: diameter_on.clone(),
            unused: unused.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Via(ViaCmd::Delete { board, vias, expect })) => Request::BoardViaDelete {
            board: board.clone().into(),
            vias: vias.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Hole(HoleCmd::Add { board, at, drill, plated, pad, net, unused, tented, id, ops, expect })) => Request::BoardHoleAdd {
            board: board.clone().into(),
            at: at.as_deref().map(|a| point_arg("--at", a)).transpose()?,
            drill: drill.clone(),
            plated: *plated,
            pad: pad.clone(),
            net: net.clone(),
            unused: unused.clone(),
            tented: *tented,
            id: id.clone(),
            ops: ops.as_deref().map(|o| json_typed("--ops", "/ops", o)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Hole(HoleCmd::Delete { board, holes, expect })) => Request::BoardHoleDelete {
            board: board.clone().into(),
            holes: holes.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Lint {
            action:
                Some(BoardLintCmd::Configure {
                    board,
                    weight,
                    severity,
                    param,
                    normalise_per,
                    id,
                    scope,
                    priority,
                    label,
                    remove,
                    mandatory,
                    not_mandatory,
                    project,
                    org,
                    expect,
                }),
            ..
        }) => {
            let value = |v: &str| match v {
                "default" => Value::Null,
                v => v.parse::<i64>().map_or_else(|_| json!(v), |n| json!(n)),
            };
            let map = |list: &[(String, String)]| -> serde_json::Map<String, Value> {
                list.iter().map(|(k, v)| (k.clone(), value(v))).collect()
            };
            Request::BoardLintConfigure {
                board: board.clone().into(),
                weights: map(weight),
                severity: map(severity),
                params: map(param),
                normalise_per: normalise_per.as_deref().map(value),
                layer: match (project, org) {
                    (true, _) => ryueda::board::asks::LintLayer::Project,
                    (_, true) => ryueda::board::asks::LintLayer::Org,
                    _ => ryueda::board::asks::LintLayer::Board,
                },
                id: id.clone(),
                scope: scope
                    .as_deref()
                    .map(|q| json_typed("--scope", "/scope", q))
                    .transpose()?,
                priority: *priority,
                label: label.clone(),
                remove: remove.clone(),
                mandatory: (mandatory.iter().map(|c| (c.clone(), json!(true))))
                    .chain(not_mandatory.iter().map(|c| (c.clone(), json!(false))))
                    .collect(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Lint {
            action: Some(BoardLintCmd::Rule(cmd)),
            ..
        }) => match &**cmd {
            BoardRuleCmd::List { board } => Request::BoardLintRuleList {
                board: board.clone().into(),
            },
            BoardRuleCmd::Test { rule, board } => Request::BoardLintRuleTest {
                rule: if ryueda::rulelang::layers::is_full(rule) {
                    json!(rule)
                } else {
                    json_arg("rule", rule)?
                },
                board: board.clone().into(),
            },
            _ => unreachable!("read as `lint rule` before"),
        },
        Command::Board(BoardCmd::Lint {
            action: None,
            board,
            region,
            codes,
            explain,
            reference,
        }) => Request::BoardLint {
            brief: false,
            board: board.clone().into(),
            region: region.clone(),
            codes: codes.clone(),
            explain: explain.clone(),
            reference: reference.clone(),
        },
        Command::Board(BoardCmd::Drc {
            board,
            codes,
            si,
            rev,
        }) => Request::BoardDrc {
            brief: false,
            board: board.clone().into(),
            codes: codes.clone(),
            si: *si,
            rev: rev.rev.clone(),
        },
        Command::Board(BoardCmd::Scene {
            board,
            layers,
            have,
            since,
            planes,
            out,
            compare,
            rev,
        }) => {
            let planes = match planes.as_deref() {
                None | Some("json") => ryueda::board::scene::Planes::Json,
                Some("binary") => ryueda::board::scene::Planes::Binary,
                Some("none") => ryueda::board::scene::Planes::None,
                Some(p) => {
                    return Err(Error::new(
                        Code::Usage,
                        format!("{p:?} isn't a form of planes: json, binary or none"),
                    ));
                }
            };
            if (planes == ryueda::board::scene::Planes::Binary) != out.is_some() {
                return Err(Error::new(
                    Code::Usage,
                    "--planes binary writes its bytes to --out, and --out needs --planes binary",
                ));
            }
            Request::BoardScene {
                board: board.clone().into(),
                layers: layers.clone(),
                have: have.clone(),
                since: since.clone(),
                planes,
                compare: compare.clone(),
                rev: rev.rev.clone(),
            }
        }
        Command::Board(BoardCmd::Ratsnest {
            board,
            net,
            reference,
        }) => Request::BoardRatsnest {
            board: board.clone().into(),
            net: None,
            nets: net.clone(),
            reference: reference.clone(),
        },
        Command::Board(BoardCmd::Length { board, net, class }) => Request::BoardLength {
            board: board.clone().into(),
            net: net.clone(),
            class: class.clone(),
        },
        Command::Board(BoardCmd::Stackup { board, stackup }) => Request::BoardStackup {
            board: board.clone().into(),
            stackup: match stackup {
                Some(t) if t.starts_with("template:") => Some(serde_json::Value::String(t.clone())),
                Some(t) => Some(serde_json::to_value(json_typed::<ryueda::board::asks::StackupArg>("--stackup", "/stackup", t)?).expect("inputs serialize")),
                None => None,
            },
        },
        Command::Board(BoardCmd::Impedance { board, net, layer, calc, width, gap }) => Request::BoardImpedance {
            board: board.clone().into(),
            ask: serde_json::json!({"net": net, "layer": layer, "calc": calc, "width": width, "gap": gap}),
        },
        Command::Board(BoardCmd::Measure { board, a, b, layer, .. }) => Request::BoardMeasure {
            board: board.clone().into(),
            a: a.clone(),
            b: b.clone(),
            layer: layer.clone(),
        },
        Command::Board(BoardCmd::Swap {
            board,
            reference,
            of,
            footprint,
            expect,
        }) => Request::BoardSwap {
            board: board.clone().into(),
            reference: reference.clone(),
            of: of.clone(),
            footprint: footprint.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Fanout {
            board,
            parts,
            nets,
            classes,
            layer,
            via_in_pad,
            id,
            expect,
        }) => Request::BoardFanout {
            board: board.clone().into(),
            parts: parts.clone(),
            nets: nets.clone(),
            classes: classes.clone(),
            layer: layer.clone(),
            via_in_pad: via_in_pad.clone(),
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Unroute {
            board,
            what,
            nets,
            expect,
        }) => Request::BoardUnroute {
            board: board.clone().into(),
            what: what.clone(),
            nets: nets.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::FindSite {
            board,
            via,
            designator,
            part,
            net,
            for_pad,
            near,
            within,
            to_layer,
            count,
        }) => {
            let kind = if *via {
                "via"
            } else if designator.is_some() {
                "designator"
            } else if part.is_some() {
                "part"
            } else {
                return Err(Error::new(Code::Usage, "give --via, --designator REF or --part REF").with("flag", "--via"));
            };
            let near = match near {
                Some(t) => point_arg("--near", t)?,
                None => serde_json::Value::Null,
            };
            Request::BoardFindSite {
                board: board.clone().into(),
                ask: serde_json::json!({"kind": kind, "designator": designator, "part": part,
                    "net": net, "for": for_pad, "near": near, "within": within,
                    "to_layer": to_layer, "count": count}),
            }
        }
        Command::Board(BoardCmd::Describe { board, items, refs, nets }) => Request::BoardDescribe {
            board: board.clone().into(),
            refs: items.iter().chain(refs).cloned().collect(),
            nets: nets.clone(),
        },
        Command::Board(BoardCmd::Overlaps { board, kind, layer }) => Request::BoardOverlaps {
            board: board.clone().into(),
            kind: kind.clone(),
            layer: layer.clone(),
        },
        Command::Board(BoardCmd::Near {
            board,
            at,
            within,
            kinds,
            layers,
            nets,
        }) => Request::BoardNear {
            board: board.clone().into(),
            at: point_arg("AT", at)?,
            within: serde_json::json!(within),
            kinds: kinds.clone(),
            layers: layers.clone(),
            nets: nets.clone(),
        },
        Command::Board(BoardCmd::Text(TextCmd::Add {
            board,
            layer,
            at,
            text,
            size,
            thickness,
            rotation,
            mirror,
            justify,
            id,
            expect,
        })) => Request::BoardTextAdd {
            board: board.clone().into(),
            layer: layer.clone(),
            at: pair_arg("--at", at)?,
            text: text.clone(),
            size: size.clone(),
            thickness: thickness.clone(),
            rotation: rotation.clone(),
            mirror: *mirror,
            justify: *justify,
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Dim(DocumentDimCmd::Add {
            board, document, r#type, view, a, b, of, extent, along, datum, id, expect,
        }))) => {
            let mut value = json!({"type": r#type, "view": view});
            for (k, x) in [("a", a), ("b", b), ("of", of), ("extent", extent), ("along", along), ("datum", datum)] {
                if let Some(x) = x {
                    value[k] = json!(x);
                }
            }
            let mut op = json!({"op": "add", "kind": "annotation", "value": value});
            if let Some(id) = id {
                op["id"] = json!(id);
            }
            Request::BoardDocumentEdit {
                board: board.clone().into(),
                document: document.clone(),
                ops: json!([op]),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Document(DocumentCmd::Note(DocumentNoteCmd::Add {
            board,
            document,
            text,
            template,
            sheet,
            at,
            id,
            expect,
        }))) => {
            let mut value = json!({"type": "note", "sheet": sheet});
            if let Some(t) = text {
                value["text"] = json!(t);
            }
            if let Some(t) = template {
                value["template"] = json!(t);
            }
            if let Some(at) = at {
                value["at"] = json!(sheet_at(at)?);
            }
            let mut op = json!({"op": "add", "kind": "annotation", "value": value});
            if let Some(id) = id {
                op["id"] = json!(id);
            }
            Request::BoardDocumentEdit {
                board: board.clone().into(),
                document: document.clone(),
                ops: json!([op]),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Document(DocumentCmd::Table(DocumentTableCmd::Add {
            board,
            document,
            table,
            sheet,
            at,
            id,
            expect,
        }))) => {
            let mut value = json!({"type": "table", "sheet": sheet, "table": table});
            if let Some(at) = at {
                value["at"] = json!(sheet_at(at)?);
            }
            let mut op = json!({"op": "add", "kind": "annotation", "value": value});
            if let Some(id) = id {
                op["id"] = json!(id);
            }
            Request::BoardDocumentEdit {
                board: board.clone().into(),
                document: document.clone(),
                ops: json!([op]),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Document(DocumentCmd::Create {
            board,
            kind,
            name,
            size,
            orientation,
            standard,
            id,
            expect,
        })) => Request::BoardDocumentCreate {
            board: board.clone().into(),
            kind: kind.clone(),
            name: name.clone(),
            size: size.clone(),
            orientation: orientation.clone(),
            standard: standard.clone(),
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::List { board })) => {
            Request::BoardDocumentList { board: board.clone().into() }
        }
        Command::Board(BoardCmd::Document(DocumentCmd::Show {
            board,
            document,
            items,
        })) => Request::BoardDocumentShow {
            board: board.clone().into(),
            document: document.clone(),
            items: *items,
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Describe { board, document })) => {
            Request::BoardDocumentDescribe {
                board: board.clone().into(),
                document: document.clone(),
            }
        }
        Command::Board(BoardCmd::Document(DocumentCmd::Lint {
            board,
            document,
            explain,
        })) => Request::BoardDocumentLint {
            board: board.clone().into(),
            document: document.clone(),
            explain: explain.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Edit {
            board,
            document,
            ops,
            expect,
        })) => Request::BoardDocumentEdit {
            board: board.clone().into(),
            document: document.clone(),
            ops: json_arg("--ops", ops)?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Layout {
            board,
            document,
            expect,
        })) => Request::BoardDocumentLayout {
            board: board.clone().into(),
            document: document.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Render {
            board,
            document,
            out,
            sheet,
            format,
            scale,
        })) => Request::BoardDocumentRender {
            board: board.clone().into(),
            document: document.clone(),
            sheet: sheet.clone(),
            format: Some(
                match picture_format(format.as_deref(), out)? {
                    ryueda::schemcmd::Format::Png => "png",
                    ryueda::schemcmd::Format::Svg => "svg",
                }
                .to_owned(),
            ),
            scale: *scale,
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Export {
            board,
            document,
            out,
            format,
            sheet,
        })) => Request::BoardDocumentExport {
            board: board.clone().into(),
            document: document.clone(),
            format: match format {
                Some(f) => f.clone(),
                None => match out.extension().and_then(|e| e.to_str()) {
                    Some(e @ ("pdf" | "svg" | "dxf")) => e.to_owned(),
                    _ => {
                        return Err(Error::new(
                            Code::InvalidParam,
                            "--out ends .pdf, .svg or .dxf, or --format names one",
                        )
                        .with("param", "format"));
                    }
                },
            },
            sheet: sheet.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Delete {
            board,
            documents,
            expect,
        })) => Request::BoardDocumentDelete {
            board: board.clone().into(),
            documents: documents.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Document(DocumentCmd::Rename {
            board,
            document,
            to,
            expect,
            ..
        })) => Request::BoardDocumentRename {
            board: board.clone().into(),
            document: document.clone(),
            to: to.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Drawing(DrawingCmd::Add { board, ops, expect })) => {
            Request::BoardDrawingAdd {
                board: board.clone().into(),
                ops: json_typed("--ops", "/ops", ops)?,
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Drawing(DrawingCmd::Edit {
            board,
            drawing,
            ops,
            expect,
        })) => Request::BoardDrawingEdit {
            board: board.clone().into(),
            drawing: drawing.clone(),
            ops: json_typed("--ops", "/ops", ops)?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Drawing(DrawingCmd::Delete {
            board,
            drawings,
            expect,
        })) => Request::BoardDrawingDelete {
            board: board.clone().into(),
            drawings: drawings.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Si(SiCmd::Channel(ChannelCmd::Add {
            board,
            net,
            pair,
            from,
            to,
            from_model,
            to_model,
            from_termination,
            to_termination,
            band,
            limits,
            drive,
            all_controlled,
            id,
            expect,
        }))) => Request::BoardSiChannelAdd {
            board: board.clone().into(),
            net: net.clone(),
            pair: pair.clone(),
            from: from.clone(),
            to: to.clone(),
            from_model: *from_model,
            to_model: *to_model,
            from_termination: from_termination.clone(),
            to_termination: to_termination.clone(),
            band: band.as_deref().map(|b| json_typed_or_none("--band", "/band", b)).transpose()?,
            limits: limits.as_deref().map(|l| json_typed_or_none("--limits", "/limits", l)).transpose()?,
            drive: drive.as_deref().map(|d| json_typed_or_none("--drive", "/drive", d)).transpose()?,
            all_controlled: *all_controlled,
            id: id.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Si(SiCmd::Channel(ChannelCmd::Edit {
            board,
            channel,
            net,
            pair,
            from,
            to,
            from_model,
            to_model,
            from_termination,
            to_termination,
            band,
            limits,
            drive,
            expect,
        }))) => Request::BoardSiChannelEdit {
            board: board.clone().into(),
            channel: channel.clone(),
            net: net.clone(),
            pair: pair.clone(),
            from: from.clone(),
            to: to.clone(),
            from_model: *from_model,
            to_model: *to_model,
            from_termination: from_termination.clone(),
            to_termination: to_termination.clone(),
            band: band.as_deref().map(|b| json_typed_or_none("--band", "/band", b)).transpose()?,
            limits: limits.as_deref().map(|l| json_typed_or_none("--limits", "/limits", l)).transpose()?,
            drive: drive.as_deref().map(|d| json_typed_or_none("--drive", "/drive", d)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Si(SiCmd::Channel(ChannelCmd::Delete {
            board,
            channels,
            expect,
        }))) => Request::BoardSiChannelDelete {
            board: board.clone().into(),
            channels: channels.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Si(SiCmd::Channel(ChannelCmd::List { board, rev }))) => {
            Request::BoardSiChannelList {
                board: board.clone().into(),
                rev: rev.rev.clone(),
            }
        }
        Command::Board(BoardCmd::Si(SiCmd::Channel(ChannelCmd::Show {
            board,
            channel,
            rev,
        }))) => Request::BoardSiChannelShow {
            board: board.clone().into(),
            channel: channel.clone(),
            rev: rev.rev.clone(),
        },
        Command::Board(BoardCmd::Si(SiCmd::Run {
            board,
            channel,
            out,
        })) => Request::BoardSiRun {
            board: board.clone().into(),
            channel: channel.clone(),
            files: out.is_some(),
        },
        Command::Review(ReviewCmd::Checklist(ReviewChecklistCmd::Run { design, board })) => {
            Request::ReviewChecklistRun {
                design: design.clone(),
                board: board.clone(),
            }
        }
        Command::Review(ReviewCmd::Checklist(ReviewChecklistCmd::List)) => {
            Request::ReviewChecklistList {}
        }
        Command::Review(ReviewCmd::Brief { design, board, out }) => Request::ReviewBrief {
            design: design.clone(),
            board: board.clone(),
            files: out.is_some(),
        },
        Command::Review(ReviewCmd::Record(r)) => match r {
            ReviewRecordCmd::Add {
                design,
                board,
                id,
                expect,
            } => Request::ReviewRecordAdd {
                design: design.clone(),
                board: board.clone(),
                id: id.clone(),
                expected_revision: expect.expect.clone(),
            },
            ReviewRecordCmd::Finding {
                review,
                code,
                severity,
                refs,
                message,
                id,
                from,
                board,
                expect,
            } => Request::ReviewRecordFinding {
                review: review.clone(),
                code: code.clone(),
                severity: severity.clone(),
                refs: refs.clone(),
                message: message.clone(),
                id: id.clone(),
                from: from.clone(),
                board: board.clone(),
                expected_revision: expect.expect.clone(),
            },
            ReviewRecordCmd::Resolve {
                review,
                finding,
                reason,
                expect,
            } => Request::ReviewRecordClose {
                review: review.clone(),
                finding: finding.clone(),
                waive: false,
                reason: reason.clone(),
                expected_revision: expect.expect.clone(),
            },
            ReviewRecordCmd::Waive {
                review,
                finding,
                reason,
                expect,
            } => Request::ReviewRecordClose {
                review: review.clone(),
                finding: finding.clone(),
                waive: true,
                reason: Some(reason.clone()),
                expected_revision: expect.expect.clone(),
            },
            ReviewRecordCmd::Edit {
                review,
                finding,
                code,
                severity,
                message,
                refs,
                add_refs,
                remove_refs,
                expect,
            } => Request::ReviewRecordEdit {
                review: review.clone(),
                finding: finding.clone(),
                code: code.clone(),
                severity: severity.clone(),
                message: message.clone(),
                refs: (!refs.is_empty()).then(|| refs.clone()),
                add_refs: add_refs.clone(),
                remove_refs: remove_refs.clone(),
                expected_revision: expect.expect.clone(),
            },
            ReviewRecordCmd::Verdict {
                review,
                verdict,
                summary,
                expect,
            } => Request::ReviewRecordVerdict {
                review: review.clone(),
                verdict: verdict.clone(),
                summary: summary.clone(),
                expected_revision: expect.expect.clone(),
            },
            ReviewRecordCmd::List => Request::ReviewRecordList {},
            ReviewRecordCmd::Show { review } => Request::ReviewRecordShow {
                review: review.clone(),
            },
        },
        Command::Board(BoardCmd::Pi(PiCmd::Run { board, rail, out })) => Request::BoardPiRun {
            board: board.clone().into(),
            rail: rail.clone(),
            files: out.is_some(),
        },
        Command::Board(BoardCmd::Si(SiCmd::Touchstone(TouchstoneCmd::Check { file, rev }))) => {
            Request::BoardSiTouchstoneCheck {
                file: file.clone(),
                rev: rev.rev.clone(),
            }
        }
        Command::Board(BoardCmd::Keepout(KeepoutCmd::Add {
            board,
            contour,
            rect,
            layers,
            keeps,
            max_height,
            side,
            id,
            ops,
            expect,
        })) => Request::BoardKeepoutAdd {
            max_height: max_height.clone(),
            side: side.clone(),
            board: board.clone().into(),
            contour: contour.as_deref().map(|c| json_typed("--contour", "/contour", c)).transpose()?,
            rect: rect.as_deref().map(|r| quad_arg("--rect", r)).transpose()?,
            layer: layers.clone(),
            keep: keeps.clone(),
            id: id.clone(),
            ops: ops.as_deref().map(|o| json_typed("--ops", "/ops", o)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Keepout(KeepoutCmd::Edit {
            board,
            keepout,
            contour,
            rect,
            layers,
            keeps,
            max_height,
            side,
            expect,
        })) => Request::BoardKeepoutEdit {
            max_height: max_height.clone(),
            side: side.clone(),
            board: board.clone().into(),
            keepout: keepout.clone(),
            contour: contour.as_deref().map(|c| json_typed("--contour", "/contour", c)).transpose()?,
            rect: rect.as_deref().map(|r| quad_arg("--rect", r)).transpose()?,
            layer: layers.clone(),
            keep: keeps.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Keepout(KeepoutCmd::Delete {
            board,
            keepouts,
            expect,
        })) => Request::BoardKeepoutDelete {
            board: board.clone().into(),
            keepouts: keepouts.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Room(RoomCmd::Add {
            board,
            contour,
            rect,
            parts,
            sides,
            strict,
            id,
            ops,
            expect,
        })) => Request::BoardRoomAdd {
            board: board.clone().into(),
            contour: contour.as_deref().map(|c| json_arg("--contour", c)).transpose()?,
            rect: rect.as_deref().map(|r| quad_arg("--rect", r)).transpose()?,
            parts: parts.as_deref().map(|q| json_arg("--parts", q)).transpose()?,
            sides: sides.clone(),
            strict: *strict,
            id: id.clone(),
            ops: ops.as_deref().map(|o| json_arg("--ops", o)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Room(RoomCmd::Edit {
            board,
            room,
            contour,
            rect,
            parts,
            sides,
            strict,
            no_strict,
            expect,
        })) => Request::BoardRoomEdit {
            board: board.clone().into(),
            room: room.clone(),
            contour: contour.as_deref().map(|c| json_arg("--contour", c)).transpose()?,
            rect: rect.as_deref().map(|r| quad_arg("--rect", r)).transpose()?,
            parts: parts.as_deref().map(|q| json_arg("--parts", q)).transpose()?,
            sides: sides.clone(),
            strict: (*strict || *no_strict).then_some(*strict),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Room(RoomCmd::Delete {
            board,
            rooms,
            expect,
        })) => Request::BoardRoomDelete {
            board: board.clone().into(),
            rooms: rooms.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Pour(PourCmd::Add {
            board,
            net,
            layer,
            whole,
            rect,
            contour,
            priority,
            clearance,
            min_width,
            connect,
            thermal_gap,
            thermal_spoke,
            spokes,
            spoke_angle,
            islands,
            id,
            ops,
            expect,
        })) => Request::BoardPourAdd {
            board: board.clone().into(),
            net: net.clone(),
            layer: layer.clone(),
            whole: *whole,
            rect: rect.as_deref().map(|r| quad_arg("--rect", r)).transpose()?,
            contour: contour.as_deref().map(|c| json_typed("--contour", "/contour", c)).transpose()?,
            priority: *priority,
            clearance: clearance.clone(),
            min_width: min_width.clone(),
            connect: connect.clone(),
            thermal_gap: thermal_gap.clone(),
            thermal_spoke: thermal_spoke.clone(),
            spokes: spokes.clone(),
            spoke_angle: spoke_angle.clone(),
            islands: islands.clone(),
            id: id.clone(),
            ops: ops.as_deref().map(|o| json_typed("--ops", "/ops", o)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Pour(PourCmd::Edit {
            board,
            pour,
            net,
            layer,
            whole,
            rect,
            contour,
            cutouts,
            priority,
            clearance,
            min_width,
            connect,
            thermal_gap,
            thermal_spoke,
            spokes,
            spoke_angle,
            islands,
            expect,
        })) => Request::BoardPourEdit {
            board: board.clone().into(),
            pour: pour.clone(),
            net: net.clone(),
            layer: layer.clone(),
            whole: *whole,
            rect: rect.as_deref().map(|r| quad_arg("--rect", r)).transpose()?,
            contour: contour.as_deref().map(|c| json_typed("--contour", "/contour", c)).transpose()?,
            cutouts: cutouts.as_deref().map(|c| json_typed("--cutouts", "/cutouts", c)).transpose()?,
            priority: *priority,
            clearance: clearance.clone(),
            min_width: min_width.clone(),
            connect: connect.clone(),
            thermal_gap: thermal_gap.clone(),
            thermal_spoke: thermal_spoke.clone(),
            spokes: spokes.clone(),
            spoke_angle: spoke_angle.clone(),
            islands: islands.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Pour(PourCmd::Delete {
            board,
            pours,
            expect,
        })) => Request::BoardPourDelete {
            board: board.clone().into(),
            pours: pours.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Group(GroupCmd::List { board })) => Request::BoardGroupList {
            board: board.clone().into(),
        },
        Command::Board(BoardCmd::Group(GroupCmd::Move {
            board,
            group,
            by,
            rotate,
            about,
            expect,
        })) => Request::BoardGroupMove {
            board: board.clone().into(),
            group: group.clone(),
            by: by.as_deref().map(|a| pair_arg("--by", a)).transpose()?,
            rotate: rotate.clone(),
            about: about.as_deref().map(|a| pair_arg("--about", a)).transpose()?,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Group(GroupCmd::Flip {
            board,
            group,
            expect,
        })) => Request::BoardGroupFlip {
            board: board.clone().into(),
            group: group.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Waive {
            board,
            from_import: Some(import),
            codes,
            expect,
            ..
        }) => Request::BoardWaiveImport {
            board: board.clone().into(),
            import: import.clone(),
            codes: codes.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Waive {
            board,
            finding,
            reason,
            remove,
            expect,
            ..
        }) => Request::BoardWaive {
            board: board.clone().into(),
            finding: finding.clone().expect("parse_cli requires a finding without --from-import"),
            reason: reason.clone(),
            remove: *remove,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Status { board }) => Request::BoardStatus {
            board: board.clone().into(),
        },
        Command::Board(BoardCmd::Rules(RulesCmd::Show { board, builtin })) => {
            Request::BoardRulesShow {
                board: board.clone().into(),
                builtin: *builtin,
            }
        }
        Command::Board(BoardCmd::Rules(RulesCmd::Set {
            board,
            class,
            set,
            expect,
        })) => Request::BoardRulesSet {
            board: board.clone().into(),
            class: class.clone(),
            set: set.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Rules(RulesCmd::Unset {
            board,
            class,
            keys,
            expect,
        })) => Request::BoardRulesUnset {
            board: board.clone().into(),
            class: class.clone(),
            keys: keys.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Rules(RulesCmd::Add {
            board,
            id,
            scope,
            scope2,
            priority,
            label,
            set,
            expect,
            ..
        })) => Request::BoardRulesAdd {
            board: board.clone().into(),
            id: id.clone(),
            scope: json_typed("--scope", "/scope", scope)?,
            scope2: scope2.as_deref().map(|q| json_typed("--scope2", "/scope2", q)).transpose()?,
            priority: *priority,
            label: label.clone(),
            set: set.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Rules(RulesCmd::Edit {
            board,
            id,
            scope,
            scope2,
            no_scope2,
            priority,
            label,
            set,
            unset,
            expect,
            ..
        })) => Request::BoardRulesEdit {
            board: board.clone().into(),
            id: id.clone(),
            scope: scope.as_deref().map(|q| json_typed("--scope", "/scope", q)).transpose()?,
            scope2: scope2.as_deref().map(|q| json_typed("--scope2", "/scope2", q)).transpose()?,
            no_scope2: *no_scope2,
            priority: *priority,
            label: label.clone(),
            set: set.clone(),
            unset: unset.clone(),
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Rules(RulesCmd::Remove { board, ids, expect })) => {
            Request::BoardRulesRemove {
                board: board.clone().into(),
                ids: ids.clone(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Rules(RulesCmd::Kinds { only })) => {
            Request::BoardRulesKinds { only: only.clone() }
        }
        Command::Board(BoardCmd::Rules(RulesCmd::Severity { board, set, expect })) => {
            Request::BoardRulesSeverity {
                board: board.clone().into(),
                set: set.clone(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Rules(RulesCmd::Explain { board, refs })) => {
            Request::BoardRulesExplain {
                board: board.clone().into(),
                refs: refs.clone(),
            }
        }
        Command::Board(BoardCmd::Envelope(EnvelopeCmd::Apply {
            board,
            file,
            check,
            expect,
        })) => Request::BoardEnvelopeApply {
            board: board.clone().into(),
            file: absolute(here, file),
            check: *check,
            expected_revision: expect.expect.clone(),
        },
        Command::Board(BoardCmd::Envelope(EnvelopeCmd::Detach { board, expect })) => {
            Request::BoardEnvelopeDetach {
                board: board.clone().into(),
                expected_revision: expect.expect.clone(),
            }
        }
        Command::Board(BoardCmd::Model3d { board, since, out }) => Request::BoardModel3d {
            board: board.clone().into(),
            since: since.clone(),
            wait: out.is_some(),
        },
        Command::Board(BoardCmd::ModelMesh { key, .. }) => {
            Request::BoardModelMesh { key: key.clone() }
        }
        Command::Board(BoardCmd::Mcad {
            board, vias, check, ..
        }) => Request::BoardMcad {
            board: board.clone().into(),
            vias: *vias,
            check: check.as_ref().map(|c| absolute(here, c)),
        },
        Command::Board(BoardCmd::Export {
            board,
            formats,
            time_stamp,
            no_documents,
            ..
        }) => Request::BoardExport {
            board: board.clone().into(),
            formats: formats.clone(),
            time_stamp: time_stamp.clone(),
            no_documents: *no_documents,
        },
        Command::Doctor { repairs } if repairs.is_empty() => Request::Doctor {},
        Command::Merge(MergeCmd::Status { full, .. }) => Request::MergeStatus { full: *full },
        Command::Merge(MergeCmd::Resolve {
            conflicts,
            ours,
            theirs,
            value,
            repair,
            expect,
        }) => {
            // Clap requires exactly one.
            let choice = match (ours, theirs, value) {
                (true, _, _) => "ours",
                (_, true, _) => "theirs",
                (_, _, Some(_)) => "value",
                _ => "repair",
            };
            // Any JSON by nature: text that isn't JSON is a string.
            let value = value
                .as_deref()
                .map(|v| loose_json("--value", v))
                .transpose()?;
            let scope = ryueda::validate::scope(&conflicts[0]);
            Request::MergeResolve {
                resolutions: conflicts
                    .iter()
                    .map(|c| ryueda::proto::Resolution {
                        conflict: c.clone(),
                        choice: choice.to_owned(),
                        value: value.clone(),
                        repair: repair.clone(),
                    })
                    .collect(),
                expected_revisions: expect.iter().map(|e| (scope.clone(), e.clone())).collect(),
            }
        }
        Command::Doctor { repairs } => Request::DoctorRepair {
            repairs: repairs.clone(),
        },
        Command::Version
        | Command::Errors { .. }
        | Command::Schema { .. }
        | Command::Docs { .. }
        | Command::Session { .. }
        | Command::Skills(_)
        | Command::Open { .. }
        | Command::Init { .. }
        | Command::Watch { .. }
        | Command::Daemon(_)
        | Command::Config(_)
        | Command::Git(_)
        | Command::Review(_)
        | Command::WhereUsed { org: true, .. }
        | Command::Parts(PartsCmd::Login { .. } | PartsCmd::Logout { .. }) => {
            return Ok(None);
        }
    }))
}

/// `req` with `--assume`'s assumption marked on it (ryueda 19.A): a
/// write only, and not a dry run (a dry run writes no mark).
fn assuming(req: Request, text: &str, confirm: &str, cli: &Cli) -> Result<Request> {
    if !req.mutates() {
        return Err(Error::new(
            Code::Usage,
            format!("--assume marks a write; {} writes nothing", req.method()),
        ));
    }
    if cli.dry_run {
        return Err(Error::new(
            Code::Usage,
            "--assume marks a write made; a dry run makes none",
        ));
    }
    Ok(Request::Assuming {
        assume: vec![json!({
            "text": text,
            "confirm": confirm,
            "pins": asked_refs(&cli.assume_refs, cli.assume_field.as_ref()),
        })],
        request: json!({"method": req.method(), "params": req.params()}),
    })
}

/// Whether a review command is design review's (ryueda 12.F), answered
/// by the project's session rather than the hosted service.
fn local_review(cmd: &ReviewCmd) -> bool {
    matches!(
        cmd,
        ReviewCmd::Checklist(_) | ReviewCmd::Record(_) | ReviewCmd::Brief { .. }
    )
}

fn no_daemon(cli: &Cli) -> bool {
    cli.no_daemon || std::env::var("RYUEDA_NO_DAEMON").is_ok_and(|v| v == "1")
}

/// The agent participant to act as.
fn participant(cli: &Cli) -> Option<String> {
    cli.as_name
        .clone()
        .or_else(|| std::env::var("RYUEDA_PARTICIPANT").ok())
}

/// Runs the command, collecting warnings for the output.
fn run(cli: &Cli, warnings: &mut Vec<String>) -> Result<Value> {
    let here = match &cli.dir {
        Some(d) => d.clone(),
        None => std::env::current_dir().map_err(|e| Error::io(std::path::Path::new("."), &e))?,
    };
    HERE.with(|h| *h.borrow_mut() = here.clone());
    match &cli.command {
        Command::Version => Ok(json!(VersionInfo::current())),
        Command::Errors { code } => ryueda::error::details::listing(code.as_deref()),
        Command::Schema { words, all } => ryueda::schema::answer_for(words, *all),
        Command::Docs { .. } => unreachable!("main answers docs"),
        Command::Session { .. } => unreachable!("main runs the session"),
        Command::Skills(cmd) => skills(cmd, &here, warnings),
        Command::Open { dir, document } => {
            let dir = dir.as_ref().map_or_else(|| here.clone(), |d| here.join(d));
            let dir = ryueda::source::plain(dir.canonicalize().map_err(|e| Error::io(&dir, &e))?);
            let document = (document.as_deref())
                .map(|d| board_document(cli, &find_root(&dir)?, d))
                .transpose()?;
            client::open(&dir, document.as_deref())
        }
        Command::Init {
            unit,
            library,
            no_agents_md,
        } => {
            let root =
                ryueda::source::plain(here.canonicalize().map_err(|e| Error::io(&here, &e))?);
            server::init_with(&root, *unit, *library, !*no_agents_md)
        }
        Command::Daemon(DaemonCmd::Run { idle_timeout }) => {
            let idle = idle_timeout.map_or(daemon::DEFAULT_IDLE, Duration::from_secs);
            daemon::run(&find_root(&here)?, idle).map(|()| Value::Null)
        }
        Command::Daemon(DaemonCmd::Status { timings }) => {
            client::status_with(&find_root(&here)?, *timings)
        }
        Command::Git(GitCmd::Install { global }) => ryueda::drivers::install(&here, !global),
        Command::WhereUsed {
            part,
            label,
            direct,
            org: true,
            ..
        } => ryueda::review::where_used_org(&find_root(&here)?, part, label.as_deref(), *direct),
        Command::Review(cmd) if !local_review(cmd) => {
            use ryu_review::Action;
            if let ReviewCmd::Package(p) = cmd {
                let s = ryueda::review::session(&here)?;
                return match p {
                    ReviewPackageCmd::Get { part, label, out } => {
                        let out = here.join(
                            out.clone()
                                .unwrap_or_else(|| PathBuf::from(format!("{part}-{label}.zip"))),
                        );
                        let mut got = s.package_get(part, label, &out)?;
                        // Verified here, against this clone, whatever the
                        // service said.
                        let root = find_root(&here)?;
                        let req = Request::ReleasePackageVerify {
                            file: out.to_string_lossy().into_owned(),
                            rebuild: false,
                        };
                        got["verify"] = server::handle_job(
                            &mut None,
                            None,
                            None,
                            &root,
                            req,
                            &ryu_session::job::Job::default(),
                        )?
                        .result;
                        Ok(got)
                    }
                    ReviewPackageCmd::Build { part, label } => s.package_build(part, label),
                    ReviewPackageCmd::Share { part, label, days } => {
                        s.package_share(part, label, *days)
                    }
                };
            }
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
                    project,
                } => Action::Comment {
                    reference: reference.clone(),
                    text: text.clone(),
                    pr: *pr,
                    commit: commit.clone(),
                    project: project.clone(),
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
                ReviewCmd::Renders { pr, out } => Action::Renders {
                    pr: *pr,
                    out: here.join(out),
                },
                ReviewCmd::Approvals { pr } => Action::Approvals { pr: *pr },
                ReviewCmd::Package(_) => unreachable!("answered above"),
                ReviewCmd::Checklist(_) | ReviewCmd::Record(_) | ReviewCmd::Brief { .. } => {
                    unreachable!("a local review command")
                }
            };
            ryueda::review::run(&here, action)
        }
        // The person's own rules (ryueda 18.D): their preferences, as
        // `config set` writes them.
        Command::Lint {
            action: Some(LintCmd::Rule(cmd)),
            ..
        } if cmd.personal() && cli.dry_run => Err(Error::new(
            Code::Usage,
            "--dry-run judges the project's sheets with a project, org or library rule; your own rules count in no score",
        )),
        Command::Lint {
            action: Some(LintCmd::Rule(cmd)),
            ..
        } if cmd.personal() => match &**cmd {
            LintRuleCmd::Add {
                from_comment: Some(_),
                ..
            } => Err(Error::new(
                Code::Usage,
                "--from-comment starts a project, org or library rule from the project's review",
            )),
            LintRuleCmd::Add { body, .. } => ryueda::rulecmd::personal_add(&body.value()?),
            LintRuleCmd::Edit { full, body, .. } => {
                ryueda::rulecmd::personal_edit(full, &body.value()?)
            }
            LintRuleCmd::Remove { full, .. } => ryueda::rulecmd::personal_remove(full),
            LintRuleCmd::Show { .. } | LintRuleCmd::List | LintRuleCmd::Test { .. } => {
                unreachable!("a request")
            }
        },
        // This machine's preferences file, under its lock: never through a
        // daemon or the log.
        Command::Config(ConfigCmd::Get { key }) => ryueda::config::get(key.as_deref()),
        Command::Config(ConfigCmd::Set { key, value }) => {
            ryueda::config::set(key, loose_json("VALUE", value)?)
        }
        Command::Git(GitCmd::Attributes) => Ok(json!({
            "schema": ryueda::OUTPUT_SCHEMA,
            "lines": ryueda::drivers::LINES,
        })),
        Command::Git(GitCmd::Textconv { .. }) => unreachable!("answered in main"),
        Command::Git(GitCmd::MergeDriver { .. }) => unreachable!("answered in main"),
        // Keys go straight to the user's config folder: never through a
        // daemon, a request or a log.
        Command::Parts(PartsCmd::Login { distributor }) => {
            let dir = ryu_session::prefs::config_dir::<ryueda::Eda>()?;
            let mut values = Vec::new();
            for line in std::io::stdin().lines() {
                let line = line.map_err(|e| Error::io(std::path::Path::new("<stdin>"), &e))?;
                if !line.trim().is_empty() {
                    values.push(line.trim().to_owned());
                }
            }
            ryueda::distributors::login(&dir, distributor, &values)
        }
        Command::Parts(PartsCmd::Logout { distributor }) => {
            let dir = ryu_session::prefs::config_dir::<ryueda::Eda>()?;
            ryueda::distributors::logout(&dir, distributor)
        }
        Command::Daemon(DaemonCmd::Stop { all: true }) => client::stop_all(),
        Command::Daemon(DaemonCmd::Stop { all: false }) => client::stop(&find_root(&here)?),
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
        // Answered without a hello, so a long request holding the session
        // (`import design`) never makes it wait (#1536); in process there
        // is nothing running to cancel.
        Command::Cancel { token } => {
            let root = find_root(&here)?;
            if no_daemon(cli) {
                return Err(ryu_session::live::no_live_session("request.cancel"));
            }
            client::cancel(&root, participant(cli).as_deref(), token)
        }
        cmd => {
            let mut req = request(cmd, &here)?.expect("every other command is a request");
            match (cmd, &mut req) {
                (Command::Assume { .. }, Request::CommentAdd { confirm, .. }) => {
                    if cli.assume.is_some() {
                        return Err(Error::new(
                            Code::Usage,
                            "`assume` makes an assumption itself; --assume marks a write",
                        ));
                    }
                    *confirm = Some(cli.confirm.clone().ok_or_else(|| {
                        Error::new(Code::Usage, "say what would confirm it: --confirm")
                    })?);
                }
                _ => {
                    if let Some(text) = &cli.assume {
                        let confirm = cli.confirm.as_deref().ok_or_else(|| {
                            Error::new(Code::Usage, "say what would confirm it: --confirm")
                        })?;
                        req = assuming(req, text, confirm, cli)?;
                    } else if cli.confirm.is_some() {
                        return Err(Error::new(
                            Code::Usage,
                            "--confirm goes with --assume (or `assume`)",
                        ));
                    }
                }
            }
            let mut req = Call::from(req);
            let (d, b, a) = match cmd {
                Command::Batch { .. } => BATCH_PREVIEW.with(std::cell::Cell::get),
                _ => (false, false, false),
            };
            req.set_preview(cli.dry_run || d, cli.brief || b, cli.allow_errors || a)?;
            if cli.print_request {
                return Ok(json!({"method": req.method(), "params": req.params()}));
            }
            // `import design --init DIR`: the project made first, as
            // `ryueda init` makes it, and the import sent there (the CLI's
            // alone: a project must be before a daemon can serve it).
            let root = match cmd {
                Command::Import(ImportCmd::Design {
                    init: Some(dir), ..
                }) => {
                    let dir = here.join(dir);
                    std::fs::create_dir_all(&dir).map_err(|e| Error::io(&dir, &e))?;
                    let root =
                        ryueda::source::plain(dir.canonicalize().map_err(|e| Error::io(&dir, &e))?);
                    server::init(&root, None, false)?;
                    root
                }
                _ => find_root(&here)?,
            };
            let long = long_ask(cmd);
            let print = long.as_ref().is_some_and(|a| a.progress);
            let mut fell_back = false;
            ryu_session::client::say_waits();
            if !no_daemon(cli) {
                // Ctrl+C sends `request.cancel` on a connection of its own.
                if let Some(token) = long.as_ref().and_then(|ask| ask.token.clone()) {
                    let (root, me) = (root.clone(), participant(cli));
                    let cancel = ryu_session::interrupt::in_daemon::<ryueda::Eda>(root, me, token);
                    ryu_session::interrupt::install(cancel, cli.pretty);
                }
                let sent = match &long {
                    Some(ask) => client::request_noting(
                        &root,
                        &req,
                        participant(cli).as_deref(),
                        ask,
                        &mut |p| progress_line(print, p),
                    ),
                    None => client::request(&root, &req, participant(cli).as_deref()),
                };
                match sent {
                    Ok(answer) => return answer.and_then(|a: Answer| deliver(cmd, &here, a)),
                    // Never delivered, so running it here is safe.
                    Err(e) => {
                        warnings.push(ryu_session::client::ran_here(&e));
                        fell_back = true;
                    }
                }
            }
            let me = participant(cli);
            let job = match &long {
                Some(ask) => ryu_session::interrupt::in_process::<ryueda::Eda>(
                    ask.token.as_deref().unwrap_or("cli"),
                    me.as_deref().unwrap_or("agent"),
                    &req.method(),
                    cli.pretty,
                )
                .with_line(Box::new(move |p: &Value| progress_line(print, p))),
                None => ryu_session::job::Job::default(),
            };
            ryu_session::lock::writing::<ryueda::Eda, _>(&root, req, &job, |req| {
                server::handle_call(&mut None, None, me.as_deref(), &root, req, &job)
            })
            .map_err(|e| {
                if fell_back {
                    ryu_session::client::after_fallback(e)
                } else {
                    e
                }
            })
            .and_then(|a| deliver(cmd, &here, a))
        }
    }
}

/// `BOARD/DOCUMENT` of the board document `text` names, its board the
/// project's only one unless said; refused when there is none or it
/// doesn't read, before a window opens on something else.
fn board_document(cli: &Cli, root: &std::path::Path, text: &str) -> Result<String> {
    // `board/buck/fab` is `buck/fab`, as a board's reference is its ID.
    let text = text
        .strip_prefix("board/")
        .filter(|t| t.contains('/'))
        .unwrap_or(text);
    // `board document show` gives its reference, `buck:document/fab`.
    let named = text
        .split_once(":document/")
        .or_else(|| text.split_once('/'));
    let (board, document) = match named {
        Some((b, d)) => (Some(b.to_owned()), d),
        None => (None, text),
    };
    let req = Call::from(Request::BoardDocumentShow {
        board: board.into(),
        document: document.to_owned(),
        items: false,
    });
    let me = participant(cli);
    let sent = (!no_daemon(cli)).then(|| client::request(root, &req, me.as_deref()));
    let v = match sent {
        Some(Ok(answer)) => answer,
        // Never delivered: a read, run here.
        _ => {
            let job = ryu_session::job::Job::default();
            server::handle_call(&mut None, None, me.as_deref(), root, req, &job)
        }
    }?
    .result;
    let board = v["board"].as_str().unwrap_or_default();
    let board = board.strip_prefix("board/").unwrap_or(board);
    Ok(format!("{board}/{document}"))
}

/// A token for one CLI request: its process and the time, unique enough
/// among one participant's requests (ryucad's `cancel::token`).
fn cli_token() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    format!("cli-{}-{nanos:08x}", std::process::id())
}

/// What a long request's command asks of its job: always a token.
fn long_ask(cmd: &Command) -> Option<ryu_session::job::Ask> {
    let long = match cmd {
        Command::Parts(
            PartsCmd::Sync { long, .. }
            | PartsCmd::Refresh { long, .. }
            | PartsCmd::Search { long, .. }
            | PartsCmd::Show { long, .. },
        ) => long,
        Command::Import(
            ImportCmd::Design { long, .. }
            | ImportCmd::Update { long, .. }
            | ImportCmd::Check { long, .. },
        ) => long,
        Command::Release(ReleaseCmd::Package {
            cmd: Some(PackageCmd::Verify { long, .. }),
            ..
        }) => long,
        Command::Release(ReleaseCmd::Package {
            cmd: None,
            args: PackageArgs { long, .. },
        }) => long,
        Command::Sim(SimCmd::Run { long, .. }) => long,
        Command::Libcomp(LibcompCmd::Create { long, .. }) => long,
        Command::Batch { long, .. } => long,
        _ => return None,
    };
    Some(ryu_session::job::Ask {
        progress: long.progress,
        token: Some(long.token.clone().unwrap_or_else(cli_token)),
    })
}

/// A progress line on stderr, when asked for: `fetch: 3/40 files
/// (components-res-001.jsonl.gz)`.
fn progress_line(print: bool, p: &Value) {
    if print && p.get("end").is_none() {
        eprintln!(
            "{}: {}/{} {} ({})",
            p["phase"].as_str().unwrap_or(""),
            p["done"],
            p["total"],
            p["unit"].as_str().unwrap_or(""),
            p["item"].as_str().unwrap_or("")
        );
    }
}

/// A picture's format: as given, else from the file's extension.
/// Opens `url` in the browser, not waiting for it (ryueda 19.E), once
/// `ryueda::browse::checked` passes it: an http or https URL, opened
/// without a shell (#1953 review round 1).
fn open_url(url: &str) -> Result<()> {
    use ryueda::browse::OpenError;
    ryueda::browse::open(url).map_err(|e| match e {
        OpenError::Refused(r) => Error::new(
            Code::InvalidParam,
            format!("the datasheet {url:?} isn't opened: {r}"),
        )
        .with("param", "datasheet")
        .with("datasheet", url),
        OpenError::Spawn(e) => Error::new(Code::Io, format!("opening {url}: {e}")).with("url", url),
    })
}

fn picture_format(given: Option<&str>, out: &std::path::Path) -> Result<ryueda::schemcmd::Format> {
    Ok(match given {
        Some("svg") => ryueda::schemcmd::Format::Svg,
        Some("png") => ryueda::schemcmd::Format::Png,
        Some(f) => {
            return Err(Error::new(
                Code::Usage,
                format!("{f:?} isn't a format: svg or png"),
            ));
        }
        None => match out.extension().and_then(|e| e.to_str()) {
            Some(e) if e.eq_ignore_ascii_case("png") => ryueda::schemcmd::Format::Png,
            _ => ryueda::schemcmd::Format::Svg,
        },
    })
}

/// The result to print; bytes the answer carries go to `--out` (relative
/// to where the CLI runs as if started), atomically.
/// `--at X,Y` on a sheet: two lengths, millimetres unless a unit is given.
fn sheet_at(at: &str) -> Result<[String; 2]> {
    let v: Vec<String> = at.split(',').map(|s| s.trim().to_owned()).collect();
    <[String; 2]>::try_from(v)
        .map_err(|_| Error::new(Code::InvalidParam, "--at is X,Y").with("param", "at"))
}

fn deliver(cmd: &Command, here: &std::path::Path, a: Answer) -> Result<Value> {
    // What this writes from the answer (a package's folder, a testbench's
    // files) isn't cut short (#2587).
    ryu_session::interrupt::writing::<ryueda::Eda>();
    // A report written as text (lib check's, #711) is read back here, in
    // a process that ends once it prints it.
    let a = a.into_json()?;
    if let Command::Libcomp(LibcompCmd::Datasheet { open: true, .. }) = cmd {
        let mut result = a.result;
        let Some(url) = result["url"].as_str().map(str::to_owned) else {
            return Err(Error::new(
                Code::NotFound,
                format!(
                    "{} has no datasheet to open",
                    result["libcomp"].as_str().unwrap_or("it")
                ),
            )
            .with("reference", &result["libcomp"]));
        };
        open_url(&url)?;
        result["opened"] = json!(true);
        return Ok(result);
    }
    if let Command::Board(BoardCmd::Model3d { out: Some(out), .. }) = cmd {
        let mut result = a.result;
        write_model3d(&here.join(out), &mut result)?;
        result["out"] = json!(out);
        return Ok(result);
    }
    if let Command::Board(BoardCmd::Mcad { out: Some(out), .. }) = cmd {
        let mut result = a.result;
        write_mcad(&here.join(out), &mut result)?;
        result["out"] = json!(out);
        return Ok(result);
    }
    if let Command::Board(BoardCmd::Export { out, .. }) = cmd {
        let mut result = a.result;
        let blob = a.binary.unwrap_or_default();
        write_package(&here.join(out), &mut result, &blob)?;
        result["out"] = json!(out);
        if let Some(o) = result.as_object_mut() {
            o.remove("binary");
        }
        return Ok(result);
    }
    if let Command::Sim(SimCmd::Run { out: Some(out), .. })
    | Command::Board(BoardCmd::Si(SiCmd::Run { out: Some(out), .. }))
    | Command::Board(BoardCmd::Pi(PiCmd::Run { out: Some(out), .. }))
    | Command::Review(ReviewCmd::Brief { out: Some(out), .. }) = cmd
    {
        let mut result = a.result;
        write_sim_files(&here.join(out), &mut result)?;
        result["out"] = json!(out);
        return Ok(result);
    }
    if let Command::Sim(SimCmd::Netlist { out: Some(out), .. }) = cmd {
        let mut result = a.result;
        let text = result
            .as_object_mut()
            .and_then(|o| o.remove("text"))
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| Error::new(Code::Internal, "sim.netlist answered with no text"))?;
        ryueda::source::write_atomic(&here.join(out), text.as_bytes())?;
        result["out"] = json!(out);
        return Ok(result);
    }
    if let Command::Bom {
        cmd: None,
        show: BomShow { out: Some(out), .. },
    } = cmd
    {
        let mut result = a.result;
        let csv = result
            .as_object_mut()
            .and_then(|o| o.remove("csv"))
            .and_then(|v| v.as_str().map(str::to_owned))
            .ok_or_else(|| {
                Error::new(
                    Code::InvalidParam,
                    "--out writes CSV: leave out --format or give csv",
                )
                .with("param", "format")
            })?;
        ryueda::source::write_atomic(&here.join(out), csv.as_bytes())?;
        result["out"] = json!(out);
        return Ok(result);
    }
    if let Command::Release(ReleaseCmd::Package {
        cmd: None,
        args: PackageArgs { out, into, .. },
    }) = cmd
    {
        let mut result = a.result;
        let zip = a
            .binary
            .ok_or_else(|| Error::new(Code::Internal, "release.package answered with no zip"))?;
        let name = result["file_name"]
            .as_str()
            .unwrap_or("package.zip")
            .to_owned();
        let folder = out.as_ref().is_some_and(|o| {
            let t = o.to_string_lossy();
            t.ends_with('/') || t.ends_with('\\') || here.join(o).is_dir()
        });
        let target = match (out, into) {
            (Some(o), _) => here.join(o),
            (None, Some(i)) => here.join(i).join(&name),
            (None, None) => here.join(&name),
        };
        if folder {
            refuse_inside(&target, &find_root(here)?)?;
            let files = ryupdm::package::zip::read(&zip, u64::MAX, &[])
                .map_err(|u| Error::new(Code::Internal, format!("the package {}", u.text())))?;
            for (p, d) in &files {
                let at = target.join(p);
                if let Some(parent) = at.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
                }
                ryueda::source::write_atomic(&at, d)?;
            }
        } else {
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| Error::io(parent, &e))?;
            }
            ryueda::source::write_atomic(&target, &zip)?;
        }
        result["out"] = json!(target);
        return Ok(result);
    }
    let Some(bytes) = a.binary else {
        return Ok(a.result);
    };
    let (Command::Render { out, .. }
    | Command::Board(BoardCmd::Render { out, .. })
    | Command::Board(BoardCmd::Document(DocumentCmd::Render { out, .. }))
    | Command::Board(BoardCmd::Document(DocumentCmd::Export { out, .. }))
    | Command::Board(BoardCmd::Scene { out: Some(out), .. })
    | Command::Board(BoardCmd::ModelMesh { out, .. })
    | Command::Footprint(FootprintCmd::Render { out, .. })
    | Command::Symbol(SymbolCmd::Render { out, .. })
    | Command::Output { out, .. }
    | Command::Place {
        render: Some(out), ..
    }
    | Command::Layout {
        render: Some(out), ..
    }) = cmd
    else {
        return Err(Error::new(
            Code::Internal,
            "bytes with nowhere to write them",
        ));
    };
    ryueda::source::write_atomic(&here.join(out), &bytes)?;
    let mut result = a.result;
    result["out"] = json!(out);
    Ok(result)
}

/// Refuses a package folder in the project: its files would be left
/// there untracked, beside the project's own (ryucad's rule).
fn refuse_inside(dir: &std::path::Path, root: &std::path::Path) -> Result<()> {
    // Folded to ASCII lower case: Windows and macOS find `<project>` and
    // `<PROJECT>` the same folder.
    let fold = |p: &std::path::Path| {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_ascii_lowercase())
            .collect::<Vec<_>>()
    };
    let canon = |p: &std::path::Path| {
        // The folder may not exist yet: its nearest existing ancestor.
        let mut base = p.to_path_buf();
        let mut rest = Vec::new();
        while !base.exists() {
            match (base.file_name().map(ToOwned::to_owned), base.parent()) {
                (Some(n), Some(parent)) => {
                    rest.push(n);
                    base = parent.to_path_buf();
                }
                _ => break,
            }
        }
        let mut c = base.canonicalize().unwrap_or(base);
        for n in rest.into_iter().rev() {
            c.push(n);
        }
        c
    };
    if fold(&canon(dir)).starts_with(&fold(&canon(root))) {
        return Err(Error::new(
            Code::InvalidParam,
            format!(
                "out {} is inside the project: a package folder is written outside it (or ask for a zip)",
                dir.display()
            ),
        )
        .with("param", "out")
        .with("path", dir.to_string_lossy()));
    }
    Ok(())
}

/// `board model3d`'s answer into `dir` (ryueda 19.F): `model3d.json`,
/// and each cached mesh copied from its `path` to `<key>.mesh`, its
/// colours beside it as `<key>.looks.json`. A mesh not yet made is
/// left out; the answer still says it is pending.
fn write_model3d(dir: &std::path::Path, result: &mut Value) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
    for m in result["meshes"].as_array_mut().into_iter().flatten() {
        let Some(path) = m.as_object_mut().and_then(|o| o.remove("path")) else {
            continue;
        };
        let (Some(src), Some(key)) = (path.as_str(), m["key"].as_str()) else {
            continue;
        };
        let src = std::path::Path::new(src);
        let bytes = std::fs::read(src).map_err(|e| Error::io(src, &e))?;
        ryueda::source::write_atomic(&dir.join(format!("{key}.mesh")), &bytes)?;
        let looks = src.with_extension("looks.json");
        let bytes = std::fs::read(&looks).map_err(|e| Error::io(&looks, &e))?;
        ryueda::source::write_atomic(&dir.join(format!("{key}.looks.json")), &bytes)?;
    }
    let text = serde_json::to_string_pretty(result).expect("JSON");
    ryueda::source::write_atomic(&dir.join("model3d.json"), text.as_bytes())?;
    Ok(())
}

/// `board mcad`'s answer into `dir` (ryueda 9.B): the document as its
/// `file_name`, each model copied from its `source` to
/// `models/<blake3>.step`, model files an earlier run left that aren't
/// named removed. The document's text leaves the printed answer.
fn write_mcad(dir: &std::path::Path, result: &mut Value) -> Result<()> {
    let name = result["file_name"]
        .as_str()
        .unwrap_or("board.pcba.json")
        .to_owned();
    let text = result
        .as_object_mut()
        .and_then(|o| o.remove("document"))
        .and_then(|t| t.as_str().map(str::to_owned))
        .unwrap_or_default();
    let models = dir.join("models");
    std::fs::create_dir_all(&models).map_err(|e| Error::io(&models, &e))?;
    let mut named = std::collections::BTreeSet::new();
    for m in result["models"].as_array_mut().into_iter().flatten() {
        let Some(b3) = m["blake3"].as_str().map(str::to_owned) else {
            continue;
        };
        let to = format!("{b3}.step");
        // A pinned library's model comes as its text (#1477), or its bytes
        // in hex when they aren't UTF-8, dropped from the printed answer;
        // a working tree's by its path.
        let text = m.as_object_mut().and_then(|o| o.remove("text"));
        let hex = m.as_object_mut().and_then(|o| o.remove("hex"));
        let bytes = match (text, hex) {
            (Some(Value::String(t)), _) => t.into_bytes(),
            (_, Some(Value::String(h))) => ryueda::board::mcad::unhex(&h).ok_or_else(|| {
                Error::new(Code::Internal, format!("model {b3}'s bytes aren't hex"))
            })?,
            _ => {
                let Some(src) = m["source"].as_str() else {
                    continue;
                };
                std::fs::read(src).map_err(|e| Error::io(std::path::Path::new(src), &e))?
            }
        };
        ryueda::source::write_atomic(&models.join(&to), &bytes)?;
        named.insert(to);
    }
    if let Ok(entries) = std::fs::read_dir(&models) {
        for e in entries.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            let stale = n.len() == 64 + 5
                && n.ends_with(".step")
                && n[..64].bytes().all(|b| b.is_ascii_hexdigit())
                && !named.contains(&n);
            if stale {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    ryueda::source::write_atomic(&dir.join(&name), text.as_bytes())?;
    Ok(())
}

/// Pixels a millimetre of a testbench's plots' PNGs: a 160 mm figure is
/// 1280 pixels wide.
const PLOT_PX_PER_MM: f32 = 8.0;

/// `sim run --out`'s files into `dir` (made when missing), each
/// atomically: the answer's CSV, JSON and SVG text, and each SVG
/// rasterised to a PNG beside it through the schematics' renderer. The
/// answer's `files` becomes the names written, in order.
fn write_sim_files(dir: &std::path::Path, result: &mut Value) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
    let files = result
        .as_object_mut()
        .and_then(|o| o.remove("files"))
        .unwrap_or_default();
    let mut written = Vec::new();
    for f in files.as_array().into_iter().flatten() {
        let (Some(name), Some(text)) = (f["name"].as_str(), f["text"].as_str()) else {
            continue;
        };
        if name.contains(['/', '\\']) || name.starts_with('.') {
            return Err(Error::new(
                Code::Internal,
                format!("sim.run answered a file named {name:?}"),
            ));
        }
        ryueda::source::write_atomic(&dir.join(name), text.as_bytes())?;
        written.push(name.to_owned());
        if let Some(stem) = name.strip_suffix(".svg") {
            let png = format!("{stem}.png");
            let bytes = ryueda::schemcmd::png(text, PLOT_PX_PER_MM)?;
            ryueda::source::write_atomic(&dir.join(&png), &bytes)?;
            written.push(png);
        }
    }
    result["files"] = json!(written);
    Ok(())
}

/// Writes an export's files into `dir` (made when missing), each
/// atomically, and drops their `text` from the printed answer. A folder
/// holding files but no manifest is refused. The manifest is written
/// last, once every other file is in place, and only then are an
/// earlier export's files this one didn't write removed. So an export
/// that fails partway leaves the earlier manifest, and the folder is
/// taken again (5.C's review: it was refused as `invalid_param` until
/// someone cleared it by hand).
fn write_package(dir: &std::path::Path, result: &mut Value, blob: &[u8]) -> Result<()> {
    use ryueda::board::export::MANIFEST;
    let mut earlier: Vec<String> = Vec::new();
    if dir.exists() {
        let any = std::fs::read_dir(dir)
            .map_err(|e| Error::io(dir, &e))?
            .next()
            .is_some();
        if any {
            let old: Value = std::fs::read_to_string(dir.join(MANIFEST))
                .ok()
                .and_then(|t| serde_json::from_str(&t).ok())
                .ok_or_else(|| {
                    Error::new(
                        Code::InvalidParam,
                        format!(
                            "{} holds files and no {MANIFEST}: give a new or empty folder",
                            dir.display()
                        ),
                    )
                    .with("param", "out")
                })?;
            earlier = old["files"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|f| f["name"].as_str())
                .filter(|n| !n.contains(['/', '\\']) && !n.starts_with('.') && *n != MANIFEST)
                .map(str::to_owned)
                .collect();
        }
    }
    std::fs::create_dir_all(dir).map_err(|e| Error::io(dir, &e))?;
    // A text file's content is its `text`; a binary one's (a drawing's
    // PDF, ryueda 20.E) its slice of the answer's bytes at its `offset`.
    let mut files: Vec<(String, Vec<u8>)> = result["files"]
        .as_array_mut()
        .into_iter()
        .flatten()
        .map(|f| {
            let name = f["name"].as_str().unwrap_or_default().to_owned();
            let len = f["bytes"].as_u64();
            let o = f.as_object_mut();
            let offset = o
                .as_ref()
                .and_then(|o| o.get("offset"))
                .and_then(Value::as_u64);
            let data = match (offset, len) {
                (Some(at), Some(n)) => blob
                    .get(at as usize..(at + n) as usize)
                    .ok_or_else(|| {
                        Error::new(
                            Code::Internal,
                            format!("{name}'s bytes aren't in the answer"),
                        )
                    })?
                    .to_vec(),
                _ => o
                    .and_then(|o| o.remove("text"))
                    .and_then(|t| t.as_str().map(|s| s.as_bytes().to_vec()))
                    .unwrap_or_default(),
            };
            if let Some(o) = f.as_object_mut() {
                o.remove("offset");
            }
            Ok((name, data))
        })
        .collect::<Result<_>>()?;
    // The manifest last; a stable sort keeps the others' order.
    files.sort_by_key(|(name, _)| name == MANIFEST);
    // Every file renamed into place first and synced together after, so
    // the package waits on the file system's journal once, not once a
    // file (#270). All are synced before the answer is printed, a failed
    // export's too.
    ryueda::source::defer_syncs();
    let written = files
        .iter()
        .try_for_each(|(name, data)| ryueda::source::write_atomic(&dir.join(name), data));
    ryueda::source::flush_syncs();
    written?;
    for name in earlier {
        if !files.iter().any(|(n, _)| *n == name) {
            let _ = std::fs::remove_file(dir.join(&name));
        }
    }
    Ok(())
}

/// Whether the arguments ask only for the version the way most tools take
/// it (`--version`, `-V`), beside `--pretty`: answered as `ryueda version`.
fn version_flag(args: &[String]) -> bool {
    let (flags, rest): (Vec<&String>, Vec<&String>) = args
        .iter()
        .skip(1)
        .partition(|a| *a == "--version" || *a == "-V");
    !flags.is_empty() && rest.iter().all(|a| *a == "--pretty")
}

/// Top-level help's last words: where an agent starts (owner's ruling,
/// 2026-12-16).
const ROOT_GUIDE: &str = "Agents: start with `ryueda docs` (guides from this build: the loop, schematics, boards, parts, review, pitfalls), or `ryueda docs <topic>`. `ryueda skills install` puts them in ~/.claude/skills as agent skills (the installers do it for you). Every command answers one JSON document; `ryueda errors` lists the error codes.";

/// The skill whose guide covers a top-level command (ryueda 15.F).
fn guide_for(command: &str) -> &'static str {
    match command {
        "board" | "preset" | "class" | "query" => "ryueda-board",
        "block" | "component" | "connect" | "disconnect" | "nc" | "net" | "instance" | "rail"
        | "design" | "netlist" | "erc" | "lint" | "annotate" | "tag" | "title-block" | "style"
        | "place" | "layout" | "describe" | "render" | "output" | "scene" => "ryueda-schematic",
        "lib" | "symbol" | "footprint" | "libcomp" | "parts" | "import" | "standards" => {
            "ryueda-parts"
        }
        "review" | "comment" | "comments" | "assume" | "sim" | "check" => "ryueda-review",
        _ => "ryueda-start",
    }
}

/// The guide for the command a whole argv names: its first word that
/// isn't a flag or a global flag's value.
fn guide_of(args: &[String]) -> &'static str {
    let mut words = args.iter().skip(1);
    while let Some(w) = words.next() {
        match w.as_str() {
            "-C" | "--as" | "--assume" | "--confirm" | "--assume-ref" | "--assume-field" => {
                words.next();
            }
            w if w.starts_with('-') => {}
            w => return guide_for(w),
        }
    }
    "ryueda-start"
}

/// The CLI's command, every help pointing at its guide: the top level at
/// `ryueda docs` and the skills, every other command (groups and leaves)
/// at its group's skill (ryueda 15.F, question 1999).
fn command() -> clap::Command {
    use clap::CommandFactory;
    fn point(c: clap::Command, guide: &'static str) -> clap::Command {
        let names: Vec<String> = c
            .get_subcommands()
            .map(|s| s.get_name().to_owned())
            .collect();
        let line = format!(
            "Guide: `ryueda docs {guide}` (every guide: `ryueda docs`; as agent skills: `ryueda skills install`)."
        );
        // A command's own long help (testbench ops) keeps its text first.
        let long = match c.get_after_long_help() {
            Some(own) => format!("{own}\n\n{line}"),
            None => line.clone(),
        };
        let c = c.after_help(line).after_long_help(long);
        names
            .iter()
            .fold(c, |c, n| c.mut_subcommand(n, |s| point(s, guide)))
    }
    let root = Cli::command()
        .after_help(ROOT_GUIDE)
        .after_long_help(ROOT_GUIDE);
    let names: Vec<String> = root
        .get_subcommands()
        .map(|s| s.get_name().to_owned())
        .collect();
    /// Each JSON flag's long help ends with its example (ryueda 15.C),
    /// the one `ryueda schema` gives; the short help (`-h`) is untouched.
    fn examples(c: clap::Command, path: &str) -> clap::Command {
        let names: Vec<String> = c
            .get_subcommands()
            .map(|s| s.get_name().to_owned())
            .collect();
        let c = c.mut_args(|a| {
            let Some(line) = example_line(&a, path) else {
                return a;
            };
            let help = a
                .get_long_help()
                .or(a.get_help())
                .map(ToString::to_string)
                .unwrap_or_default();
            a.long_help(format!("{help}\n\n{line}"))
        });
        names.iter().fold(c, |c, n| {
            let p = if path.is_empty() {
                n.clone()
            } else {
                format!("{path} {n}")
            };
            c.mut_subcommand(n, |s| examples(s, &p))
        })
    }
    /// Each reference argument's long help ends with the forms its kind
    /// takes (ryueda 15.D, #1562), the forms `not_found` names.
    fn forms(c: clap::Command, path: &str) -> clap::Command {
        let names: Vec<String> = c
            .get_subcommands()
            .map(|s| s.get_name().to_owned())
            .collect();
        let c = c.mut_args(|a| {
            let Some(line) = forms_of(&a, path) else {
                return a;
            };
            let help = a
                .get_long_help()
                .or(a.get_help())
                .map(ToString::to_string)
                .unwrap_or_default();
            a.long_help(format!("{help}\n\n{line}"))
        });
        names.iter().fold(c, |c, n| {
            let p = if path.is_empty() {
                n.clone()
            } else {
                format!("{path} {n}")
            };
            c.mut_subcommand(n, |s| forms(s, &p))
        })
    }
    let root = names.iter().fold(root, |root, n| {
        root.mut_subcommand(n, |s| point(s, guide_for(n)))
    });
    forms(examples(root, ""), "")
}

/// The forms a reference argument of command `path` takes, by its value
/// name (ryueda 15.D): `None` for an argument that names no object.
fn forms_of(a: &clap::Arg, path: &str) -> Option<&'static str> {
    use ryueda::refs::*;
    if !a.get_action().takes_values() || a.is_hide_set() || a.is_global_set() {
        return None;
    }
    let name = a.get_value_names().and_then(|v| v.first()).map_or_else(
        || a.get_id().to_string().to_uppercase(),
        ToString::to_string,
    );
    // A library's pins and components are its own, not the design's.
    if path.starts_with("lib ") || path.starts_with("libcomp ") {
        return None;
    }
    let board = path == "board" || path.starts_with("board ");
    Some(match name.as_str() {
        "COMPONENT" | "COMPONENTS" => FORMS_COMPONENT,
        "PIN" | "PINS" if a.get_id() != "unset_pin_data" => FORMS_PIN,
        "NET" | "NETS" => FORMS_NET,
        "RAIL" => FORMS_RAIL,
        "NODE" => FORMS_NODE,
        "REF" | "REFS" | "A" | "B" | "FROM" if board => FORMS_BOARD_ITEM,
        "REF" | "REFS" => FORMS_ANY,
        _ => return None,
    })
}

/// The command's words in `args` (the program's name first): every word
/// that isn't a flag or a global flag's value, as [`guide_of`] skips them.
fn command_words(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let mut words = args.iter().skip(1);
    while let Some(w) = words.next() {
        match w.as_str() {
            "-C" | "--as" | "--assume" | "--confirm" | "--assume-ref" | "--assume-field" => {
                words.next();
            }
            w if w.starts_with('-') => {}
            w => out.push(w.to_owned()),
        }
    }
    out
}

/// The command tree below `words` as JSON (ryueda 15.C): each command's
/// words, summary and method; each flag's name, summary, type (`json`,
/// `text` or `switch`), defaults, values, whether it repeats and whether
/// it takes `@FILE` and `-` (`file`), a JSON flag's schema by `$ref`
/// into `ryueda schema`. Hidden commands and flags are left out, and the
/// global flags are listed only at the top.
fn help_json(words: &[String]) -> Result<Value> {
    fn flag(a: &clap::Arg, path: &str) -> Value {
        let takes = a.get_action().takes_values();
        let json = takes
            && a.get_value_names()
                .is_some_and(|v| v.iter().any(|n| n.contains("JSON")));
        let name = match (a.get_long(), a.get_short()) {
            (Some(l), _) => format!("--{l}"),
            (None, Some(c)) => format!("-{c}"),
            (None, None) => a.get_id().to_string(),
        };
        let mut f = json!({
            "name": name,
            "summary": a.get_help().map(ToString::to_string),
            "type": if json { "json" } else if takes { "text" } else { "switch" },
            "default": a
                .get_default_values()
                .iter()
                .map(|v| v.to_string_lossy().into_owned())
                .collect::<Vec<_>>(),
            "values": a
                .get_possible_values()
                .iter()
                .filter(|v| !v.is_hide_set())
                .map(|v| v.get_name().to_owned())
                .collect::<Vec<_>>(),
            "repeats": matches!(a.get_action(), clap::ArgAction::Append | clap::ArgAction::Count),
            "file": json,
        });
        if json {
            let name = a
                .get_long()
                .map_or_else(|| a.get_id().to_string(), |l| l.to_owned());
            f["$ref"] = json!(format!("ryueda schema {path}#/flags/--{name}"));
        }
        f
    }
    fn node(c: &clap::Command, path: &str) -> Value {
        let ws: Vec<&str> = path.split(' ').filter(|w| !w.is_empty()).collect();
        json!({
            "command": path,
            "summary": c.get_about().map(ToString::to_string),
            "method": ryueda::schema::method_of(&ws),
            "flags": c
                .get_arguments()
                // The global flags once, at the top.
                .filter(|a| !a.is_hide_set() && a.get_id() != "help" && a.get_id() != "version")
                .filter(|a| path.is_empty() || !a.is_global_set())
                .map(|a| flag(a, path))
                .collect::<Vec<_>>(),
            "commands": c
                .get_subcommands()
                .filter(|s| !s.is_hide_set() && s.get_name() != "help")
                .map(|s| {
                    let p = if path.is_empty() {
                        s.get_name().to_owned()
                    } else {
                        format!("{path} {}", s.get_name())
                    };
                    node(s, &p)
                })
                .collect::<Vec<_>>(),
        })
    }
    let mut c = command();
    c.build();
    for w in words {
        c = c.find_subcommand(w).cloned().ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                format!(
                    "no command `{}`; `ryueda --help --json` lists them",
                    words.join(" ")
                ),
            )
            .with("param", "words")
        })?;
    }
    Ok(node(&c, &words.join(" ")))
}

/// A JSON flag's help's example line (ryueda 15.C), from its
/// `schema::FLAGS` entry: `Example: --ops '[…]'`, `Example: --property
/// 'NAME={…}'` for a `NAME=JSON` value, `Example: '{…}'` for a
/// positional. A JSON flag is one whose value name holds `JSON`.
fn example_line(a: &clap::Arg, path: &str) -> Option<String> {
    if !a.get_action().takes_values() {
        return None;
    }
    let value_name = a
        .get_value_names()?
        .iter()
        .map(ToString::to_string)
        .find(|n| n.contains("JSON"))?;
    let long = a.get_long().unwrap_or(a.get_id().as_str());
    let f = ryueda::schema::flag(path, long)?;
    let ex = (f.example)().to_string();
    let value = match value_name.split_once('=') {
        Some((name, _)) => format!("{name}={ex}"),
        None => ex,
    };
    Some(match a.get_long() {
        Some(l) => format!("Example: --{l} '{value}'"),
        None => format!("Example: '{value}'"),
    })
}

/// `ryueda docs`: one topic's Markdown, or the index; an unknown topic is
/// `not_found` in JSON, with the topics there are.
fn docs(topic: Option<&str>, pretty: bool) -> ExitCode {
    use std::io::Write;
    let s = ryueda::skills::shipped();
    let text = match topic {
        None => Ok(docs_index(&s)),
        Some(name) => match ryu_doc::skills::topic(&s, name) {
            Ok(Some(t)) => Ok(t),
            Ok(None) => Err(Error::new(
                Code::NotFound,
                format!("no guide {name:?}; `ryueda docs` lists them"),
            )
            .with(
                "known",
                ryu_doc::skills::topics(s.files)
                    .into_iter()
                    .map(|t| t.name)
                    .collect::<Vec<_>>(),
            )),
            Err(e) => Err(e),
        },
    };
    match text {
        Ok(t) => {
            let _ = std::io::stdout().lock().write_all(t.as_bytes());
            ExitCode::SUCCESS
        }
        Err(e) => finish(Err(e), Vec::new(), pretty),
    }
}

/// The guides, skills first with their references under them.
fn docs_index(s: &ryu_doc::skills::Shipped) -> String {
    let mut out = format!(
        "# ryueda guides ({})\n\nPrint one with `ryueda docs <topic>`. Install them as agent skills with `ryueda skills install` (into ~/.claude/skills; --dir for another folder).\n\n| Topic | Use it when |\n|---|---|\n",
        s.version
    );
    for t in ryu_doc::skills::topics(s.files) {
        let name = if t.name.contains('/') {
            format!("&nbsp;&nbsp;`{}`", t.name)
        } else {
            format!("`{}`", t.name)
        };
        out += &format!("| {name} | {} |\n", t.description.replace('|', "\\|"));
    }
    out
}

/// `ryueda skills list|install`.
fn skills(cmd: &SkillsCmd, here: &std::path::Path, warnings: &mut Vec<String>) -> Result<Value> {
    let s = ryueda::skills::shipped();
    let (SkillsCmd::List { dir } | SkillsCmd::Install { dir }) = cmd;
    let dir = match dir {
        Some(d) => here.join(d),
        None => ryu_doc::skills::default_dir().ok_or_else(|| {
            Error::new(
                Code::InvalidParam,
                "no home folder to find ~/.claude/skills in: give --dir",
            )
            .with("param", "dir")
        })?,
    };
    if let SkillsCmd::Install { .. } = cmd {
        let r = ryu_doc::skills::install(&dir, &s)?;
        for (name, why) in &r.skipped {
            warnings.push(format!("skill {name} not installed: {why}"));
        }
        let mut v = json!(r);
        v["version"] = json!(s.version);
        v["hash"] = json!(s.hash);
        return Ok(v);
    }
    let have = ryu_doc::skills::installed(&dir, s.product);
    let topics = ryu_doc::skills::topics(s.files);
    let list: Vec<Value> = topics
        .iter()
        .filter(|t| !t.name.contains('/'))
        .map(|t| {
            let found = have.iter().find(|i| i.name == t.name);
            let state = match found {
                Some(i) if i.version == s.version && i.commit == s.commit => "installed",
                Some(_) => "stale",
                None if dir.join(&t.name).exists() => "foreign",
                None => "missing",
            };
            let prefix = format!("{}/", t.name);
            json!({
                "name": t.name,
                "description": t.description,
                "references": topics
                    .iter()
                    .filter(|r| r.name.starts_with(&prefix))
                    .map(|r| r.name.as_str())
                    .collect::<Vec<_>>(),
                "state": state,
                "installed": found,
            })
        })
        .collect();
    Ok(json!({"dir": dir, "version": s.version, "hash": s.hash, "skills": list}))
}

pub fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    if version_flag(&args) {
        let pretty = args.iter().any(|a| a == "--pretty");
        return finish(Ok(json!(VersionInfo::current())), Vec::new(), pretty);
    }
    // Value parsers read `@FILE` relative to `-C` (ryueda 15.C, #1196).
    if let Some(d) = dash_c(&args) {
        HERE.with(|h| *h.borrow_mut() = d);
    }
    // `--help --json` (ryueda 15.C): the command tree as JSON. Only the
    // two together, in this order: `title-block put --json` is a flag.
    if let Some(i) = args
        .windows(2)
        .position(|w| w[0] == "--help" && w[1] == "--json")
    {
        let pretty = args.iter().any(|a| a == "--pretty");
        return finish(help_json(&command_words(&args[..i])), Vec::new(), pretty);
    }
    let cli = match parse_cli(&args) {
        Ok(cli) => cli,
        Err(e) => {
            use clap::error::ErrorKind;
            // `ryueda` alone, like --help, is a person asking: but a command
            // missing its subcommand is a usage error, in JSON, like any
            // other.
            let bare = args.len() <= 1;
            if matches!(e.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion)
                || (e.kind() == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand && bare)
            {
                let _ = e.print();
                return ExitCode::SUCCESS;
            }
            let err = Error::new(Code::Usage, e.render().to_string().trim().to_owned()).with(
                "hint",
                format!(
                    "`--help` on the command, or its guide: `ryueda docs {}`",
                    guide_of(&args)
                ),
            );
            return finish(Err(err), Vec::new(), args.iter().any(|a| a == "--pretty"));
        }
    };
    // Git reads a textconv's output as the file's text, not JSON.
    if let Command::Git(GitCmd::Textconv { file }) = &cli.command {
        return match std::fs::read(file) {
            Ok(bytes) => {
                use std::io::Write;
                let text = ryueda::textconv::textconv_named(&bytes, file.to_str());
                match std::io::stdout().lock().write_all(&text) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(_) => ExitCode::from(Code::Io.exit_code()),
                }
            }
            Err(e) => finish(Err(Error::io(file, &e)), Vec::new(), cli.pretty),
        };
    }
    // Guides are Markdown for the agent reading them, as --help is text.
    if let Command::Docs { topic } = &cli.command {
        return docs(topic.as_deref(), cli.pretty);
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
    if let Command::Merge(MergeCmd::Status { hook: true, .. }) = &cli.command {
        let here = match &cli.dir {
            Some(d) => d.clone(),
            None => std::env::current_dir().unwrap_or_default(),
        };
        return hook_check(&here);
    }
    // A session writes its own answers, one JSON-RPC line each.
    if let Command::Session { .. } = &cli.command {
        let here = match &cli.dir {
            Some(d) => std::path::absolute(d).unwrap_or_else(|_| d.clone()),
            None => std::env::current_dir().unwrap_or_default(),
        };
        return ryu_session::stdio::main::<ryueda::Eda>(here, participant(&cli), no_daemon(&cli));
    }
    let mut warnings = Vec::new();
    let outcome = run(&cli, &mut warnings);
    // `check` answers its report passing or not (ryueda 22.F); a report
    // that doesn't pass still exits 1, for scripts and hooks.
    let failed = matches!(cli.command, Command::Check { .. })
        && outcome.as_ref().is_ok_and(|v| v["passed"] == false);
    let code = finish(outcome, warnings, cli.pretty);
    if failed {
        return ExitCode::from(1);
    }
    code
}

/// `ryueda git merge-driver`: merges, writes over `ours`, and exits 0 when
/// nothing is left to resolve, 1 when conflicts are (in the file's record,
/// or as Git's markers when it fell back to merging lines), 4 when a file
/// can't be read or written. Failures go to stderr: Git shows them.
fn merge_driver(
    base: &std::path::Path,
    ours: &std::path::Path,
    theirs: &std::path::Path,
    path: Option<&str>,
) -> ExitCode {
    let read = |p: &std::path::Path| std::fs::read(p).map_err(|e| Error::io(p, &e));
    let merged = (|| -> Result<ryueda::merge::Outcome> {
        let (out, outcome) = ryueda::merge::bytes(&read(base)?, &read(ours)?, &read(theirs)?);
        std::fs::write(ours, out).map_err(|e| Error::io(ours, &e))?;
        Ok(outcome)
    })();
    match merged {
        Ok(ryueda::merge::Outcome::Clean) => ExitCode::SUCCESS,
        Ok(_) => ExitCode::from(1),
        Err(e) => {
            eprintln!(
                "ryueda: merging {}: {}",
                path.unwrap_or(&ours.to_string_lossy()),
                e.message
            );
            ExitCode::from(Code::Io.exit_code())
        }
    }
}

/// `ryueda merge status --hook`: every ryueda project a merge in progress
/// concerns, checked in this process, then that what the commit would take
/// is what was checked. Exits 0 when nothing is unresolved, 1 otherwise,
/// saying what to settle on stderr.
fn hook_check(here: &std::path::Path) -> ExitCode {
    let projects = match ryu_git::merging_projects::<ryueda::Eda>(here) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("ryueda: checking the merge: {}", redact(&e.message));
            return ExitCode::from(1);
        }
    };
    let mut failed = false;
    // The commit guard (design 629): a commit that would leave a proposal
    // stale or change an official record, merge or not.
    match ryupdm::release::guard_for::<ryueda::Eda>(here) {
        Ok(found) => {
            for (root, list) in found {
                failed = true;
                eprintln!(
                    "ryueda: this commit would leave {} release problem(s) in {}:",
                    list.len(),
                    root.display()
                );
                for f in &list {
                    eprintln!("  {}: {}", f.code, redact(&f.message));
                }
            }
        }
        Err(e) => {
            failed = true;
            eprintln!(
                "ryueda: checking the release records staged: {}",
                redact(&e.message)
            );
        }
    }
    for root in projects {
        let at = root.display();
        match server::handle_safely(
            &mut None,
            None,
            None,
            &root,
            Request::MergeStatus { full: false },
        ) {
            Ok(a) => {
                // Duplicate board work: a note, never a failure (#1362).
                for w in a.result["warnings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|w| {
                        w["kind"] == "board_redundant" || w["kind"] == "component_redundant"
                    })
                {
                    let id = w["id"].as_str().unwrap_or_default();
                    eprintln!(
                        "ryueda: note: {id}: {} (a warning; `ryueda merge resolve {id} --repair drop_ours|drop_theirs` drops one side's)",
                        redact(w["message"].as_str().unwrap_or_default())
                    );
                }
                // Two new library components of one part (#1616): its
                // message says how to settle it.
                for w in a.result["warnings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|w| w["kind"] == "same_part")
                {
                    eprintln!(
                        "ryueda: note: {}: {}",
                        w["id"].as_str().unwrap_or_default(),
                        redact(w["message"].as_str().unwrap_or_default())
                    );
                }
                if a.result["clean"] != true {
                    failed = true;
                    let list = a.result["conflicts"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default();
                    eprintln!(
                        "ryueda: the merge leaves {} conflict(s) in {at}:",
                        list.len()
                    );
                    for c in &list {
                        eprintln!(
                            "  {} ({}, {}): {}",
                            c["id"].as_str().unwrap_or_default(),
                            c["kind"].as_str().unwrap_or_default(),
                            c["cause"].as_str().unwrap_or_default(),
                            redact(c["message"].as_str().unwrap_or_default())
                        );
                    }
                    if let Some(next) = a.result["next"].as_str() {
                        eprintln!("ryueda: {next}");
                    }
                }
            }
            Err(e) if e.code == Code::NotMerging => {}
            Err(e) => {
                failed = true;
                eprintln!("ryueda: checking the merge in {at}: {}", redact(&e.message));
            }
        }
        // The check read the work tree; the commit takes the index.
        let unstaged = ryueda::git::Repo::open(&root).and_then(|repo| match repo {
            Some(repo) => repo.unstaged(&ryueda::validate::own(&ryueda::session::current(&root)?)),
            None => Ok(Vec::new()),
        });
        match unstaged {
            Ok(paths) if paths.is_empty() => {}
            Ok(paths) => {
                failed = true;
                eprintln!(
                    "ryueda: {} file(s) in {at} differ from what would be committed; `git add` (or restore) them first:",
                    paths.len()
                );
                for p in &paths {
                    eprintln!("  {p}");
                }
            }
            Err(e) => {
                failed = true;
                eprintln!("ryueda: reading the index in {at}: {}", redact(&e.message));
            }
        }
    }
    if failed {
        eprintln!(
            "ryueda: see `ryueda merge status`, and settle them with `ryueda merge resolve` or by editing the project; `git commit --no-verify` skips this check"
        );
        return ExitCode::from(1);
    }
    ExitCode::SUCCESS
}

fn finish(outcome: Result<Value>, warnings: Vec<String>, pretty: bool) -> ExitCode {
    let (doc, code) = match outcome {
        Ok(result) => (
            json!({"ok": true, "result": result, "warnings": warnings}),
            0,
        ),
        Err(e) => {
            ryueda::error::details::check(&e);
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
        redact(&s.expect("JSON values always serialize"))
    );
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// ryueda 15.C: a value that is JSON or else a string (`merge resolve
    /// --value`, `config set`), inline or from a file: its last line ending
    /// dropped, UTF-16 decoded, a missing file refused naming the flag.
    #[test]
    fn loose_values_are_json_or_strings_from_files_too() {
        assert_eq!(loose_json("--value", "33k").unwrap(), json!("33k"));
        assert_eq!(
            loose_json("--value", r#"{"a": 1}"#).unwrap(),
            json!({"a": 1})
        );
        assert_eq!(loose_json("--value", r#""@x""#).unwrap(), json!("@x"));
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("v.txt");
        let at = format!("@{}", f.display());
        std::fs::write(&f, "33k\r\n").unwrap();
        assert_eq!(loose_json("--value", &at).unwrap(), json!("33k"));
        std::fs::write(&f, "[\"../boards\"]\n").unwrap();
        assert_eq!(loose_json("VALUE", &at).unwrap(), json!(["../boards"]));
        let mut utf16 = vec![0xFF, 0xFE];
        for u in "\"10k\"".encode_utf16() {
            utf16.extend(u.to_le_bytes());
        }
        std::fs::write(&f, utf16).unwrap();
        assert_eq!(loose_json("--value", &at).unwrap(), json!("10k"));
        let nope = format!("@{}", d.path().join("nope").display());
        let e = loose_json("--value", &nope).unwrap_err();
        assert_eq!(
            (e.code, e.details["flag"].as_str()),
            (Code::InvalidParam, Some("--value"))
        );
    }

    /// No subcommand's summary is a flattened group's: a command with no
    /// doc comment of its own takes its first group's (`board via
    /// delete` read "The revision a write is guarded by…", round 5.D).
    #[test]
    fn no_subcommand_borrows_a_groups_summary() {
        let groups: Vec<String> = [
            <Expect as clap::Args>::augment_args(clap::Command::new("g")),
            <Rev as clap::Args>::augment_args(clap::Command::new("g")),
        ]
        .iter()
        .filter_map(|g| g.get_about().map(ToString::to_string))
        .collect();
        fn walk(c: &clap::Command, path: &str, groups: &[String], bad: &mut Vec<String>) {
            for s in c.get_subcommands() {
                let here = format!("{path} {}", s.get_name());
                let about = s.get_about().map(ToString::to_string).unwrap_or_default();
                if groups.contains(&about) {
                    bad.push(here.clone());
                }
                walk(s, &here, groups, bad);
            }
        }
        // The whole command is built on the CLI's own stack, as `main` runs
        // it: a debug build's frames outgrow a test thread's 2 MiB (7.G).
        let bad = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(move || {
                let mut bad = Vec::new();
                walk(&Cli::command(), "ryueda", &groups, &mut bad);
                bad
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// ryueda 15.D (#1562): every reference argument's long help names
    /// the forms its kind takes.
    #[test]
    fn every_ref_argument_names_its_forms() {
        fn walk(c: &clap::Command, path: &str, seen: &mut Vec<String>, bad: &mut Vec<String>) {
            for a in c.get_arguments() {
                if let Some(want) = forms_of(a, path) {
                    seen.push(format!("{path} {}", a.get_id()));
                    let help = a
                        .get_long_help()
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    if !help.contains(want) {
                        bad.push(format!("{path} {}", a.get_id()));
                    }
                }
            }
            for s in c.get_subcommands() {
                let here = if path.is_empty() {
                    s.get_name().to_owned()
                } else {
                    format!("{path} {}", s.get_name())
                };
                walk(s, &here, seen, bad);
            }
        }
        let (seen, bad, finding) = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let (mut seen, mut bad) = (Vec::new(), Vec::new());
                let mut c = command();
                c.build();
                walk(&c, "", &mut seen, &mut bad);
                let finding = c
                    .find_subcommand_mut("review")
                    .and_then(|c| c.find_subcommand_mut("record"))
                    .and_then(|c| c.find_subcommand_mut("finding"))
                    .map(|c| c.render_long_help().to_string())
                    .unwrap_or_default();
                (seen, bad, finding)
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(bad.is_empty(), "{bad:#?}");
        assert!(seen.len() > 40, "{seen:#?}");
        assert!(finding.contains("lib/<alias>/libcomp/<id>"), "{finding}");
        // The forms are the ones `not_found` names.
        for kind in ["component show", "connect", "board route"] {
            assert!(
                seen.iter().any(|s| s.starts_with(kind)),
                "{kind}: {seen:#?}"
            );
        }
    }

    /// #1707: --through and --via become steps in the order given.
    #[test]
    fn steps_follow_the_command_line() {
        let argv = [
            "ryueda",
            "board",
            "route",
            "b",
            "--from",
            "R1/1",
            "--to",
            "R2/1",
            "--layer",
            "top",
            "--through",
            "1,1",
            "--via",
            "2,2",
            "--to-layer",
            "bottom",
            "--through",
            "3,3",
        ];
        let order = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(move || {
                let m = command().try_get_matches_from(argv).unwrap();
                let (_, b) = m.subcommand().unwrap();
                let (_, r) = b.subcommand().unwrap();
                step_order(r)
            })
            .unwrap()
            .join()
            .unwrap();
        assert_eq!(order, [false, true, false]);
        let s = steps_of(
            &["1,1".into(), "3,3".into()],
            &["2,2".into()],
            &["bottom".into()],
            &order,
            |v| spot_arg("--via", v),
        )
        .unwrap();
        assert!(s[0].through.is_some(), "{s:?}");
        assert!(s[1].via.is_some(), "{s:?}");
        assert!(s[2].through.is_some(), "{s:?}");
        // No order (a request built without argv): waypoints first.
        let s = steps_of(
            &["1,1".into()],
            &["2,2".into()],
            &["bottom".into()],
            &[],
            |v| spot_arg("--via", v),
        )
        .unwrap();
        assert!(s[0].through.is_some() && s[1].via.is_some(), "{s:?}");
    }

    /// #1706: `board rules set --help` names every plain key `set` takes.
    #[test]
    fn rules_set_help_names_every_key() {
        let help = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let mut c = Cli::command();
                let set = c
                    .find_subcommand_mut("board")
                    .and_then(|b| b.find_subcommand_mut("rules"))
                    .and_then(|r| r.find_subcommand_mut("set"))
                    .expect("board rules set");
                set.render_long_help().to_string()
            })
            .unwrap()
            .join()
            .unwrap();
        for k in ryueda::board::rulecmd::KEYS {
            if k.contains('<') || k.contains('|') {
                continue;
            }
            assert!(help.contains(k), "{k} isn't in `board rules set --help`");
        }
    }

    /// #1196: `@FILE` reads FILE, other text is itself; a missing file is
    /// refused with its path.
    #[test]
    fn a_json_flags_text_is_itself_or_a_files() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("ops.json");
        std::fs::write(&f, "[{\"op\": \"add\"}]\n").unwrap();
        assert_eq!(json_text("[1, 2]").unwrap(), "[1, 2]");
        assert_eq!(
            json_text(&format!("@{}", f.display())).unwrap(),
            "[{\"op\": \"add\"}]\n"
        );
        let missing = dir.path().join("nope.json");
        let e = json_text(&format!("@{}", missing.display())).unwrap_err();
        assert!(e.contains("nope.json"), "{e}");
    }

    /// ryueda 15.C: route's flags make the ask its `--ops` would (design
    /// 1366), and `--ops` takes one ask.
    #[test]
    fn a_routes_flags_and_its_ops_make_one_ask() {
        let flags = request_of(&[
            "board",
            "route",
            "main",
            "--net",
            "sda",
            "--from",
            "R1/2",
            "--to",
            "1,2",
            "--through",
            "3,4",
            "--via",
            "near:U1/5",
            "--to-layer",
            "bottom",
            "--width",
            "0.2",
            "--corners",
            "arc",
            "--mode",
            "walkaround",
            "--candidates",
            "2",
        ])
        .unwrap();
        let ops = request_of(&[
            "board", "route", "main", "--ops",
            r#"[{"net": "sda", "from": "R1/2", "to": ["1", "2"], "steps": [{"through": ["3", "4"]}, {"via": "near:U1/5", "to_layer": "bottom"}], "width": "0.2", "corners": "arc", "mode": "walkaround", "candidates": 2}]"#,
        ])
        .unwrap();
        assert_eq!(flags, ops);
        let e = request_of(&[
            "board",
            "route",
            "main",
            "--ops",
            r#"[{"net": "a"}, {"net": "b"}]"#,
        ])
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
        assert!(e.message.contains("ryueda batch"), "{}", e.message);
        let e = request_of(&["board", "route", "main", "--from", "R1/1", "--mode", "fast"])
            .unwrap_err();
        assert_eq!(e.details["flag"], "--mode");
        assert_eq!(e.details["known"], json!(["shove", "walkaround", "strict"]));
    }

    /// ryueda 15.C: pair's flags make the ask its `--ops` would, NET set
    /// on both; a list of one is taken (it panicked before), a second refused.
    #[test]
    fn a_pairs_flags_and_its_ops_make_one_ask() {
        let flags = request_of(&[
            "board",
            "pair",
            "main",
            "usb_dp",
            "--from",
            "J8/1,J9/1",
            "--to",
            "J6",
            "--layer",
            "bottom",
            "--through",
            "2.9,10.8",
            "--via",
            "45.15,10.6",
            "--to-layer",
            "top",
            "--mode",
            "strict",
            "--id",
            "up",
        ])
        .unwrap();
        let ops = request_of(&[
            "board", "pair", "main", "usb_dp", "--ops",
            r#"[{"from": "J8/1,J9/1", "to": "J6", "layer": "bottom", "mode": "strict", "id": "up", "steps": [{"through": ["2.9", "10.8"]}, {"via": ["45.15", "10.6"], "to_layer": "top"}]}]"#,
        ])
        .unwrap();
        assert_eq!(flags, ops);
        let Request::BoardPair { ask, .. } = &ops else {
            panic!("{ops:?}")
        };
        assert_eq!(ask.0.net.as_deref(), Some("usb_dp"));
        let e = request_of(&[
            "board",
            "pair",
            "main",
            "usb_dp",
            "--ops",
            r#"[{"from": "J8"}, {"from": "J9"}]"#,
        ])
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
    }

    /// `board lanes`' flags and `--ops` make one request (ryueda 24.B);
    /// a --from for only some of the nets is a usage error.
    #[test]
    fn lanes_flags_and_ops_make_one_request() {
        let flags = request_of(&[
            "board",
            "lanes",
            "main",
            "--net",
            "sda",
            "--net",
            "scl",
            "--through",
            "1,2",
            "--through",
            "9,2",
            "--from",
            "U1/5",
            "--from",
            "3,4",
            "--to",
            "J1/3",
            "--to",
            "via/v1",
            "--order",
            "given",
            "--pitch",
            "0.4",
            "--layer",
            "bottom",
            "--mode",
            "strict",
            "--search-layers",
            "top, in2",
            "--id",
            "b",
        ])
        .unwrap();
        let ops = request_of(&[
            "board", "lanes", "main", "--ops",
            r#"[{"nets": [{"net": "sda", "from": "U1/5", "to": "J1/3"}, {"net": "scl", "from": ["3", "4"], "to": "via/v1"}], "through": [["1", "2"], ["9", "2"]], "order": "given", "pitch": "0.4", "layer": "bottom", "mode": "strict", "search_layers": ["top", "in2"], "id": "b"}]"#,
        ])
        .unwrap();
        assert_eq!(flags, ops);
        let e = request_of(&[
            "board",
            "lanes",
            "main",
            "--net",
            "sda",
            "--net",
            "scl",
            "--through",
            "1,2",
            "--through",
            "9,2",
            "--from",
            "U1/5",
        ])
        .unwrap_err();
        assert_eq!(e.details["flag"], "--from");
    }

    /// The request a command line makes, parsed on the CLI's own stack.
    fn request_of(args: &[&str]) -> Result<Request> {
        let args: Vec<String> = std::iter::once("ryueda")
            .chain(args.iter().copied())
            .map(str::to_owned)
            .collect();
        std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(move || {
                let cli = parse_cli(&args).expect("the command line parses");
                request(&cli.command, std::path::Path::new(".")).map(|r| r.expect("a request"))
            })
            .unwrap()
            .join()
            .unwrap()
    }

    /// ryueda 15.C: `track edit`'s flags and its `--ops` make one request,
    /// and `--ops` takes one ask.
    #[test]
    fn a_track_edits_flags_and_its_ops_make_one_request() {
        let flags = request_of(&[
            "board", "track", "edit", "main", "t1", "--net", "sda", "--width", "0.3", "--path",
            "R1/1", "3,4",
        ])
        .unwrap();
        let ops = request_of(&[
            "board",
            "track",
            "edit",
            "main",
            "t1",
            "--ops",
            r#"[{"net": "sda", "width": "0.3", "path": ["R1/1", ["3", "4"]]}]"#,
        ])
        .unwrap();
        assert_eq!(flags, ops);
        let e = request_of(&[
            "board",
            "track",
            "edit",
            "main",
            "t1",
            "--ops",
            r#"[{"width": "0.3"}, {"width": "0.4"}]"#,
        ])
        .unwrap_err();
        assert_eq!(e.details["pointer"], "/ops/1");
        assert!(e.message.contains("ryueda batch"), "{}", e.message);
    }

    /// ryueda 15.C (design 1366; #1196): every flag the help marks JSON
    /// (its value name holds `JSON`) has a registry entry whose example
    /// reads as its type, and its help names `@FILE`, `-` (stdin) and the
    /// example; every registry entry is a JSON flag of its command.
    #[test]
    fn every_json_flag_has_a_schema_and_a_valid_example() {
        fn walk(
            c: &clap::Command,
            path: &str,
            bad: &mut Vec<String>,
            seen: &mut Vec<(String, String)>,
        ) {
            for a in c.get_arguments() {
                // A switch named `json` (`query --json`) has clap's value
                // name `JSON` but takes no value.
                let json = a.get_action().takes_values()
                    && a.get_value_names()
                        .is_some_and(|v| v.iter().any(|n| n.contains("JSON")));
                if !json {
                    continue;
                }
                let long = a.get_long().unwrap_or(a.get_id().as_str()).to_owned();
                seen.push((path.to_owned(), long.clone()));
                let Some(f) = ryueda::schema::flag(path, &long) else {
                    bad.push(format!("{path} --{long}: no schema::FLAGS entry"));
                    continue;
                };
                if let Err(e) = (f.check)((f.example)()) {
                    bad.push(format!(
                        "{path} --{long}: its example doesn't read: {}",
                        e.message
                    ));
                }
                let help = a
                    .get_long_help()
                    .or(a.get_help())
                    .map(ToString::to_string)
                    .unwrap_or_default();
                if !(help.contains("@FILE") && help.contains("stdin") && help.contains("Example: "))
                {
                    bad.push(format!(
                        "{path} --{long}: its help doesn't name @FILE, - (stdin) and the example"
                    ));
                }
            }
            for s in c.get_subcommands() {
                let p = if path.is_empty() {
                    s.get_name().to_owned()
                } else {
                    format!("{path} {}", s.get_name())
                };
                walk(s, &p, bad, seen);
            }
        }
        let (mut bad, seen) = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let (mut bad, mut seen) = (Vec::new(), Vec::new());
                walk(&command(), "", &mut bad, &mut seen);
                (bad, seen)
            })
            .unwrap()
            .join()
            .unwrap();
        for f in ryueda::schema::FLAGS {
            if !seen.iter().any(|(c, l)| c == f.command && l == f.long) {
                bad.push(format!(
                    "{} --{}: in schema::FLAGS but no such JSON flag",
                    f.command, f.long
                ));
            }
        }
        assert!(seen.len() >= 30, "only {} JSON flags found", seen.len());
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// ryueda 15.F (owner's ruling, question 1999): the top-level help
    /// names `ryueda docs`, `ryueda skills install` and `ryueda errors`;
    /// every other command's help ends with a Guide line naming a topic
    /// that exists.
    #[test]
    fn every_command_names_its_guide() {
        fn walk(c: &clap::Command, path: &str, bad: &mut Vec<String>) {
            for s in c.get_subcommands().filter(|s| s.get_name() != "help") {
                let here = format!("{path} {}", s.get_name());
                let help = s
                    .get_after_long_help()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let last = help.lines().last().unwrap_or_default();
                let topic = last
                    .strip_prefix("Guide: `ryueda docs ")
                    .and_then(|t| t.split('`').next());
                let found = topic.is_some_and(|t| {
                    ryu_doc::skills::topic(&ryueda::skills::shipped(), t)
                        .ok()
                        .flatten()
                        .is_some()
                });
                if !found {
                    bad.push(format!("{here}: {last:?}"));
                }
                walk(s, &here, bad);
            }
        }
        let bad = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let root = command();
                let top = root
                    .get_after_long_help()
                    .map(ToString::to_string)
                    .unwrap_or_default();
                let mut bad = Vec::new();
                for want in ["ryueda docs", "ryueda skills install", "ryueda errors"] {
                    if !top.contains(want) {
                        bad.push(format!("ryueda: {want} missing"));
                    }
                }
                walk(&root, "ryueda", &mut bad);
                bad
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(bad.is_empty(), "{bad:#?}");
    }

    /// A usage error's hint names the command's guide.
    #[test]
    fn a_usage_errors_hint_names_the_guide() {
        let argv = |s: &str| s.split(' ').map(str::to_owned).collect::<Vec<_>>();
        assert_eq!(guide_of(&argv("ryueda board plaec")), "ryueda-board");
        assert_eq!(guide_of(&argv("ryueda -C x connect")), "ryueda-schematic");
        assert_eq!(guide_of(&argv("ryueda --pretty libcomp")), "ryueda-parts");
        assert_eq!(guide_of(&argv("ryueda nonsense")), "ryueda-start");
        assert_eq!(guide_of(&argv("ryueda")), "ryueda-start");
    }

    /// ryueda 15.F: every command line in every skill parses as this
    /// build's CLI takes it, so a renamed command or flag fails here. `sh`
    /// blocks hold only runnable `ryueda` lines; syntax goes in `text`.
    /// ryueda 15.C: a JSON flag's long help ends with its registry example.
    #[test]
    fn a_json_flags_long_help_ends_with_its_example() {
        let help = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let mut c = command();
                let sub = c
                    .find_subcommand_mut("symbol")
                    .unwrap()
                    .find_subcommand_mut("edit")
                    .unwrap();
                sub.get_arguments()
                    .find(|a| a.get_long() == Some("ops"))
                    .and_then(|a| a.get_long_help().map(ToString::to_string))
                    .unwrap_or_default()
            })
            .unwrap()
            .join()
            .unwrap();
        let f = ryueda::schema::flag("symbol edit", "ops").unwrap();
        let want = format!("Example: --ops '{}'", (f.example)());
        assert!(help.ends_with(&want), "{help}");
    }

    /// ryueda 15.D (#1551): every `board …` command parses with its
    /// board left out, its other required arguments given, and sends no
    /// board (the server's fill gives it the only one).
    #[test]
    fn every_board_command_parses_without_its_board() {
        fn leaves(
            c: &clap::Command,
            path: Vec<String>,
            out: &mut Vec<(Vec<String>, clap::Command)>,
        ) {
            if c.get_subcommands().next().is_none() {
                out.push((path, c.clone()));
                return;
            }
            for s in c.get_subcommands() {
                let mut p = path.clone();
                p.push(s.get_name().to_owned());
                leaves(s, p, out);
            }
        }
        /// A value `a` takes: its first possible value, else a number
        /// where it reads one, else a word.
        fn value(a: &clap::Arg, n: usize) -> String {
            if let Some(v) = a.get_possible_values().first() {
                return v.get_name().to_owned();
            }
            match a.get_id().as_str() {
                "priority" | "count" | "layers" => "1".into(),
                "set" | "words" if n > 0 => "clearance=0.2mm".into(),
                "file" => "x.json".into(),
                _ => format!("v{n}"),
            }
        }
        let bad = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let mut root = command();
                root.build();
                let board = root.find_subcommand("board").unwrap().clone();
                let mut all = Vec::new();
                leaves(&board, vec!["board".into()], &mut all);
                let mut bad = Vec::new();
                let mut seen = 0;
                for (path, leaf) in &all {
                    if !leaf.get_arguments().any(|a| a.get_id() == "board") {
                        continue;
                    }
                    seen += 1;
                    let mut argv: Vec<String> = std::iter::once("ryueda".to_owned())
                        .chain(path.iter().cloned())
                        .collect();
                    let mut n = 0;
                    for a in leaf.get_arguments() {
                        if a.get_id() == "board" || !a.is_required_set() || a.is_global_set() {
                            continue;
                        }
                        let k = a.get_num_args().map_or(1, |r| r.min_values().max(1));
                        match a.get_long() {
                            Some(l) => {
                                argv.push(format!("--{l}"));
                                argv.push(value(a, n));
                            }
                            None => {
                                for i in 0..k {
                                    argv.push(value(a, n + i));
                                }
                            }
                        }
                        n += k;
                    }
                    // Commands asking one of a group, the group's first.
                    let extra: &[&str] = match path.join(" ").as_str() {
                        "board place" => &["R1", "--at", "1,1"],
                        "board document note add" => &["--text", "x"],
                        "board waive" => &["F1"],
                        "board mcad" => &["--check", "x"],
                        "board lint configure" => &["--normalise-per", "10"],
                        _ => &[],
                    };
                    argv.extend(extra.iter().map(|x| (*x).to_owned()));
                    match parse_cli(&argv) {
                        Err(e) => bad.push(format!(
                            "{}: {}",
                            argv.join(" "),
                            e.render().to_string().lines().next().unwrap_or_default()
                        )),
                        // A command reading a file or JSON it was given as
                        // a word refuses it after parsing: parsed.
                        Ok(cli) => {
                            if let Ok(Some(mut r)) =
                                request(&cli.command, std::path::Path::new("."))
                                && r.board_arg_mut().is_some_and(|b| !b.is_none())
                            {
                                bad.push(format!("{}: sent a board", argv.join(" ")));
                            }
                        }
                    }
                }
                (bad, seen)
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(bad.1 >= 75, "only {} board commands", bad.1);
        assert!(bad.0.is_empty(), "{:#?}", bad.0);
    }

    #[test]
    fn skills_match_the_cli() {
        let bad = std::thread::Builder::new()
            .stack_size(crate::STACK)
            .spawn(|| {
                let mut bad = Vec::new();
                let mut seen = 0;
                let cmd = command();
                for (path, text) in ryueda::skills::shipped().files {
                    for b in ryu_doc::skills::testing::blocks(text)
                        .iter()
                        .filter(|b| b.lang == "sh")
                    {
                        match ryu_doc::skills::testing::commands(&b.body, "ryueda") {
                            Err(e) => bad.push(format!("{path}:{}: {e}", b.line)),
                            Ok(lines) => {
                                for argv in lines {
                                    seen += 1;
                                    // `--help` in a skill is help asked for, not a fault.
                                    if let Err(e) = cmd.clone().try_get_matches_from(&argv)
                                        && e.kind() != clap::error::ErrorKind::DisplayHelp
                                    {
                                        let first = e.render().to_string();
                                        bad.push(format!(
                                            "{path}:{}: {}: {}",
                                            b.line,
                                            argv.join(" "),
                                            first.lines().next().unwrap_or_default()
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                (bad, seen)
            })
            .unwrap()
            .join()
            .unwrap();
        assert!(bad.1 >= 40, "only {} skill command lines", bad.1);
        assert!(bad.0.is_empty(), "{:#?}", bad.0);
    }
}
