//! The window without egui (design 519, The window): the link to the
//! daemon, what was asked and why, the scene and the lists, the person's
//! selection and view, and what others show. `pump` takes events, `tick`
//! sends what is due and reconnects.

use crate::core::board::{Board, Cut, Layers, Side as BoardSide};
use crate::core::changes::{Changes, Show};
use crate::core::compare::{Ask, Blink, Side};
use crate::core::flash::Flash;
use crate::core::history::History;
use crate::core::link::{Daemon, Event, Link, Wake};
use crate::core::lists::{self, Entry, Findings, Instruction, Properties, Subject};
use crate::core::merge::{Batch, Merge, Revisions};
use crate::core::nav::Navigator;
use crate::core::people::{BoardView, People, SheetView};
use crate::core::product::Eda;
use crate::core::scene::{P, Scene};
use ryu_app::canvas::Camera;
use ryu_app::panel::table::Counted;
use ryu_doc::error::{Code, Error, Result};
use ryu_session::rpc::Answer;
use ryueda::proto::{Call, Request};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// How often the selection and the view go to the daemon, at most.
pub const SELECT_EVERY: Duration = Duration::from_millis(150);
pub const RETRY_FIRST: Duration = Duration::from_millis(250);
pub const RETRY_MAX: Duration = Duration::from_secs(5);
/// How many activity entries the tile lists.
pub const ACTIVITY: usize = 100;
/// How often a compare's revision is read again while comparing: a
/// symbolic revision (`HEAD`) moves with no file changing.
pub const COMPARE_EVERY: Duration = Duration::from_secs(5);
/// How many commits the History tab lists.
pub const HISTORY: usize = 50;

pub type Toasts = ryu_app::toast::Toasts<Eda>;

/// A request this build knows, from its method and params.
pub fn req(method: &str, params: Value) -> Request {
    Request::from_rpc(method, Some(params)).expect("a request this build knows")
}

/// A request with its preview (ryueda 15.A): `dry_run` and the rest read
/// from the params' top level, as the daemon reads them.
pub fn call(method: &str, params: Value) -> Call {
    Call::from_rpc(method, Some(params)).expect("a request this build knows")
}

/// A camera as `view.set` takes it.
pub fn to_nm(c: &Camera) -> Value {
    json!({
        "centre_nm": [(c.centre[0] * 1e6).round() as i64, (c.centre[1] * 1e6).round() as i64],
        "zoom_nm_per_pt": ((1e6 / c.zoom).round() as i64).max(1),
    })
}

pub fn from_nm((centre, zoom): ([i64; 2], i64)) -> Camera {
    Camera {
        centre: [centre[0] as f64 / 1e6, centre[1] as f64 / 1e6],
        zoom: 1e6 / zoom.max(1) as f64,
    }
}

/// Sends the last value at most every [`SELECT_EVERY`].
#[derive(Debug, Default)]
pub struct Throttle {
    due: bool,
    sent: Option<Instant>,
}

impl Throttle {
    pub fn due(&mut self) {
        self.due = true;
    }
    /// Whether to send now; if so, it counts as sent.
    pub fn ready(&mut self, now: Instant) -> bool {
        let ok = self.due
            && self
                .sent
                .is_none_or(|t| now.saturating_duration_since(t) >= SELECT_EVERY);
        if ok {
            self.due = false;
            self.sent = Some(now);
        }
        ok
    }
    /// How long until a due value may go.
    pub fn wait(&self, now: Instant) -> Option<Duration> {
        let t = self.sent.filter(|_| self.due)?;
        Some(SELECT_EVERY.saturating_sub(now.saturating_duration_since(t))).filter(|d| !d.is_zero())
    }
    pub fn reset(&mut self) {
        self.sent = None;
    }
}

/// How many `view.set`s a window remembers: the session's echoes of
/// them can arrive after the window has sent newer ones.
const SENT_VIEWS: usize = 8;

/// The views a window sent with `view.set`, newest last, and whether it
/// adopts its participant's view as a `participant.changed` brings it.
#[derive(Debug, Default)]
pub struct Sent {
    views: Vec<SheetView>,
}

impl Sent {
    /// The window sent `v` with `view.set`.
    pub fn set(&mut self, v: SheetView) {
        self.views.retain(|s| *s != v);
        self.views.push(v);
        if self.views.len() > SENT_VIEWS {
            self.views.remove(0);
        }
    }

    /// Whether the window adopts its participant's view, `before` and
    /// `now` this notification: when the notification moved it, it shows
    /// a sheet, and it is the window's own Go to (whose answer says where
    /// it landed too, [`Window::landed`]) or (with `follow_shows`)
    /// another's show. A view marked the window's own that is one of its
    /// recent `view.set`s is an echo, never adopted, even one come back
    /// after a newer send went: adopting it would move the window back
    /// and take the session's selection, which may not yet hold the
    /// window's latest pick. A notification that leaves the view as it
    /// was (a selection, someone else) adopts nothing, so a view once
    /// adopted isn't adopted again; a later show to the same place is,
    /// since the view moved away between.
    pub fn adopts(
        &self,
        before: Option<&SheetView>,
        now: &SheetView,
        me: &str,
        follow_shows: bool,
    ) -> bool {
        let shows = now.board.is_some() || (now.block.is_some() && now.sheet.is_some());
        if !shows || before == Some(now) {
            return false;
        }
        if now.shown_by.as_deref() == Some(me) {
            let here = Place::of(now);
            return !self.views.iter().any(|s| Place::of(s) == here);
        }
        follow_shows
    }
}

/// Where a view looks, as [`Sent::adopts`] compares an echo with what
/// the window sent: a sheet, or a board (whose sheet the session keeps
/// but doesn't show).
#[derive(Debug, PartialEq)]
enum Place<'a> {
    Sheet {
        block: &'a Option<String>,
        sheet: &'a Option<String>,
        layer: &'a Option<String>,
        camera: Option<([i64; 2], i64)>,
    },
    Board {
        id: &'a str,
        side: BoardSide,
        camera: Option<([i64; 2], i64)>,
    },
}

impl Place<'_> {
    fn of(v: &SheetView) -> Place<'_> {
        match &v.board {
            Some(b) => Place::Board {
                id: &b.id,
                side: b.side,
                camera: b.camera,
            },
            None => Place::Sheet {
                block: &v.block,
                sheet: &v.sheet,
                layer: &v.layer,
                camera: v.camera,
            },
        }
    }
}

fn result(a: Result<Answer>) -> Result<Value> {
    a.and_then(Answer::into_json).map(|a| a.result)
}

/// Which `diff` a Changes read is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangesPart {
    Layout,
    Netlist,
    /// Each board's objects (plan 14.B).
    Boards,
}

/// Why a request was sent: what to do with its answer.
#[derive(Clone, Debug)]
enum Why {
    /// Find's `query`, for the text asked (ryueda 19.C).
    Find(String),
    /// Find's Enter: `selection.set {query}`.
    FindSelect,
    /// One write of a selection action's chain.
    Act,
    Scene,
    OtherSheet,
    Designs,
    Netlist(String),
    Libcomps,
    Block,
    Rules,
    Erc,
    Check,
    Instructions(String),
    Activity,
    Component(String),
    Libcomp(String),
    Net(String),
    PropsInstructions(String),
    /// A write (undo, redo): its failure toasts.
    Write(&'static str),
    /// The window's own Go to (`view.show`) of a reference: its failure
    /// toasts; its answer selects the reference, the view moved or not.
    GoTo(String),
    People,
    /// `compare.get` while comparing: its commit against the drawn one.
    CompareGet,
    /// `history.log`, for the History tab.
    History,
    /// `diff --layout`, `--netlist` or `--boards` from the compared
    /// revision.
    Changes {
        rev: String,
        part: ChangesPart,
    },
    /// `merge.status`, aside.
    MergeStatus,
    /// `project.info`: the revisions a resolve is guarded by.
    ProjectInfo,
    /// `merge.resolve` from the panel, with the conflicts it named.
    Resolve(Vec<String>),
    /// `board.list`, for the navigator.
    Boards,
    /// `board.scene` of the board with this ID.
    Board(String),
    /// `board.model3d` of the board with this ID (ryueda 19.F).
    Model3d(String),
    /// `board.model_mesh` of this mesh key: its bytes.
    ModelMesh(String),
    /// `board.show` for Properties of this board owner.
    BoardShow(String),
    /// `board.measure` for Properties of the second owner, from the first.
    BoardMeasure {
        of: String,
        from: String,
    },
    /// `comment.list`, for the Comments tile and the pins (ryueda 19.A).
    Comments,
    /// `lint.rule.list`, for the Lint rules tile (ryueda 18.D).
    LintRules,
    /// A comment's write: its failure toasts; posted, the draft goes.
    Comment(&'static str),
    /// The Rules tile's reads (ryueda 19.D).
    BoardRules,
    RuleKinds,
    Classes,
    /// A dry run of the Rules tile's edits, for the edits it was asked with.
    RulesPreview(BTreeMap<String, String>),
    /// A rule, class, ERC or lint write: its failure toasts under the title.
    RulesWrite(&'static str),
    /// `board.rules.explain` for the Rules tile's Why?.
    Explain,
    /// `preset.show` of the board's preset, for the Rules tile.
    PresetShow,
    /// A dry run of `lint.configure` from the Rules tile.
    LintPreview,
    /// The Stackup tile's reads and writes (ryueda 19.D).
    /// `board.stackup`: the board's own, or what is `proposed` as edited.
    Stackup {
        proposed: bool,
    },
    StackupApply,
    PresetPreview,
    PresetApply,
    Presets,
    /// `board.document.list` of this board (ryueda 20.F).
    DocList(String),
    /// `board.document.show --items` of this board's document.
    DocShow(String, String),
    /// `board.document.lint` of this board's document.
    DocLint(String, String),
    /// A document's write from the Documents tile: its failure toasts
    /// under the title, and the document is read again.
    DocEdit(&'static str),
    /// `board.document.export` to this file: its bytes are written there.
    DocExport(String),
    /// The Library tile's reads (ryueda 19.E): `lib.list`, a library's
    /// list of one kind, a search with its params, and the chosen
    /// object's page and previews, by reference.
    LibList,
    LibRows(String, crate::core::library::Kind),
    LibSearch(Value),
    LibShow(String),
    LibSymbol(String),
    LibFootprint(String),
    /// `release.list --part` of this project's own component.
    LibRelease(String),
    /// `layout.place` of a drag's drop (ryueda 25.D).
    Drop,
    Quiet,
}

struct Retry {
    at: Instant,
    delay: Duration,
    trying: Option<Receiver<Result<Link>>>,
}

/// How a box or a query changes the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Replace,
    Add,
    Remove,
}

/// What the window shows: a block's sheet, as one of its layers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub design: Option<String>,
    pub block: Option<String>,
    pub sheet: Option<String>,
    pub layer: Option<String>,
}

pub struct Window {
    pub root: PathBuf,
    name: String,
    daemon: Daemon,
    wake: Wake,
    link: Link,
    pub lost: bool,
    pub lost_why: Option<Error>,
    retry: Option<Retry>,
    pending: BTreeMap<u64, Why>,
    pub people: People,
    pub toasts: Toasts,
    pub nav: Navigator,
    pub shown: Shown,
    pub scene: Option<Scene>,
    /// Why the shown scene couldn't be drawn again: the window greys it.
    pub scene_error: Option<Error>,
    pub dark: bool,
    /// In millimetres; `None` fits the sheet at the next frame.
    pub camera: Option<Camera>,
    /// The block and sheet to fit when they arrive (any of the block's
    /// when none is named): until then the canvas draws the last sheet, and
    /// its camera is that one's.
    refit: Option<(String, Option<String>)>,
    /// A box to frame at the next frame (a show, a finding's Show).
    pub frame: Option<[P; 2]>,
    /// A reference to frame once the scene now asked for arrives (a
    /// link followed to another sheet).
    pub frame_ref: Option<String>,
    pub selection: Vec<String>,
    pub hover: Option<String>,
    /// Parts being dragged, or dropped and not drawn again yet (ryueda
    /// 25.D).
    pub drag: Option<crate::core::drag::Held>,
    select: Throttle,
    view: Throttle,
    /// The views this window sent with `view.set`.
    sent: Sent,
    pub following: Option<String>,
    pub follow_shows: bool,
    /// The person's looks for the board's layers (`ui.board_layers`,
    /// ryueda 19.B).
    pub board_looks: crate::core::board::Looks,
    /// What a click, hover or box picks, per canvas (`ui.select_filter`,
    /// ryueda 19.C).
    pub filter: crate::core::filter::Filter,
    /// Find (Mod+F, ryueda 19.C).
    pub find: crate::core::find::Find,
    /// The person's recent queries, newest first (`ui.recent_queries`).
    pub recent_queries: Vec<String>,
    /// The writes acting on the selection, sent one at a time, and the
    /// action's title.
    pub chain: Option<(crate::core::act::Chain, &'static str)>,
    /// A value Set width or Set net class asks for.
    pub asking: Option<crate::core::act::Asking>,
    pub flash: Flash,
    pub flash_on: bool,
    /// Frames, notes, intent, pin numbers: `ryusch::paint::Layer::ALL`'s
    /// order.
    pub layers: [bool; 4],
    pub findings: Counted<Findings>,
    pub instructions: Counted<Vec<Instruction>>,
    pub activity: Counted<Vec<Entry>>,
    pub props: Counted<Option<Properties>>,
    /// The last `check`'s state: `None` never run, `Some(false)` running.
    pub checked: Option<bool>,
    /// The participant's compare and the side drawn (design 688).
    pub blink: Blink,
    /// When `compare.get` was last asked while comparing.
    compare_polled: Option<Instant>,
    /// A ghost or a revision's pick shown in Properties, never selected.
    pub described: Option<String>,
    /// The Changes tab: the compare's changes, while comparing.
    pub changes: Counted<Option<Changes>>,
    changes_asked: bool,
    changes_again: bool,
    /// The History tab: `history.log`'s commits, or its refusal.
    pub history: Counted<Option<History>>,
    /// The merge in progress, if any (design 688, Conflict panel).
    pub merge: Counted<Option<Merge>>,
    /// The revisions `--expect` names, from `project.info`.
    pub revisions: Revisions,
    /// A resolve was answered and the `project.info` after it isn't yet:
    /// `revisions` are the ones before it, so no resolve is sent.
    pub revisions_due: bool,
    /// A resolve asked for while `revisions_due`: sent once they come.
    held: Option<Batch>,
    /// The project doesn't open: `ryueda.json` holds a merge's record.
    pub unloaded: bool,
    /// When `merge.status` was last asked while unloaded.
    merge_polled: Option<Instant>,
    /// A side of the merge shown read only (Show ours, Show theirs).
    pub peek: Option<crate::core::merge::Peek>,
    /// References to frame once the scene now asked for arrives (a
    /// conflict's Show).
    frame_refs: Vec<String>,
    /// The board the Board tile shows (design 1035), if one was opened.
    pub board: Option<BoardShown>,
    /// A board was opened: the app opens the Board tile
    /// ([`Window::take_open_board`]).
    open_board: bool,
    /// A sheet was shown: the Sheet tile comes to the front
    /// ([`Window::take_open_sheet`]).
    open_sheet: bool,
    /// The Board tile is the centre's active tab: the view sent is the
    /// board's ([`Window::board_active`]).
    board_active: bool,
    /// Comments, requests and assumptions (ryueda 19.A).
    pub comments: crate::core::comments::Comments,
    /// A comment was chosen or made: the app opens the Comments tile
    /// ([`Window::take_open_comments`]).
    open_comments: bool,
    /// The Rules tile's model (ryueda 19.D).
    pub rules: crate::core::rules::Rules,
    /// The Rules tile was asked for: the app opens it
    /// ([`Window::take_open_rules`]).
    open_rules: bool,
    /// The Lint rules tile was asked for ([`Window::take_open_lint_rules`]).
    open_lint_rules: bool,
    /// When the Rules tile's edits are dry-run: 300 ms after the last.
    rules_due: Option<Instant>,
    /// When the Lint page's weights are dry-run, and with what.
    lint_due: Option<(Instant, Value)>,
    /// The Stackup tile's model (ryueda 19.D).
    pub stackup: crate::core::stackup::Stackup,
    /// The 3D tile's board and meshes (ryueda 19.F).
    pub view3d: crate::core::view3d::View3d,
    /// The Stackup tile was asked for ([`Window::take_open_stackup`]).
    open_stackup: bool,
    /// When the Stackup tile's proposal is asked: 300 ms after the last
    /// edit.
    stackup_due: Option<Instant>,
    /// `preset.list`'s names, for Change preset.
    pub presets: Vec<String>,
    /// The project's default unit (`project.info`), what a length typed
    /// without one is read in.
    pub unit: ryueda::units::Unit,
    /// The Documents tile's board, document, sheet and forms (ryueda
    /// 20.F).
    pub documents: crate::core::documents::Documents,
    /// Documents were opened: the app opens the Documents tile
    /// ([`Window::take_open_documents`]).
    open_documents: bool,
    /// The Library tile's libraries, filter and page (ryueda 19.E).
    pub library: crate::core::library::Library,
    /// The Library tile was asked for ([`Window::take_open_library`]).
    open_library: bool,
    /// The Lint rules tile's rows (ryueda 18.D): `lint.rule.list`.
    pub lint_rules: crate::core::lintrules::LintRules,
    /// What a headless test's detached link was sent.
    #[cfg(test)]
    test: Option<tests::Line>,
}

/// The board the Board tile shows: its scene as last answered, the fans
/// drawn from it, why it couldn't be drawn again, and the tile's view.
#[derive(Debug, Default)]
pub struct BoardShown {
    pub id: String,
    pub scene: Option<Board>,
    /// Cut from `scene` on every answer, from the last cut.
    pub cut: Option<Cut>,
    /// Why the last answer couldn't be drawn: the tile greys the last
    /// scene and says so.
    pub error: Option<Error>,
    /// In board millimetres, y up; `None` fits the board at the next
    /// frame.
    pub camera: Option<Camera>,
    pub side: BoardSide,
    /// The layers drawn (a preset, less those hidden).
    pub layers: Layers,
    /// Edges and pour outlines cut for the frame, kept while their
    /// layer's fans are (ryueda 19.B).
    pub strokes: crate::core::board::Strokes,
    /// Whether the pointer was over the board at the last frame: `B`
    /// there flips the board's side even while comparing a sheet.
    pub hovered: bool,
    /// A box (nm) to frame at the next frame: a finding's Show.
    pub frame: Option<[i64; 4]>,
    /// A change came while a scene was in flight: asked again when it
    /// arrives.
    due: bool,
    /// The board revision a change note asked the scene for, until its
    /// answer: the same write's other note (`board.checked` and
    /// `project.changed` both say it) asks nothing more.
    noted: Option<String>,
    /// Whether the scene in flight was asked since a token or by the
    /// hashes held: if its answer can't be read, it is asked whole.
    partial: bool,
    /// The params of the last `board.scene` sent (the window tests read
    /// whether a redraw asked `since`).
    pub asked: Option<Value>,
    /// The compare and revision (`compare`, `rev`) the held scene was
    /// asked with (plan 14.B): an ask in another mode is whole, since a
    /// revision's owners aren't the working ones.
    held_mode: Option<Value>,
    /// The mode of the scene in flight.
    asking_mode: Option<Value>,
    /// A reference to frame when the next scene draws it, as an owner or
    /// a compare's ghost: a removed object's Show (plan 14.B).
    pub frame_ref: Option<String>,
    /// References to frame together when the next scene draws them: a
    /// board merge item's Show (plan 14.C).
    pub frame_refs: Vec<String>,
}

impl Window {
    /// Connects to the daemon of the project at `root` as the human
    /// `name`, and asks for everything the window shows.
    pub fn open(
        root: &Path,
        daemon: &Daemon,
        name: &str,
        wake: Wake,
        dark: bool,
    ) -> Result<Window> {
        let link = Link::open(root, daemon, name, wake.clone())?;
        let mut w = Window::with_link(root, daemon, name, wake, dark, link);
        w.ask_all();
        Ok(w)
    }

    /// The window over `link`, before it asks anything.
    fn with_link(
        root: &Path,
        daemon: &Daemon,
        name: &str,
        wake: Wake,
        dark: bool,
        link: Link,
    ) -> Window {
        let mut people = People::default();
        people.reset(&link.session["participants"]);
        Window {
            root: root.to_owned(),
            name: name.to_owned(),
            daemon: daemon.clone(),
            wake,
            link,
            lost: false,
            lost_why: None,
            retry: None,
            pending: BTreeMap::new(),
            people,
            toasts: Toasts::with(ryu_app::toast::Notify::parse(&crate::core::prefs::get(
                "ui.notify",
            ))),
            nav: Navigator::default(),
            shown: Shown::default(),
            scene: None,
            scene_error: None,
            dark,
            camera: None,
            refit: None,
            frame: None,
            frame_ref: None,
            selection: Vec::new(),
            hover: None,
            drag: None,
            select: Throttle::default(),
            view: Throttle::default(),
            sent: Sent::default(),
            following: None,
            follow_shows: crate::core::prefs::flag("ui.follow_shows"),
            board_looks: crate::core::board::Looks::from_json(&crate::core::prefs::get(
                "ui.board_layers",
            )),
            filter: crate::core::filter::Filter::from_json(&crate::core::prefs::get(
                "ui.select_filter",
            )),
            find: crate::core::find::Find::default(),
            recent_queries: crate::core::prefs::get("ui.recent_queries")
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|q| q.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default(),
            chain: None,
            asking: None,
            flash: Flash::default(),
            flash_on: crate::core::prefs::flag("ui.flash_changes"),
            layers: [true; 4],
            findings: Counted::default(),
            instructions: Counted::default(),
            activity: Counted::default(),
            props: Counted::default(),
            checked: None,
            blink: Blink::default(),
            compare_polled: None,
            described: None,
            changes: Counted::default(),
            changes_asked: false,
            changes_again: false,
            history: Counted::default(),
            merge: Counted::default(),
            revisions: Revisions::default(),
            revisions_due: false,
            held: None,
            unloaded: false,
            merge_polled: None,
            peek: None,
            frame_refs: Vec::new(),
            board: None,
            open_board: false,
            open_sheet: false,
            board_active: false,
            comments: Default::default(),
            open_comments: false,
            rules: Default::default(),
            open_rules: false,
            open_lint_rules: false,
            rules_due: None,
            lint_due: None,
            stackup: Default::default(),
            view3d: Default::default(),
            open_stackup: false,
            stackup_due: None,
            presets: Vec::new(),
            unit: ryueda::units::Unit::Mm,
            documents: Default::default(),
            open_documents: false,
            library: Default::default(),
            open_library: false,
            lint_rules: Default::default(),
            #[cfg(test)]
            test: None,
        }
    }

    /// The writes this window has sent.
    pub fn writes(&self) -> ryu_app::link::Writes {
        self.link.writes()
    }

    pub fn me(&self) -> &str {
        &self.link.participant
    }

    fn send(&mut self, r: Request, why: Why) -> u64 {
        let t = self.link.send(Call::from(r));
        self.pending.insert(t, why);
        t
    }

    /// Sends a request with its preview (a dry run).
    fn send_call(&mut self, c: Call, why: Why) -> u64 {
        let t = self.link.send(c);
        self.pending.insert(t, why);
        t
    }

    fn send_aside(&mut self, r: Request, why: Why) {
        let t = self.link.send_aside(Call::from(r), Default::default());
        self.pending.insert(t, why);
    }

    fn ask_all(&mut self) {
        self.ask_scene();
        self.send(req("design.list", json!({})), Why::Designs);
        self.send(req("board.list", json!({})), Why::Boards);
        self.ask_board();
        self.send(req("libcomp.list", json!({})), Why::Libcomps);
        self.send(req("lint.get", json!({})), Why::Rules);
        self.send(req("erc", json!({})), Why::Erc);
        self.send(
            req("activity.log", json!({"limit": ACTIVITY})),
            Why::Activity,
        );
        self.ask_history();
        self.ask_merge();
        self.send(req("project.info", json!({})), Why::ProjectInfo);
        self.ask_comments();
        self.ask_lint_rules();
        self.ask_model3d();
    }

    /// Reads the rules by layer again (ryueda 18.D).
    fn ask_lint_rules(&mut self) {
        self.send(req("lint.rule.list", json!({})), Why::LintRules);
    }

    /// Makes a Lint rules row's write: a person's own rule in their
    /// preferences on this machine (as `ryueda lint rule edit me:…`
    /// does), never through the daemon; anything else as a request,
    /// whose `project.changed` asks the rows again.
    pub fn lint_rule_write(&mut self, ask: crate::core::lintrules::Ask) {
        let full = ask.params["full"].as_str().unwrap_or_default().to_owned();
        if ask.method == "lint.rule.edit" && full.starts_with("me:") {
            if let Err(e) = ryueda::rulecmd::personal_edit(&full, &ask.params["set"]) {
                self.toasts.error("Lint rules", &e, 0, Instant::now());
            }
            self.ask_lint_rules();
            self.ask_scene();
            return;
        }
        self.send(req(ask.method, ask.params), Why::Write("Lint rules"));
    }

    /// Reads the comments again (ryueda 19.A).
    fn ask_comments(&mut self) {
        self.send(req("comment.list", json!({})), Why::Comments);
    }

    /// The daemon's build: the status line's and About's (ryueda 19.B).
    pub fn daemon_version(&self) -> &ryueda::proto::VersionInfo {
        &self.daemon.version
    }

    /// The window's person's participant name, as comments name their
    /// authors.
    pub fn my_name(&self) -> String {
        self.people
            .get(self.me())
            .map_or_else(|| self.name.clone(), |p| p.name.clone())
    }

    /// The view a comment is made from: the board's when the Board tile
    /// is active, else the sheet's.
    fn comment_view(&self) -> Value {
        let v = self.view_now();
        match &v.board {
            Some(b) => json!({"board": {"id": b.id, "side": b.side.name()}}),
            None => json!({"design": v.design, "block": v.block, "sheet": v.sheet}),
        }
    }

    /// Starts a comment of `kind` pinned to the selection (none: the
    /// draft waits for an area or pins).
    pub fn comment_on_selection(&mut self, kind: crate::core::comments::Type) {
        let refs = self.selection.clone();
        self.comment_on(kind, &refs);
    }

    /// Starts a comment of `kind` pinned to `refs` in the Comments tile
    /// (the Library tile's Request…, ryueda 19.E).
    pub fn comment_on(&mut self, kind: crate::core::comments::Type, refs: &[String]) {
        self.comments.draft = Some(crate::core::comments::Draft::on(kind, refs));
        self.comments.typing = true;
        self.open_comments = true;
    }

    /// Starts a comment whose pin is the next area dragged out on the
    /// sheet or the board.
    pub fn comment_on_area(&mut self) {
        let mut d = self.comments.draft.take().unwrap_or_default();
        d.arming = true;
        self.comments.draft = Some(d);
        self.open_comments = true;
    }

    /// Sends the draft as `comment.add`; a draft that lacks something
    /// says so as a toast and stays.
    pub fn post_comment(&mut self) {
        let Some(d) = self.comments.draft.clone() else {
            return;
        };
        match d.params(Some(self.comment_view())) {
            Ok(p) => {
                self.send(req("comment.add", p), Why::Comment("Comment"));
            }
            Err(why) => self
                .toasts
                .note(&format!("Comment: {why}"), true, Instant::now()),
        }
    }

    /// One of a comment's writes (`comment.reply`, `claim`, `resolve`,
    /// `reject`, `reopen`, `delete`, `apply`), its failure toasted under
    /// `title`; the list is read again when its answer comes.
    pub fn comment_write(&mut self, method: &str, params: Value, title: &'static str) {
        self.send(req(method, params), Why::Comment(title));
    }

    /// Chooses comment `id` and shows its first pin: a reference is
    /// selected and shown, an area framed on its board or sheet.
    pub fn show_comment(&mut self, id: &str) {
        self.comments.chosen = Some(id.to_owned());
        self.open_comments = true;
        let Some(c) = self.comments.get(id).cloned() else {
            return;
        };
        let refs = c.refs();
        if let Some(first) = refs.first() {
            self.go_to(first);
            self.selection = refs.clone();
            return;
        }
        let Some(p) = c.pins.iter().find(|p| p.stands) else {
            return;
        };
        let Some([[x0, y0], [x1, y1]]) = p.bbox else {
            return;
        };
        if let Some(b) = &p.board {
            self.show_board(b);
            if let Some(shown) = self.board.as_mut() {
                shown.frame = Some([x0, y0, x1, y1]);
            }
        } else if let (Some(block), Some(sheet)) = (&p.block, &p.sheet) {
            self.show(
                Some(block.clone()),
                Some(sheet.clone()),
                self.shown.layer.clone(),
            );
            let mm = |v: i64| v as f64 / 1e6;
            self.frame = Some([[mm(x0), mm(y0)], [mm(x1), mm(y1)]]);
        }
    }

    /// Asks the app to open the Comments tile (the View menu's Comments).
    pub fn open_comments(&mut self) {
        self.open_comments = true;
    }

    /// Whether a comment was chosen or made since the last call: the app
    /// opens the Comments tile.
    pub fn take_open_comments(&mut self) -> bool {
        std::mem::take(&mut self.open_comments)
    }

    /// Opens the Rules tile and reads what it shows (ryueda 19.D): the
    /// board's rules (the shown board's, else the first), the kinds and
    /// the classes with their members.
    pub fn open_rules(&mut self) {
        self.open_rules = true;
        self.read_rules();
    }

    fn read_rules(&mut self) {
        self.send(req("board.rules.kinds", json!({})), Why::RuleKinds);
        self.ask_rules();
    }

    /// The tile `id` is on screen: one a saved layout opened, which nobody
    /// chose from the View menu, reads what it shows as choosing it does.
    /// Nothing is asked twice: not while an answer is awaited, nor after
    /// a refusal, which the tile shows.
    pub fn tile_shown(&mut self, id: &str) {
        let waits = |w: &Window, f: fn(&Why) -> bool| w.pending.values().any(f);
        let board = self.board.is_some() || !self.nav.boards.is_empty();
        match id {
            "rules"
                if board
                    && self.rules.show.is_none()
                    && self.rules.error.is_none()
                    && !waits(self, |w| matches!(w, Why::BoardRules)) =>
            {
                self.read_rules();
            }
            "stackup"
                if board
                    && self.stackup.answer.is_none()
                    && self.stackup.error.is_none()
                    && !waits(self, |w| matches!(w, Why::Stackup { .. })) =>
            {
                self.read_stackup();
            }
            "library"
                if !self.library.read
                    && self.library.error.is_none()
                    && !waits(self, |w| matches!(w, Why::LibList)) =>
            {
                self.send(req("lib.list", json!({})), Why::LibList);
            }
            _ => {}
        }
    }

    /// Opens the Rules tile at the rule that judged `f` (ryueda 19.D):
    /// 16.A's `details.rule` is `{id?, kind, source}` or a source string
    /// (`rule:u1`, `class:power`, `board`, `preset:jlc-4l`).
    pub fn show_rule_of(&mut self, f: &crate::core::board::Finding) {
        use crate::core::rules::Node;
        let Some(r) = &f.rule else { return };
        // A lint rule's (ryueda 16.I), a mandatory one's too.
        if matches!(f.code.as_str(), "lint_rule" | "lint_mandatory") {
            self.open_lint_rules = true;
            return;
        }
        let source = r["source"].as_str().or(r.as_str()).unwrap_or_default();
        let node = match (r["id"].as_str(), source.split_once(':')) {
            (Some(id), _) => Node::Scoped(id.to_owned()),
            (None, Some(("rule", id))) => Node::Scoped(id.to_owned()),
            (None, Some(("class", id))) => Node::Class(id.to_owned()),
            (None, Some(("preset", _))) => Node::Preset,
            _ => Node::Board,
        };
        self.open_rules();
        self.rules.choose(node);
    }

    /// `board.rules.explain` of the two selected board items: each rule
    /// between them, its value and its source.
    pub fn explain_selection(&mut self) {
        let Some(b) = self.board.as_ref().map(|b| b.id.clone()) else {
            return;
        };
        let refs: Vec<String> = self
            .selection
            .iter()
            .filter_map(|r| r.strip_prefix(&format!("{b}:")).map(str::to_owned))
            .collect();
        if refs.len() == 2 {
            self.open_rules();
            self.send(
                req("board.rules.explain", json!({"board": b, "refs": refs})),
                Why::Explain,
            );
        }
    }

    /// The preset page's "Change the board's preset…": the Stackup tile
    /// opens at Change preset, the board's preset chosen.
    pub fn open_stackup_at_preset(&mut self) {
        self.open_stackup();
        let now = self
            .rules
            .show
            .as_ref()
            .and_then(|s| s["rules"]["preset"].as_str());
        self.stackup.preset_to = Some(now.unwrap_or_default().to_owned());
    }

    /// Opens the Stackup tile and reads the board's stackup and the
    /// presets (ryueda 19.D).
    pub fn open_stackup(&mut self) {
        self.open_stackup = true;
        self.read_stackup();
    }

    fn read_stackup(&mut self) {
        self.ask_stackup();
        self.send(req("preset.list", json!({})), Why::Presets);
    }

    /// Whether the Stackup tile was asked for since the last call.
    pub fn take_open_stackup(&mut self) -> bool {
        std::mem::take(&mut self.open_stackup)
    }

    fn ask_stackup(&mut self) {
        let board = self
            .board
            .as_ref()
            .map(|b| b.id.clone())
            .or_else(|| self.nav.boards.first().map(|b| b.0.clone()));
        let Some(b) = board else { return };
        match self.stackup.ask(&b) {
            Ok(p) => {
                let proposed = p.get("stackup").is_some();
                self.send(req("board.stackup", p), Why::Stackup { proposed });
            }
            Err(why) => self.stackup.fault = Some(why),
        }
    }

    /// A Stackup tile edit: the proposal is asked 300 ms after typing
    /// stops, for its impedance and warnings.
    pub fn stackup_edited(&mut self, now: Instant) {
        self.stackup.fault = None;
        self.stackup_due = Some(now + Duration::from_millis(300));
    }

    /// `board.edit --stackup`: the proposal written.
    pub fn apply_stackup(&mut self) {
        match self.stackup.apply(false) {
            Ok(p) => {
                self.send_call(call("board.edit", p), Why::StackupApply);
            }
            Err(why) => self
                .toasts
                .note(&format!("Stackup: {why}"), true, Instant::now()),
        }
    }

    /// "Change preset…": its dry run first, then Apply sends it.
    pub fn preview_preset(&mut self) {
        if let Some(p) = self.stackup.change_preset(true) {
            self.send_call(call("board.edit", p), Why::PresetPreview);
        }
    }

    pub fn apply_preset(&mut self) {
        if let Some(p) = self.stackup.change_preset(false) {
            self.send_call(call("board.edit", p), Why::PresetApply);
        }
    }

    /// Whether the Rules tile was asked for since the last call.
    pub fn take_open_rules(&mut self) -> bool {
        std::mem::take(&mut self.open_rules)
    }

    /// Whether the Lint rules tile was asked for since the last call.
    pub fn take_open_lint_rules(&mut self) -> bool {
        std::mem::take(&mut self.open_lint_rules)
    }

    fn ask_rules(&mut self) {
        let board = self
            .board
            .as_ref()
            .map(|b| b.id.clone())
            .or_else(|| self.nav.boards.first().map(|b| b.0.clone()));
        if let Some(b) = board {
            self.send(
                req("board.rules.show", json!({"board": b})),
                Why::BoardRules,
            );
        }
        self.send(req("class.list", json!({"members": true})), Why::Classes);
    }

    /// A Rules tile edit: its dry run goes 300 ms after typing stops.
    pub fn rules_edited(&mut self, now: Instant) {
        self.rules.preview = None;
        self.rules_due = Some(now + Duration::from_millis(300));
    }

    /// Sends the Rules tile's edits for real; the answer reads the rules
    /// again and clears the edits.
    pub fn apply_rules(&mut self) {
        if let Some((method, p)) = self.rules.writes(false) {
            self.send_call(call(method, p), Why::RulesWrite("Rules"));
        }
    }

    /// A Lint page edit: `lint.configure` with `params` is dry-run 300 ms
    /// after typing stops, its `before` and `after` score shown.
    pub fn lint_edited(&mut self, params: Value, now: Instant) {
        self.rules.lint_preview = None;
        self.lint_due = Some((now + Duration::from_millis(300), params));
    }

    /// One of the Rules tile's other writes (`net.edit`, `rail.edit`,
    /// `class.add`, `erc.configure`, `lint.configure`, `board.rules.add`…),
    /// with the project's or the board's revision expected by the caller.
    pub fn rules_write(&mut self, method: &str, params: Value, title: &'static str) {
        self.send_call(call(method, params), Why::RulesWrite(title));
    }

    /// Reads the merge's status again, aside.
    fn ask_merge(&mut self) {
        self.send_aside(req("merge.status", json!({})), Why::MergeStatus);
    }

    /// Settles a batch from the conflict panel: one `merge.resolve`,
    /// guarded by the revisions read, one at a time. Asked for before
    /// the last resolve's revisions are read, it waits for them.
    pub fn resolve(&mut self, b: Batch) {
        if self.merge.as_ref().is_none_or(|m| m.resolving) {
            return;
        }
        if self.revisions_due {
            self.held = Some(b);
            return;
        }
        let Some(m) = self.merge.as_mut() else { return };
        m.resolving = true;
        m.refused = None;
        let r = crate::core::merge::resolution(&b, &self.revisions, self.unloaded);
        self.send(r, Why::Resolve(b.ids()));
    }

    /// Reads the project's Git history again, aside.
    fn ask_history(&mut self) {
        self.send_aside(req("history.log", json!({"limit": HISTORY})), Why::History);
    }

    fn scene_params(&self, sheet: Option<&str>) -> Value {
        crate::core::merge::peeked(
            scene_params(&self.shown, self.dark, &self.blink, sheet),
            self.peek.as_ref(),
        )
    }

    /// Compares with `rev`, or stops (`None`): `compare.set` for this
    /// window's participant; the compare starts when `participant.changed`
    /// says so, as an agent's does.
    pub fn set_compare(&mut self, rev: Option<String>) {
        let me = self.me().to_owned();
        let p = match rev {
            Some(r) => json!({"rev": r, "participant": me}),
            None => json!({"off": true, "participant": me}),
        };
        self.send(req("compare.set", p), Why::Write("Compare"));
    }

    /// `B`: the revision alone, then the working sheet alone.
    pub fn flip(&mut self) {
        self.blink.flip();
        self.blinked();
    }

    /// "Flip board side": the shown board seen from its other side.
    pub fn flip_board(&mut self) {
        if let Some(b) = self.board.as_mut() {
            b.side = b.side.flipped();
            self.view.due();
        }
    }

    /// `+` and `-`: the board's current layer `by` copper layers on, round
    /// the stack (ryueda 19.B, #1582). Redrawn from the held cut, nothing
    /// asked of the daemon but the view sent.
    pub fn step_layer(&mut self, by: i64) {
        if let Some(b) = self.board.as_mut()
            && let Some(sc) = b.scene.as_ref()
        {
            b.layers.step(sc, b.side, by);
            self.view.due();
        }
    }

    /// Sets the person's look for a board layer or kind (a swatch's
    /// menu), kept in `ui.board_layers`; a failure to keep it toasts.
    pub fn set_board_look(&mut self, key: &str, look: crate::core::board::Look) {
        self.board_looks.set(key, look);
        if let Err(e) = crate::core::prefs::set("ui.board_layers", self.board_looks.to_json()) {
            self.toasts.note(
                &format!("Layer colours: {}", e.message),
                true,
                Instant::now(),
            );
        }
    }

    /// Shift+S: single-layer mode's next state (off, others dimmed,
    /// others hidden).
    pub fn single_layer(&mut self) {
        if let Some(b) = self.board.as_mut() {
            b.layers.single = b.layers.single.next();
            self.view.due();
        }
    }

    /// Whether the Board tile is the centre's active tab, as the app
    /// finds it each frame: the view sent with `view.set` is then the
    /// board's, else the sheet's (which clears the session's board).
    pub fn board_active(&mut self, on: bool) {
        if self.board_active != on {
            self.board_active = on;
            self.view.due();
        }
    }

    /// The view the Board tile changed (its side or layers): it is sent.
    pub fn board_view_changed(&mut self) {
        self.view.due();
    }

    /// `B` flips the board's side over the Board tile, or when no sheet
    /// is compared; otherwise it flips the compared sides.
    pub fn flip_key(&mut self) {
        let board = self
            .board
            .as_ref()
            .is_some_and(|b| b.hovered || self.blink.of.is_none());
        if board {
            self.flip_board();
        } else {
            self.flip();
        }
    }

    /// The compare bar's sides.
    pub fn side(&mut self, side: Side) {
        self.blink.set(side);
        self.blinked();
    }

    fn blinked(&mut self) {
        // The working side drawn again leaves a sheet only the revision
        // has.
        let block = self.shown.block.clone().unwrap_or_default();
        if !self.blink.read_only()
            && self
                .nav
                .removed(&block)
                .iter()
                .any(|(k, _)| Some(k) == self.shown.sheet.as_ref())
        {
            self.shown.sheet = None;
        }
        self.ask_scene();
        self.ask_board();
    }

    /// Shows a sheet only the compared revision has, as it drew it.
    pub fn show_removed(&mut self, block: String, sheet: String) {
        self.blink.set(Side::Rev);
        let layer = self.shown.layer.clone();
        self.show(Some(block), Some(sheet), layer);
    }

    /// The window was focused: a compare's revision may have moved.
    pub fn focused(&mut self) {
        if self.blink.of.is_some() {
            self.compare_polled = None;
        }
        self.ask_history();
    }

    /// The participant's compare moved (or the window's own did).
    fn compare_moved(&mut self) {
        self.flash.clear();
        self.ask_scene();
        self.ask_other_sheets();
        self.ask_changes();
        self.ask_board();
    }

    /// What the board is asked as, beside its board and planes (plan
    /// 14.B): as the blink says, the working board marked against the
    /// revision (`compare`), the revision's (`rev`) or plain; a merge's
    /// side while peeking.
    fn board_mode(&self) -> Value {
        use crate::core::compare::Ask;
        let mut p = json!({});
        match self.blink.ask() {
            Ask::Plain => {}
            Ask::Compare(r) => p["compare"] = json!(r),
            Ask::Rev(r) => p["rev"] = json!(r),
        }
        crate::core::merge::peeked(p, self.peek.as_ref())
    }

    /// Reads the compare's changes again: `diff --layout` and `diff
    /// --netlist` from the compared revision, one read at a time.
    pub fn ask_changes(&mut self) {
        let Some(rev) = self.blink.of.clone() else {
            self.changes = None.into();
            return;
        };
        if self.changes_asked {
            self.changes_again = true;
            return;
        }
        self.changes_asked = true;
        if self.changes.as_ref().is_none_or(|c| c.rev != rev) {
            self.changes = Some(Changes::new(&rev)).into();
        }
        // The boards' objects only when the project has a board (plan
        // 14.B).
        let boards = !self.nav.boards.is_empty();
        if let Some(c) = self.changes.as_mut() {
            c.wants_boards = boards;
        }
        let mut parts = vec![ChangesPart::Layout, ChangesPart::Netlist];
        if boards {
            parts.push(ChangesPart::Boards);
        }
        for part in parts {
            let p = match part {
                ChangesPart::Layout => json!({"from": rev, "layout": true}),
                ChangesPart::Netlist => json!({"from": rev, "netlist": true}),
                ChangesPart::Boards => json!({"from": rev, "boards": true}),
            };
            self.send_aside(
                req("diff", p),
                Why::Changes {
                    rev: rev.clone(),
                    part,
                },
            );
        }
    }

    /// A Changes read came back (or failed): the next read goes once
    /// both have.
    fn changes_read(&mut self) {
        let waiting = self
            .pending
            .values()
            .any(|w| matches!(w, Why::Changes { .. }));
        if !waiting {
            self.changes_asked = false;
            if std::mem::take(&mut self.changes_again) {
                self.ask_changes();
            }
        }
    }

    /// A Changes row's Show (design 688): a working object selected and
    /// framed, a removed one's ghost framed on the sheet its layout entry
    /// names (as the revision drew it, when only the revision has it).
    pub fn show_change(&mut self, s: &Show) {
        match s {
            Show::Working(r) => self.go_to(r),
            Show::Removed {
                block,
                sheet,
                reference,
            } => {
                self.frame_ref = Some(reference.clone());
                if self.nav.removed(block).iter().any(|(k, _)| k == sheet) {
                    self.blink.set(Side::Rev);
                } else {
                    self.blink.set(Side::Both);
                }
                let layer = self.shown.layer.clone();
                self.show(Some(block.clone()), Some(sheet.clone()), layer);
            }
            Show::BoardGhost { board, reference } => {
                // The board compared, its ghost framed when the compare
                // scene arrives (plan 14.B).
                self.blink.set(Side::Both);
                self.show_board(board);
                self.front_board();
                self.board_active = true;
                if let Some(b) = self.board.as_mut() {
                    b.frame_ref = Some(reference.clone());
                }
                self.ask_board();
            }
            Show::Nowhere => {}
        }
    }

    /// A conflict's Show: its references selected and framed on the
    /// working sheet that draws them (a layout area's first sheet).
    pub fn show_conflict(&mut self, row: &crate::core::merge::Row) {
        if let Some(board) = row.board.clone() {
            self.peek = None;
            self.show_on_board(&board, row);
            self.selection = row.refs.clone();
            self.select.due();
            return;
        }
        self.peek = None;
        let Some(block) = row.block.clone().or_else(|| {
            row.refs
                .first()
                .and_then(|r| r.split('/').next())
                .map(str::to_owned)
        }) else {
            return;
        };
        let sheet = row.sheets.first().cloned().or_else(|| {
            row.refs
                .iter()
                .find_map(|r| self.nav.reach(&block, r).into_iter().next())
        });
        if !row.refs.is_empty() && row.kind != "layout_conflict" {
            self.selection = row.refs.clone();
            self.select.due();
            self.ask_props();
        }
        self.frame_refs = row.refs.clone();
        let layer = self.shown.layer.clone();
        self.camera = None;
        self.show(Some(block), sheet, layer);
    }

    /// Show ours or Show theirs: the conflict's sheet as that side's
    /// commit draws it, read only.
    pub fn show_side(&mut self, row: &crate::core::merge::Row, side: &str) {
        let Some(p) = self.merge.as_ref().and_then(|m| m.side(side)) else {
            return;
        };
        self.peek = Some(p);
        // A board item's side is the board at that side's commit, read
        // only (plan 14.C).
        if let Some(board) = row.board.clone() {
            self.show_on_board(&board, row);
            return;
        }
        self.frame_refs = row.refs.clone();
        let block = row.block.clone().or_else(|| self.shown.block.clone());
        let sheet = row
            .sheets
            .first()
            .cloned()
            .or_else(|| self.shown.sheet.clone());
        let layer = self.shown.layer.clone();
        self.show(block, sheet, layer);
    }

    /// The board tile opened on `board` and active, the row's references
    /// framed when its scene arrives (plan 14.C).
    fn show_on_board(&mut self, board: &str, row: &crate::core::merge::Row) {
        self.show_board(board);
        self.board_active = true;
        if let Some(b) = self.board.as_mut() {
            b.frame_refs = row.refs.clone();
        }
        self.ask_board();
    }

    /// Whether the panel may send a resolve now.
    pub fn resolve_busy(&self) -> bool {
        self.revisions_due || self.merge.as_ref().is_some_and(|m| m.resolving)
    }

    /// Takes the merge as now read; when it has ended, a side shown goes
    /// back to the working sheet (a commit writes no file, so nothing
    /// else redraws it) and a held resolve is dropped.
    fn merge_now(&mut self, m: Option<Merge>) {
        self.merge = m.into();
        if self.merge.is_none() {
            self.held = None;
            self.back_to_working();
        }
    }

    /// `project.info` answered: a resolve waiting on its revisions goes.
    fn revisions_read(&mut self) {
        if std::mem::take(&mut self.revisions_due)
            && let Some(b) = self.held.take()
        {
            self.resolve(b);
        }
    }

    /// The bar's Back to working.
    pub fn back_to_working(&mut self) {
        if self.peek.take().is_some() {
            self.ask_scene();
            self.ask_board();
        }
    }

    /// Asks the shown sheet's scene.
    /// Shows the board `id` in the Board tile, which opens: its scene
    /// is asked, the last one dropped when it was another board's.
    pub fn show_board(&mut self, id: &str) {
        self.hold_board(id);
        self.front_board();
    }

    /// The Board tile's board is `id`, its scene asked, whether or not the
    /// tile is shown.
    fn hold_board(&mut self, id: &str) {
        if self.board.as_ref().is_none_or(|b| b.id != id) {
            self.board = Some(BoardShown {
                id: id.to_owned(),
                ..BoardShown::default()
            });
        }
        self.ask_board();
    }

    /// The Board tile opens in front. The last tile shown wins (#2543): a
    /// board and a sheet can both be shown within one frame.
    fn front_board(&mut self) {
        self.open_board = true;
        self.open_sheet = false;
    }

    /// The Sheet tile comes to the front, the last shown.
    fn front_sheet(&mut self) {
        self.open_sheet = true;
        self.open_board = false;
    }

    /// Whether a sheet was shown since the last call: the app brings the
    /// Sheet tile to the front.
    pub fn take_open_sheet(&mut self) -> bool {
        std::mem::take(&mut self.open_sheet)
    }

    /// Whether a board was opened since the last call: the app opens the
    /// Board tile.
    pub fn take_open_board(&mut self) -> bool {
        std::mem::take(&mut self.open_board)
    }

    /// Shows board `id`'s documents in the Documents tile, which opens
    /// (ryueda 20.F): their list is asked, and the chosen one's sheet and
    /// findings. Another board's start afresh.
    pub fn show_documents(&mut self, id: &str) {
        if self.documents.board.as_deref() != Some(id) {
            self.documents = crate::core::documents::Documents {
                board: Some(id.to_owned()),
                ..Default::default()
            };
        }
        self.ask_documents();
        self.open_documents = true;
    }

    /// Document `document` of board `board` in the Documents tile, which
    /// opens (`ryueda open --document`, #2516).
    pub fn show_document(&mut self, board: &str, document: &str) {
        self.show_documents(board);
        self.choose_document(document);
    }

    /// View > Documents: the Board tile's board's, else the first board
    /// listed; a note when the project has none.
    pub fn open_documents(&mut self) {
        let id = self
            .documents
            .board
            .clone()
            .or_else(|| self.board.as_ref().map(|b| b.id.clone()))
            .or_else(|| self.nav.boards.first().map(|b| b.0.clone()));
        match id {
            Some(id) => self.show_documents(&id),
            None => self
                .toasts
                .note("Documents: the project has no board", true, Instant::now()),
        }
    }

    /// Whether documents were opened since the last call: the app opens
    /// the Documents tile.
    /// View > Library (ryueda 19.E): the tile, its libraries asked again.
    pub fn open_library(&mut self) {
        self.open_library = true;
        self.send(req("lib.list", json!({})), Why::LibList);
    }

    pub fn take_open_library(&mut self) -> bool {
        std::mem::take(&mut self.open_library)
    }

    /// View > 3D (ryueda 19.F): the 3D tile opened on the board shown.
    pub fn open_3d(&mut self) {
        self.view3d.asked_open = true;
    }

    pub fn take_open_3d(&mut self) -> bool {
        std::mem::take(&mut self.view3d.asked_open)
    }

    /// The Library tile's filter moved: its conditions searched again
    /// when they changed, the rows narrowed to what the search finds.
    pub fn library_search(&mut self) {
        let ask = self.library.filter.search();
        if ask == self.library.searched {
            return;
        }
        self.library.searched = ask.clone();
        self.library.found = None;
        if let Some(a) = ask {
            self.send(req("parts.search", a.clone()), Why::LibSearch(a));
        }
    }

    /// The search in force run again, a write having moved a library
    /// (#2158): what it found stays until its answer.
    fn library_search_again(&mut self) {
        if let Some(a) = self.library.searched.clone() {
            self.send(req("parts.search", a.clone()), Why::LibSearch(a));
        }
    }

    /// Chooses a library object for the Library tile's page: a
    /// component's `libcomp.show` (its previews follow it), a symbol's or
    /// a footprint's preview.
    pub fn library_choose(&mut self, kind: crate::core::library::Kind, reference: &str) {
        use crate::core::library::Kind;
        self.library.choose(kind, reference);
        let r = reference.to_owned();
        match kind {
            Kind::Libcomp => {
                self.send(req("libcomp.show", json!({"libcomp": r})), Why::LibShow(r));
            }
            Kind::Symbol => self.ask_library_symbol(&r),
            Kind::Footprint => self.ask_library_footprint(&r),
        }
    }

    fn ask_library_symbol(&mut self, r: &str) {
        let theme = if self.dark { "dark" } else { "light" };
        self.send(
            req("symbol.scene", json!({"symbol": r, "theme": theme})),
            Why::LibSymbol(r.to_owned()),
        );
    }

    fn ask_library_footprint(&mut self, r: &str) {
        self.send(
            req("footprint.scene", json!({"footprint": r})),
            Why::LibFootprint(r.to_owned()),
        );
    }

    /// Where the open design places library component `reference`, by
    /// designator (ryueda 19.E).
    pub fn library_where_used(&self, reference: &str) -> Vec<(String, String)> {
        let design = self.shown.design.clone().unwrap_or_default();
        crate::core::library::where_used(self.nav.occurrences_of(&design), reference)
    }

    pub fn take_open_documents(&mut self) -> bool {
        std::mem::take(&mut self.open_documents)
    }

    /// Asks the shown board's documents, and the chosen one's.
    pub fn ask_documents(&mut self) {
        let Some(b) = self.documents.board.clone() else {
            return;
        };
        self.send(
            req("board.document.list", json!({"board": b})),
            Why::DocList(b),
        );
        self.ask_document();
    }

    /// Asks the chosen document's sheet (with its items) and findings.
    pub fn ask_document(&mut self) {
        let (Some(b), Some(d)) = (self.documents.board.clone(), self.documents.chosen.clone())
        else {
            return;
        };
        self.send(
            req(
                "board.document.show",
                json!({"board": b, "document": d, "items": true}),
            ),
            Why::DocShow(b.clone(), d.clone()),
        );
        self.send(
            req("board.document.lint", json!({"board": b, "document": d})),
            Why::DocLint(b, d),
        );
    }

    /// Chooses document `id` of the shown board: its first sheet is asked.
    pub fn choose_document(&mut self, id: &str) {
        let d = &mut self.documents;
        d.chosen = Some(id.to_owned());
        d.want_sheet = None;
        d.sheet = None;
        d.camera = None;
        d.selected = None;
        d.added_from = None;
        // The last document's findings and scores: an Apply fix before
        // this one's lint answers mustn't send them here.
        d.findings.clear();
        d.scores.clear();
        d.error = None;
        // The tile names the export for this document again.
        d.export_path.clear();
        self.ask_document();
    }

    /// Chooses sheet `key` of the chosen document.
    pub fn choose_document_sheet(&mut self, key: &str) {
        self.documents.want_sheet = Some(key.to_owned());
        self.documents.camera = None;
        self.ask_document();
    }

    /// One `board.document.edit` of the shown document, guarded by the
    /// revision its sheet was built at; refused here when the board held
    /// is a revision's, as every edit of the window is.
    pub fn document_edit(&mut self, ops: Value, title: &'static str) {
        if self.board_read_only() || self.blink.read_only() {
            self.toasts.note(
                &format!("{title}: a revision is read only"),
                true,
                Instant::now(),
            );
            return;
        }
        let Some(sh) = &self.documents.sheet else {
            return;
        };
        let params = json!({
            "board": sh.board, "document": sh.document, "ops": ops,
            "expected_revision": sh.revision,
        });
        self.documents.saving = true;
        self.send(req("board.document.edit", params), Why::DocEdit(title));
    }

    /// A note added at `at` (sheet mm) on the shown sheet, reading
    /// `NOTE`: selected once the sheet is read again.
    pub fn document_add_note(&mut self, at: [f64; 2]) {
        let Some(sh) = &self.documents.sheet else {
            return;
        };
        let ops = crate::core::documents::note_at(&sh.sheet, at, "NOTE");
        let before = self.documents.annotation_keys();
        self.document_edit(ops, "Add note");
        if self.documents.saving {
            self.documents.added_from = Some(before);
        }
    }

    /// A drag of `key` by `d` sheet mm, let go: one move, or a note why
    /// it moves nothing.
    pub fn document_drag(&mut self, key: &str, d: [f64; 2]) {
        let Some(sh) = &self.documents.sheet else {
            return;
        };
        match crate::core::documents::drag_ops(sh, key, d) {
            Ok(ops) => self.document_edit(ops, "Move"),
            Err("nothing moved") => {}
            Err(why) => self
                .toasts
                .note(&format!("Move: {why}"), true, Instant::now()),
        }
    }

    /// The shown document exported in the format and to the file the
    /// tile chose.
    pub fn document_export(&mut self) {
        let Some(sh) = &self.documents.sheet else {
            return;
        };
        let format = crate::core::documents::FORMATS[self
            .documents
            .export_format
            .min(crate::core::documents::FORMATS.len() - 1)];
        let named = self.documents.export_path.trim();
        let path = crate::core::documents::export_file(&self.root, named)
            .display()
            .to_string();
        if named.is_empty() {
            self.toasts
                .note("Export: name the file", true, Instant::now());
            return;
        }
        let params = json!({"board": sh.board, "document": sh.document, "format": format});
        self.send(req("board.document.export", params), Why::DocExport(path));
    }

    /// An export's answer: its bytes written to `path`.
    fn document_exported(&mut self, path: &str, a: Result<Answer>) {
        let now = Instant::now();
        match a.and_then(Answer::into_json) {
            Ok(Answer {
                binary: Some(bytes),
                ..
            }) => match std::fs::write(path, &bytes) {
                Ok(()) => self.toasts.note(&format!("Exported {path}"), false, now),
                Err(e) => self.toasts.note(&format!("Export: {path}: {e}"), true, now),
            },
            Ok(_) => self
                .toasts
                .note("Export: the daemon sent no file", true, now),
            Err(e) => self.toasts.error("Export", &e, 0, now),
        }
    }

    /// The 3D tile is shown (ryueda 19.F): its board is the Board tile's
    /// (else the first), asked whole when it isn't held.
    pub fn show_3d(&mut self) {
        let id = self
            .board
            .as_ref()
            .map(|b| b.id.clone())
            .or_else(|| self.nav.boards.first().map(|b| b.0.clone()));
        // Its faces are drawn from the Board tile's scene (#2157).
        if let Some(id) = id.as_deref().filter(|_| self.board.is_none()) {
            self.hold_board(id);
        }
        let v = &mut self.view3d;
        let first = !v.open;
        v.open = true;
        if v.board != id {
            *v = crate::core::view3d::View3d {
                open: true,
                board: id,
                ..Default::default()
            };
            self.ask_model3d();
        } else if first && v.model.is_none() {
            self.ask_model3d();
        }
    }

    /// The ryueda the window's daemon runs: what Open in ryucad writes
    /// the board's PCBA with.
    pub fn ryueda_exe(&self) -> &Path {
        &self.daemon.exe
    }

    /// Asks the 3D tile's board: since its token when it is held, so an
    /// unmoved board answers its meshes alone. One in flight at a time.
    fn ask_model3d(&mut self) {
        let asked = self.model3d_asked();
        let v = &mut self.view3d;
        let Some(id) = v.board.clone().filter(|_| v.open) else {
            return;
        };
        if asked {
            v.due = true;
            return;
        }
        v.due = false;
        let mut p = json!({"board": id});
        let whole = std::mem::take(&mut v.whole);
        if let Some(t) = v
            .model
            .as_ref()
            .filter(|_| !whole)
            .and_then(|m| m.token.clone())
        {
            p["since"] = json!(t);
        }
        self.send(req("board.model3d", p), Why::Model3d(id));
    }

    /// Whether an ask of the 3D tile's board is in flight.
    fn model3d_asked(&self) -> bool {
        let id = self.view3d.board.as_ref();
        self.pending
            .values()
            .any(|w| matches!(w, Why::Model3d(i) if Some(i) == id))
    }

    /// The 3D board asked whole again: ryucad was installed or updated.
    pub fn retry_3d(&mut self) {
        self.view3d.mesh_errors.clear();
        self.view3d.whole = true;
        self.ask_model3d();
    }

    /// Asks each cached mesh the window lacks, once.
    fn ask_meshes(&mut self) {
        for key in self.view3d.wanted() {
            if self
                .pending
                .values()
                .any(|w| matches!(w, Why::ModelMesh(k) if *k == key))
            {
                continue;
            }
            self.send(
                req("board.model_mesh", json!({"key": key})),
                Why::ModelMesh(key),
            );
        }
    }

    /// `board.model3d`'s answer: the board built, or, since its token,
    /// its meshes' states alone; then the meshes it lacks asked.
    fn model3d_answered(&mut self, id: &str, a: Result<Answer>) {
        let v = &mut self.view3d;
        if v.board.as_deref() != Some(id) {
            return;
        }
        match a.and_then(Answer::into_json) {
            Ok(a) if a.result.get("parts").is_none() => {
                let was = v.no_models().map(str::to_owned);
                match v.model.as_mut() {
                    Some(m) => m.with_meshes(&a.result),
                    // A since answer with nothing held: ask whole.
                    None => v.due = true,
                }
                // Another ryucad since: the placeholders' reasons with it.
                if v.no_models() != was.as_deref() {
                    v.whole = true;
                    v.due = true;
                }
            }
            Ok(a) => match crate::core::view3d::Board3d::build(&a.result) {
                Ok(m) => {
                    v.model = Some(m);
                    v.error = None;
                }
                Err(m) => {
                    v.error = Some(Error::new(
                        Code::Daemon,
                        format!("a 3D board that can't be read: {m}"),
                    ));
                    v.whole = true;
                }
            },
            // Still owed whole if it was; and only a whole answer takes
            // the refusal back.
            Err(e) => {
                v.error = Some(e);
                v.whole = true;
            }
        }
        if std::mem::take(&mut self.view3d.due) {
            self.ask_model3d();
        }
        self.ask_meshes();
    }

    /// `board.model_mesh`'s answer: its bytes decoded and coloured by its
    /// looks, or why not kept as the mesh's error.
    fn mesh_answered(&mut self, key: &str, a: Result<Answer>) {
        let got = a.and_then(Answer::into_json).and_then(|a| {
            let bytes = a
                .binary
                .ok_or_else(|| Error::new(Code::Daemon, "a mesh without its bytes"))?;
            let bodies = ryu_mcad::mesh::decode(&bytes).map_err(|e| {
                Error::new(
                    Code::Daemon,
                    format!("a mesh that can't be read: {}", e.why),
                )
            })?;
            Ok(crate::core::view3d::MeshDraw::new(
                &bodies,
                &a.result["looks"],
            ))
        });
        let v = &mut self.view3d;
        match got {
            Ok(m) => {
                v.mesh_errors.remove(key);
                v.meshes.insert(key.to_owned(), std::sync::Arc::new(m));
            }
            Err(e) => {
                v.mesh_errors
                    .insert(key.to_owned(), serde_json::to_value(&e).unwrap_or_default());
            }
        }
    }

    /// `model3d.meshed`: a mesh done is asked; one failed is kept as its
    /// error, and the board asked whole, its placeholders' reasons with it.
    ///
    /// Notes and answers come on connections of their own, so an answer in
    /// flight may still say this mesh is pending, and nothing would tell
    /// it again: the board is asked once more after it.
    fn model3d_meshed(&mut self, params: &Value) {
        let Some(key) = params["key"].as_str().map(str::to_owned) else {
            return;
        };
        let ok = params["ok"].as_bool() == Some(true);
        let asked = self.model3d_asked();
        let v = &mut self.view3d;
        if v.open && asked {
            v.due = true;
            v.whole |= !ok;
        }
        let Some(m) = v.model.as_mut().filter(|_| v.open) else {
            return;
        };
        let Some(state) = m.meshes.iter_mut().find(|(k, _)| *k == key) else {
            return;
        };
        if ok {
            state.1 = "cached".to_owned();
            self.ask_meshes();
        } else {
            state.1 = "failed".to_owned();
            v.mesh_errors.insert(key, params["error"].clone());
            // A since answer brings no placeholders.
            v.whole = true;
            self.ask_model3d();
        }
    }

    /// `board.checked` for the 3D tile's board: asked since its token, so
    /// a moved part moves without its meshes asked again.
    fn model3d_checked(&mut self, params: &Value) {
        let v = &self.view3d;
        let ours = params["board"]
            .as_str()
            .and_then(|k| k.strip_prefix("board/"))
            .is_some_and(|k| v.board.as_deref() == Some(k));
        if v.open && ours && params["error"].is_null() {
            self.ask_model3d();
        }
    }

    /// Asks the shown board's scene, if a board is shown: its polygons
    /// as bytes, and only what changed since the scene held: since its
    /// token, or, a scene without one, by the hashes it holds (`have`).
    /// After an answer that couldn't be read, whole.
    /// One is in flight at a time: asked meanwhile, it is asked again
    /// when that one's answer arrives.
    fn ask_board(&mut self) {
        let mode = self.board_mode();
        let Some(b) = self.board.as_mut() else {
            return;
        };
        let id = b.id.clone();
        if self
            .pending
            .values()
            .any(|w| matches!(w, Why::Board(i) if *i == id))
        {
            b.due = true;
            return;
        }
        b.due = false;
        let mut p = json!({"board": id, "planes": "binary"});
        for (k, v) in mode.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        let same_mode = b.held_mode.as_ref() == Some(&mode);
        b.asking_mode = Some(mode);
        if let Some(s) = b.scene.as_ref().filter(|_| same_mode) {
            match &s.token {
                Some(t) => p["since"] = json!(t),
                None if b.error.is_none() => p["have"] = json!(s.have()),
                None => {}
            }
        }
        b.partial = p.get("since").is_some() || p.get("have").is_some();
        b.asked = Some(p.clone());
        self.send(req("board.scene", p), Why::Board(id));
    }

    /// A note says the shown board moved to `revision`: its scene is
    /// asked, unless this revision's other note already asked it.
    fn board_moved_to(&mut self, revision: Option<&str>) {
        let Some(b) = self.board.as_mut() else {
            return;
        };
        if revision.is_some() && b.noted.as_deref() == revision {
            return;
        }
        b.noted = revision.map(str::to_owned);
        self.ask_board();
    }

    /// The shown board's answer: parsed whole, or merged into the scene
    /// held, and cut again from the last cut (unchanged owners kept). One
    /// that can't be read keeps the last scene, with why, and forgets
    /// its token, so the next ask is whole.
    fn board_answered(&mut self, id: &str, a: Result<Answer>) {
        let Some(b) = self.board.as_mut().filter(|b| b.id == id) else {
            return;
        };
        let parsed = a.and_then(Answer::into_json).and_then(|a| {
            let (v, bytes) = (a.result, a.binary);
            match &b.scene {
                Some(held) => held.merged_with(&v, bytes.as_deref()),
                None => Board::default().merged_with(&v, bytes.as_deref()),
            }
            .map_err(|m| {
                Error::new(
                    Code::Daemon,
                    format!("a board scene that can't be read: {m}"),
                )
            })
        });
        match parsed {
            Ok(scene) => {
                // Cut again on every answer, not only when the revision
                // (the board folder's hash) moved: a change to the design
                // alone moves the ratsnest, findings and a pour's fill
                // with the revision the same. `updated` keeps every
                // owner's fans whose hash it held, and shares a layer none
                // of whose owners changed, so the GPU keeps its buffer.
                b.cut = Some(match (b.cut.as_ref(), b.scene.as_ref()) {
                    (Some(cut), Some(held)) => cut.updated(held, &scene),
                    _ => Cut::of(&scene),
                });
                // A removed object's Show: its ghost (or owner) framed.
                if let Some(r) = b.frame_ref.clone() {
                    let ghost = scene
                        .compare
                        .as_ref()
                        .and_then(|c| c.ghosts.iter().find(|g| g.reference == r))
                        .map(|g| g.bbox);
                    let owner = scene.owners.get(&r).map(|o| o.bbox);
                    if let Some(x) = ghost.or(owner).filter(|x| x[0] <= x[2] && x[1] <= x[3]) {
                        let m = crate::core::board::FRAME_MARGIN;
                        b.frame = Some([x[0] - m, x[1] - m, x[2] + m, x[3] + m]);
                        b.frame_ref = None;
                    }
                }
                // A board merge item's Show: its references framed
                // together (plan 14.C).
                if !b.frame_refs.is_empty() {
                    let boxes: Vec<[i64; 4]> = b
                        .frame_refs
                        .iter()
                        .filter_map(|r| {
                            scene.owners.get(r).map(|o| o.bbox).or_else(|| {
                                scene.compare.as_ref().and_then(|c| {
                                    c.ghosts.iter().find(|g| g.reference == *r).map(|g| g.bbox)
                                })
                            })
                        })
                        .filter(|x| x[0] <= x[2] && x[1] <= x[3])
                        .collect();
                    if let Some(first) = boxes.first() {
                        let u = boxes.iter().fold(*first, |a, x| {
                            [
                                a[0].min(x[0]),
                                a[1].min(x[1]),
                                a[2].max(x[2]),
                                a[3].max(x[3]),
                            ]
                        });
                        let m = crate::core::board::FRAME_MARGIN;
                        b.frame = Some([u[0] - m, u[1] - m, u[2] + m, u[3] + m]);
                    }
                    b.frame_refs.clear();
                }
                b.scene = Some(scene);
                b.error = None;
                b.held_mode = b.asking_mode.clone();
            }
            Err(e) => {
                if let Some(s) = b.scene.as_mut() {
                    s.token = None;
                }
                b.error = Some(e);
                // Asked whole; a whole answer that failed isn't asked again
                // until something changes.
                b.due |= b.partial;
            }
        }
        // Notes after this answer are a later write's.
        b.noted = None;
        b.partial = false;
        if b.due {
            self.ask_board();
        }
    }

    /// A board finding's Show: the Board tile frames its place (or its
    /// references' owners) and its references are selected.
    pub fn show_board_finding(&mut self, f: &crate::core::board::Finding) {
        let Some(b) = self.board.as_mut() else {
            return;
        };
        if let Some(scene) = b.scene.as_ref() {
            b.frame = scene.finding_box(f);
        }
        self.front_board();
        self.described = None;
        self.selection = f.refs.clone();
        self.select.due();
        self.ask_props();
    }

    /// The shown board, when `reference` names one of its owners
    /// (`<board>:…`).
    fn board_of(&self, reference: &str) -> Option<&BoardShown> {
        self.board.as_ref().filter(|b| {
            reference
                .strip_prefix(b.id.as_str())
                .is_some_and(|r| r.starts_with(':'))
        })
    }

    /// Properties of a board owner: its kind from the scene, the rest
    /// from `board.show`; with another board owner selected before it,
    /// measured from that one.
    fn ask_board_props(&mut self, r: &str) {
        let Some(b) = self.board_of(r) else { return };
        let id = b.id.clone();
        let kind = b
            .scene
            .as_ref()
            .and_then(|s| s.owners.get(r))
            .map_or_else(|| lists::board_kind(r).to_owned(), |o| o.kind.clone());
        let mut props = Properties::new(r);
        props.rows.push(("Kind".into(), kind));
        self.props = Some(props).into();
        self.send(
            req(
                "board.show",
                json!({"board": id, "pads": true, "pours": true, "tracks": true, "vias": true}),
            ),
            Why::BoardShow(r.to_owned()),
        );
        let n = self.selection.len();
        if n >= 2 {
            let from = self.selection[n - 2].clone();
            if from != r && self.board_of(&from).is_some() {
                self.send(
                    req("board.measure", json!({"board": id, "a": from, "b": r})),
                    Why::BoardMeasure {
                        of: r.to_owned(),
                        from,
                    },
                );
            }
        }
    }

    pub fn ask_scene(&mut self) {
        let p = self.scene_params(self.shown.sheet.clone().as_deref());
        self.send(req("scene", p), Why::Scene);
    }

    /// Asks the shown block's other sheets, aside; not for a revision's
    /// sheet (the navigator's counts come from the compare scene).
    fn ask_other_sheets(&mut self) {
        if self.blink.read_only() || self.peek.is_some() {
            return;
        }
        let Some(sc) = &self.scene else { return };
        let others: Vec<String> = sc
            .sheets
            .iter()
            .map(|(s, _)| s.clone())
            .filter(|s| *s != sc.sheet)
            .collect();
        for s in others {
            let p = self.scene_params(Some(&s));
            self.send_aside(req("scene", p), Why::OtherSheet);
        }
    }

    /// Shows a block's sheet (its first, unless named) as a layer.
    pub fn show(&mut self, block: Option<String>, sheet: Option<String>, layer: Option<String>) {
        let moved = self.shown.block != block || self.shown.layer != layer;
        self.shown.block = block;
        self.shown.sheet = sheet;
        self.shown.layer = layer;
        if moved {
            self.camera = None;
            self.refit = (self.shown.block.clone()).map(|b| (b, self.shown.sheet.clone()));
        }
        self.ask_scene();
        self.view.due();
    }

    /// A sheet chosen in the Navigator: shown, its tile in front of the
    /// Board's. Another sheet than the drawn one is fitted, as stepping to
    /// it does (#2247); the drawn one chosen again stays where it is.
    pub fn choose_sheet(&mut self, block: String, sheet: Option<String>, layer: Option<String>) {
        let drawn = self.scene.as_ref().filter(|sc| sc.block == block);
        // No sheet named is the block's first.
        let next = (sheet.clone())
            .or_else(|| drawn.and_then(|sc| sc.sheets.first().map(|(s, _)| s.clone())));
        if drawn.is_none_or(|sc| Some(&sc.sheet) != next.as_ref()) {
            self.camera = None;
            self.refit = Some((block.clone(), next));
        } else {
            self.refit = None;
        }
        self.show(Some(block), sheet, layer);
        self.front_sheet();
    }

    /// The next (or previous) sheet in canvas order.
    pub fn step_sheet(&mut self, by: isize) {
        let Some(sc) = &self.scene else { return };
        let Some(i) = sc.sheets.iter().position(|(s, _)| *s == sc.sheet) else {
            return;
        };
        let n = sc.sheets.len() as isize;
        let j = (i as isize + by).rem_euclid(n) as usize;
        let next = sc.sheets[j].0.clone();
        self.refit = Some((sc.block.clone(), Some(next.clone())));
        let (block, layer) = (self.shown.block.clone(), self.shown.layer.clone());
        self.camera = None;
        self.show(block, Some(next), layer);
    }

    /// Opens a reference's sheet, selects it and frames it: `view.show` to
    /// this window's own participant, whose answer says where it landed.
    /// The window adopts that and selects the reference, so a Go to that
    /// moves nothing (the same one again, something else picked between)
    /// still selects. `block:` places open a block's first sheet.
    pub fn go_to(&mut self, reference: &str) {
        // A library object (a comment pinned to one, ryueda 19.E) is shown
        // on the Library tile's page.
        if let Some(kind) = crate::core::library::Kind::of_reference(reference) {
            self.open_library();
            self.library_choose(kind, reference);
            return;
        }
        if let Some(b) = reference.strip_prefix("block:") {
            self.choose_sheet(b.to_owned(), None, None);
            return;
        }
        let me = self.me().to_owned();
        self.send(
            req("view.show", json!({"ref": reference, "participant": me})),
            Why::GoTo(reference.to_owned()),
        );
    }

    /// What Find and a query selection run over: the board when the
    /// Board tile is the centre's active tab, else the shown sheet's block.
    pub fn query_scope(&self) -> Option<Value> {
        if self.board_active
            && let Some(b) = &self.board
        {
            return Some(json!({"board": b.id}));
        }
        let block = self
            .scene
            .as_ref()
            .map(|s| s.block.clone())
            .or_else(|| self.shown.block.clone())?;
        Some(json!({"block": block}))
    }

    /// Enter in Find: every match selected through the daemon
    /// (`selection.set {query}`, so the 10,000-reference listing never
    /// caps it), the query remembered, the box closed.
    pub fn find_select(&mut self) {
        let text = self.find.text.trim().to_owned();
        let Some(mut params) = self.query_scope() else {
            return;
        };
        if text.is_empty() || self.find.shown().is_none() {
            return;
        }
        params["query"] = json!(text);
        self.send(req("selection.set", params), Why::FindSelect);
        crate::core::find::remember(&mut self.recent_queries, &text);
        // A test's window keeps them for itself: never the person's file.
        #[cfg(not(test))]
        if let Err(e) = crate::core::prefs::set("ui.recent_queries", json!(self.recent_queries)) {
            self.toasts.note(
                &format!("Recent queries: {}", e.message),
                true,
                Instant::now(),
            );
        }
        self.find.close();
    }

    /// Delete (ryueda 19.C): the selection's tracks, vias, drawings and
    /// keepouts, one write a board and kind; what it can't delete is said.
    pub fn act_delete(&mut self) {
        let (writes, left) = crate::core::act::deletes(&self.selection);
        if !left.is_empty() {
            self.toasts.note(
                &format!(
                    "Delete takes tracks, vias, drawings and keepouts: {} not deleted ({})",
                    left.len(),
                    left.join(", ")
                ),
                false,
                Instant::now(),
            );
        }
        self.start_chain(writes, "Delete");
    }

    pub fn act_width(&mut self, width: &str) {
        let w = crate::core::act::widths(&self.selection, width);
        self.start_chain(w, "Set width");
    }

    pub fn act_class(&mut self, class: &str) {
        let sel = self.selection.clone();
        let w = crate::core::act::classes(&sel, class, &|r| self.kind_of(r));
        self.start_chain(w, "Set net class");
    }

    fn start_chain(&mut self, writes: Vec<crate::core::act::Write>, title: &'static str) {
        if writes.is_empty() {
            self.toasts.note(
                &format!("{title}: nothing selected it applies to"),
                false,
                Instant::now(),
            );
            return;
        }
        if self.board_read_only() || self.blink.read_only() {
            self.toasts.note(
                &format!("{title}: a revision is read only"),
                true,
                Instant::now(),
            );
            return;
        }
        self.chain = Some((crate::core::act::Chain::new(writes), title));
        self.next_in_chain();
    }

    fn next_in_chain(&mut self) {
        let Some((ch, _)) = self.chain.as_mut() else {
            return;
        };
        let known = ch
            .next_scope()
            .and_then(|s| self.revisions.of(s))
            .map(str::to_owned);
        if let Some(w) = ch.next(known.as_deref()) {
            self.send(req(w.method, w.params), Why::Act);
        }
    }

    /// The chain's write in flight answered: the next sent, or the
    /// action said done.
    fn chain_answered(&mut self, v: &Value) {
        let Some((ch, title)) = self.chain.as_mut() else {
            return;
        };
        ch.answered(v);
        if ch.is_done() {
            let (done, title) = (ch.done, *title);
            self.chain = None;
            let text = if done > 1 {
                format!(
                    "{title}: {done} writes, {done} undo steps (one batch once ryueda has batches)"
                )
            } else {
                format!("{title}: done")
            };
            self.toasts.note(&text, false, Instant::now());
        } else {
            self.next_in_chain();
        }
    }

    /// The chain's write in flight refused: the rest aren't sent.
    fn chain_refused(&mut self, e: &Error) {
        let Some((mut ch, title)) = self.chain.take() else {
            return;
        };
        ch.refused();
        self.toasts.note(
            &format!(
                "{title}: {} ({}); {} of {} written",
                e.message,
                crate::core::scene::code_word(e.code),
                ch.done,
                ch.total
            ),
            true,
            Instant::now(),
        );
    }

    /// The person's box or query chose `refs` (ryueda 19.C): the
    /// selection replaced, added to or taken from, in order, once each.
    pub fn select_refs(&mut self, refs: Vec<String>, mode: Mode) {
        self.described = None;
        match mode {
            Mode::Replace => {
                self.selection.clear();
                for r in refs {
                    if !self.selection.contains(&r) {
                        self.selection.push(r);
                    }
                }
            }
            Mode::Add => {
                for r in refs {
                    if !self.selection.contains(&r) {
                        self.selection.push(r);
                    }
                }
            }
            Mode::Remove => self.selection.retain(|r| !refs.contains(r)),
        }
        self.select.due();
        self.ask_props();
    }

    /// The person began to drag `part` from `press` (sheet millimetres):
    /// it moves with every selected part, or alone, selected, when it
    /// isn't one of them. A sheet that can't be written says why in a
    /// note. Nothing starts while a drop waits for its sheet.
    pub fn start_drag(&mut self, part: &str, press: P) {
        use crate::core::drag::{Drag, Held, part_under};
        if self.drag.is_some() {
            return;
        }
        let Some(sc) = &self.scene else { return };
        let why = if sc.read_only() || self.blink.read_only() || self.peek.is_some() {
            Some("This sheet is read only: parts move on the working sheet")
        } else if self.lost {
            Some("Lost the daemon: parts move once it is found again")
        } else if sc.stale || sc.invalid.is_some() || self.scene_error.is_some() {
            Some("This sheet isn't current: lay it out first (ryueda layout), then drag")
        } else {
            None
        };
        if let Some(why) = why {
            self.toasts.note(why, false, Instant::now());
            return;
        }
        // A selected pin counts as its part.
        let chosen: Vec<String> = self
            .selection
            .iter()
            .filter_map(|r| part_under(sc, r).map(str::to_owned))
            .collect();
        let among = chosen.iter().any(|r| r == part);
        let refs = if among { chosen } else { vec![part.to_owned()] };
        let drag = Drag::of(sc, &refs, press);
        if !among && drag.is_some() {
            self.pick(Some(part.to_owned()), false);
        }
        self.drag = drag.map(Held::new);
    }

    /// Whether parts are being dragged, the button still down.
    pub fn dragging(&self) -> bool {
        self.drag
            .as_ref()
            .is_some_and(|h| h.phase == crate::core::drag::Phase::Moving)
    }

    /// The person let go, `steps` grid steps from the start: one write,
    /// refused by the daemon when the sheet changed since the drag began.
    /// Nothing is written at no offset.
    pub fn drop_drag(&mut self, steps: [i64; 2]) {
        use crate::core::drag::Phase;
        let Some(h) = self.drag.as_mut().filter(|h| h.phase == Phase::Moving) else {
            return;
        };
        let moves = h.drag.moves(steps);
        if moves.is_empty() {
            self.drag = None;
            return;
        }
        let held = self
            .instructions
            .iter()
            .filter(|i| i.state == "held")
            .map(|i| i.id.clone())
            .collect();
        h.phase = Phase::Sent { steps, held };
        let p = json!({
            "block": h.drag.block,
            "moves": moves,
            "expected_revision": h.drag.revision,
            // The window reads none of the answer's fixes, and trying them
            // is near half a drop's time on a large sheet (#2227).
            "skip_fix_trials": true,
        });
        self.send(req("layout.place", p), Why::Drop);
    }

    /// Esc, or the sheet left: the parts go back, the selection stays. A
    /// drop already sent isn't taken back.
    pub fn cancel_drag(&mut self) {
        if self.dragging() {
            self.drag = None;
        }
    }

    /// The daemon took a drop: the preview stays until its sheet comes,
    /// and each lasting instruction the drop broke is named.
    fn dropped(&mut self, v: &Value) {
        use crate::core::drag::Phase;
        let Some(h) = self.drag.as_mut() else { return };
        let Phase::Sent { steps, held } = &h.phase else {
            return;
        };
        let broken: Vec<String> = lists::instructions(v)
            .into_iter()
            .filter(|i| i.state == "not_held" && held.contains(&i.id))
            .map(|i| i.text)
            .collect();
        if h.preview {
            h.phase = Phase::Written {
                steps: *steps,
                revision: v["revision"].clone(),
            };
        } else {
            // Its sheet, or a newer one, is drawn already.
            self.drag = None;
        }
        if !broken.is_empty() {
            self.toasts.note(
                &format!("Moved; no longer held: {}", broken.join("; ")),
                false,
                Instant::now(),
            );
        }
    }

    /// `sc` is about to be shown: a drag goes on over it, or ends.
    fn drag_over(&mut self, sc: &Scene) {
        use crate::core::drag::Arrived;
        match self.drag.as_mut().map(|h| h.arrived(sc)) {
            None | Some(Arrived::Goes) => {}
            Some(Arrived::Over) => self.drag = None,
            Some(Arrived::Changed) => {
                self.drag = None;
                self.toasts.note(
                    "This sheet was changed meanwhile: nothing was moved",
                    false,
                    Instant::now(),
                );
            }
        }
    }

    /// The person's filter, kept in their preferences; a failure to keep
    /// it is a toast, and the filter holds for this window anyway.
    pub fn set_filter(&mut self, f: crate::core::filter::Filter) {
        if let Err(e) = crate::core::prefs::set("ui.select_filter", f.to_json()) {
            self.toasts.note(
                &format!("Selection filter: {}", e.message),
                true,
                Instant::now(),
            );
        }
        self.filter = f;
    }

    /// The person picked `reference` (or nothing): one, or with `add`
    /// added or taken out.
    pub fn pick(&mut self, reference: Option<String>, add: bool) {
        self.described = None;
        match (reference, add) {
            (None, false) => self.selection.clear(),
            (None, true) => {}
            (Some(r), true) => {
                if let Some(i) = self.selection.iter().position(|x| *x == r) {
                    self.selection.remove(i);
                } else {
                    self.selection.push(r);
                }
            }
            (Some(r), false) => self.selection = vec![r],
        }
        self.select.due();
        self.ask_props();
    }

    /// Whether the board held is a revision's (the compare bar on its
    /// revision, or a merge's side peeked): read only, as the sheet is.
    pub fn board_read_only(&self) -> bool {
        self.blink.read_only()
            || self.peek.is_some()
            || self
                .board
                .as_ref()
                .and_then(|b| b.scene.as_ref())
                .is_some_and(|s| s.commit.is_some())
    }

    /// A click on the Board tile: picked on the working board, only
    /// described on a revision's (plan 14.B), never sent as a selection.
    pub fn board_click(&mut self, reference: Option<String>, add: bool) {
        if self.board_read_only() {
            self.describe(reference, false);
        } else {
            self.pick(reference, add);
        }
    }

    /// The person picked a ghost, or something on the revision's sheet:
    /// described in Properties, never sent as a selection.
    pub fn describe(&mut self, reference: Option<String>, ghost: bool) {
        let Some(r) = reference else {
            self.described = None;
            return;
        };
        let kind = self
            .scene
            .as_ref()
            .and_then(|s| {
                s.ghosts
                    .iter()
                    .find(|g| g.reference == r)
                    .map(|g| g.kind.clone())
                    .or_else(|| s.owner(&r).map(|i| s.owners[i].kind.clone()))
            })
            .unwrap_or_default();
        self.props = Some(described(
            &r,
            &kind,
            self.peek
                .as_ref()
                .map(|p| p.side.as_str())
                .or(self.blink.of.as_deref()),
            ghost,
        ))
        .into();
        self.described = Some(r);
    }

    /// The canvas moved its camera.
    pub fn moved(&mut self, cam: Camera) {
        if self.camera != Some(cam) {
            self.camera = Some(cam);
            self.view.due();
        }
    }

    /// The Board tile moved its camera.
    pub fn board_moved(&mut self, cam: Camera) {
        if let Some(b) = self.board.as_mut()
            && b.camera != Some(cam)
        {
            b.camera = Some(cam);
            self.view.due();
        }
    }

    /// What kind of owner a reference is on the shown sheet, or by its
    /// shape.
    pub fn kind_of(&self, reference: &str) -> String {
        // A harness member (plan 18.C): not an owner, but its harness's.
        if reference
            .split_once("/harness:")
            .is_some_and(|(_, rest)| rest.contains('/'))
        {
            return "harness".into();
        }
        if let Some(sc) = &self.scene {
            if sc.pins.iter().any(|p| p.reference == reference) {
                return "pin".into();
            }
            if let Some(i) = sc.owner(reference) {
                return sc.owners[i].kind.clone();
            }
        }
        // From a list: nets are listed by the navigator's net rows.
        let block = reference.split('/').next().unwrap_or_default();
        if self
            .nav
            .nets(block, "")
            .iter()
            .any(|n| n.reference == reference)
        {
            "net"
        } else {
            "component"
        }
        .into()
    }

    fn ask_props(&mut self) {
        let Some(r) = self.selection.last().cloned() else {
            self.props = None.into();
            return;
        };
        if self.board_of(&r).is_some() {
            self.ask_board_props(&r);
            return;
        }
        let kind = self.kind_of(&r);
        let mut props = Properties::new(&r);
        props.rows.push(("Kind".into(), kind.clone()));
        props.title = self
            .scene
            .as_ref()
            .and_then(|sc| sc.name_of(&r))
            .map(str::to_owned);
        self.props = Some(props).into();
        // A label, port flag or rail symbol names its net in the scene;
        // its reference holds IDs (`label:port:<id>@u4/10`), not the net.
        let drawn_net = self
            .scene
            .as_ref()
            .and_then(|sc| sc.owner(&r).and_then(|i| sc.owners[i].net.clone()));
        let subject = match (kind.as_str(), drawn_net) {
            ("label" | "port" | "rail", Some(net)) => Subject::Net(net),
            _ => lists::subject(&r, &kind),
        };
        match subject {
            Subject::Component(c) => {
                self.send(
                    req("component.show", json!({"component": c})),
                    Why::Component(r.clone()),
                );
            }
            Subject::Net(n) => {
                self.send(req("net.show", json!({"net": n})), Why::Net(r.clone()));
            }
            // A harness (plan 18.C): its members, from the scene, each a
            // reference the Properties tile selects (and so lights what
            // carries it).
            Subject::Harness { harness, .. } => {
                let members = self
                    .scene
                    .as_ref()
                    .and_then(|sc| sc.owner(&harness).map(|i| sc.owners[i].members.clone()))
                    .unwrap_or_default();
                if let Some(props) = self.props.as_mut() {
                    props.members = members
                        .into_iter()
                        .map(|m| (m.clone(), format!("{harness}/{m}")))
                        .collect();
                }
            }
            Subject::Other => {}
        }
        if let Some(block) = r.split('/').next() {
            self.send(
                req("layout.instructions", json!({"block": block})),
                Why::PropsInstructions(r.clone()),
            );
        }
    }

    /// Undoes the newest entry that can be, whoever made it: the person
    /// judges what the agent did (design 519, Pointing, not editing).
    /// `undo` without an entry would take only this window's own, and a
    /// window makes none.
    pub fn undo(&mut self) {
        let p = self
            .activity
            .iter()
            .find(|e| e.undo)
            .map_or_else(|| json!({}), |e| json!({"entry": e.seq}));
        self.send(req("undo", p), Why::Write("Undo"));
    }

    /// Whether entry `seq` can still be undone, as far as the activity read
    /// so far says: one it doesn't hold yet can (its toast came first).
    fn can_undo(&self, seq: u64) -> bool {
        self.activity
            .iter()
            .find(|e| e.seq == seq)
            .is_none_or(|e| e.undo)
    }

    /// Whether a toast naming `entries` still has one to undo.
    pub fn can_undo_any(&self, entries: &[u64]) -> bool {
        entries.iter().any(|s| self.can_undo(*s))
    }

    /// Undoes the entries a toast names, newest first, and no other
    /// (#2154): the daemon refuses one whose files changed since.
    pub fn undo_entries(&mut self, entries: &[u64]) {
        for s in entries {
            if self.can_undo(*s) {
                self.send(req("undo", json!({"entry": s})), Why::Write("Undo"));
            }
        }
    }

    /// The entry Undo would take, when it is a resolve: the panel's Undo.
    pub fn last_resolve(&self) -> Option<&Entry> {
        self.activity
            .iter()
            .find(|e| e.undo)
            .filter(|e| e.method == "merge.resolve")
    }

    /// Redoes the newest undo not redone yet.
    pub fn redo(&mut self) {
        let p = self
            .activity
            .iter()
            .find(|e| e.redo)
            .map_or_else(|| json!({}), |e| json!({"entry": e.seq}));
        self.send(req("redo", p), Why::Write("Redo"));
    }

    pub fn run_check(&mut self) {
        self.checked = Some(false);
        self.send_aside(req("check", json!({"offline": true})), Why::Check);
    }

    /// Follows `who` (or stops): their sheet and camera as they move.
    pub fn follow(&mut self, who: Option<String>) {
        self.following = who;
        if let Some(p) = self
            .following
            .clone()
            .and_then(|id| self.people.get(&id).map(|p| p.view.clone()))
        {
            self.adopt(&p);
        }
    }

    /// The window's theme; the scene is asked again in it.
    pub fn set_dark(&mut self, dark: bool) {
        if self.dark != dark {
            self.dark = dark;
            self.flash.clear();
            self.ask_scene();
            self.ask_other_sheets();
            // The Library tile's symbol is drawn in the theme's colours
            // too (#1968).
            if let Some(s) = self.library.page.symbol_of.clone() {
                self.ask_library_symbol(&s);
            }
        }
    }

    /// Takes every event that has arrived; whether any did.
    pub fn pump(&mut self) -> bool {
        let mut any = false;
        while let Some(e) = self.link.try_event() {
            self.handle(e);
            any = true;
        }
        any
    }

    /// A label's or port flag's link: the next sheet (in canvas order,
    /// after this one) that draws its net, framing the net there.
    pub fn follow_link(&mut self, net: &str) {
        let (Some(block), Some(here)) = (self.shown.block.clone(), self.shown.sheet.clone()) else {
            return;
        };
        let reach = self.nav.reach(&block, net);
        let sheets: Vec<String> = self
            .nav
            .sheets(&block)
            .iter()
            .map(|(s, _)| s.clone())
            .collect();
        let at = sheets.iter().position(|s| *s == here).unwrap_or(0);
        let next = (1..=sheets.len())
            .map(|k| &sheets[(at + k) % sheets.len()])
            .find(|s| **s != here && reach.contains(s));
        if let Some(s) = next.cloned() {
            self.frame_ref = Some(net.to_owned());
            let layer = self.shown.layer.clone();
            self.show(Some(block), Some(s), layer);
        }
    }

    /// Waits up to `timeout` for `done`, taking events: for tests and
    /// `--smoke`.
    pub fn wait_until(&mut self, timeout: Duration, mut done: impl FnMut(&Window) -> bool) -> bool {
        let end = Instant::now() + timeout;
        while !done(self) {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            match self.link.wait_event(left.min(Duration::from_millis(50))) {
                Some(e) => self.handle(e),
                None => {
                    self.tick(Instant::now());
                }
            }
        }
        true
    }

    /// Whether nothing is waiting on the daemon.
    pub fn idle(&self) -> bool {
        self.pending.values().all(|w| {
            matches!(
                w,
                Why::OtherSheet | Why::Check | Why::Changes { .. } | Why::History
            )
        })
    }

    fn handle(&mut self, e: Event) {
        match e {
            Event::Answer { ticket, answer } => {
                match self.pending.remove(&ticket) {
                    // Its planes come as bytes.
                    Some(Why::Board(id)) => self.board_answered(&id, answer),
                    // So does an export's file.
                    Some(Why::DocExport(path)) => self.document_exported(&path, answer),
                    // And a model's mesh (ryueda 19.F).
                    Some(Why::ModelMesh(key)) => self.mesh_answered(&key, answer),
                    Some(Why::Model3d(id)) => self.model3d_answered(&id, answer),
                    Some(why) => self.answered(why, result(answer)),
                    None => {}
                }
            }
            Event::Note { method, params } => self.noted(&method, &params),
            Event::Progress { .. } => {}
            Event::Lost if !self.lost => {
                self.lost = true;
                self.pending.clear();
                self.drag = None;
                // What was asked is gone with the link.
                self.changes_asked = false;
                self.toasts.lost(Instant::now());
                self.retry = Some(Retry {
                    at: Instant::now() + RETRY_FIRST,
                    delay: RETRY_FIRST,
                    trying: None,
                });
            }
            Event::Lost => {}
        }
    }

    fn answered(&mut self, why: Why, a: Result<Value>) {
        if let Why::Board(id) = &why {
            self.board_answered(id, a.map(Answer::json));
            return;
        }
        if let Why::Model3d(id) = &why {
            self.model3d_answered(id, a.map(Answer::json));
            return;
        }
        let now = Instant::now();
        let v = match a {
            Ok(v) => v,
            Err(e) => {
                match why {
                    Why::Scene => {
                        // Several designs and none chosen yet (#1440): open
                        // on the first the refusal names, by ID, rather
                        // than show "name one".
                        let first = (self.shown.design.is_none() && e.code == Code::InvalidParam)
                            .then(|| e.details["designs"][0].as_str().map(str::to_owned))
                            .flatten();
                        if let Some(first) = first {
                            self.shown.design = Some(first);
                            self.ask_scene();
                            return;
                        }
                        self.unloaded = crate::core::merge::manifest_record(&e);
                        self.scene_error = Some(e);
                        self.drag = None;
                    }
                    Why::Drop => {
                        self.drag = None;
                        self.toasts.error("Move", &e, 0, now);
                    }
                    Why::Write(title) | Why::Comment(title) => self.toasts.error(title, &e, 0, now),
                    Why::BoardRules => self.rules.error = Some(e),
                    Why::RulesPreview(_) => self.rules.preview = None,
                    Why::LintPreview => self.rules.lint_preview = None,
                    // What is being typed, refused: said, and still
                    // editable (`0` is the first key of `0.9mm`).
                    Why::Stackup { proposed: true } => {
                        if self.stackup.dirty() {
                            self.stackup.fault = Some(e.message);
                        }
                    }
                    Why::Stackup { proposed: false } => self.stackup.error = Some(e),
                    Why::StackupApply => self.toasts.error("Stackup", &e, 0, now),
                    Why::PresetPreview | Why::PresetApply => {
                        self.toasts.error("Change preset", &e, 0, now)
                    }
                    Why::RulesWrite(title) => self.toasts.error(title, &e, 0, now),
                    Why::Explain => self.toasts.error("Why?", &e, 0, now),
                    Why::DocShow(b, d) | Why::DocLint(b, d)
                        if self.documents.board.as_deref() == Some(b.as_str())
                            && self.documents.chosen.as_deref() == Some(d.as_str()) =>
                    {
                        self.documents.error = Some(e);
                    }
                    // Said, not taken for a board with no documents.
                    Why::DocList(b) if self.documents.board.as_deref() == Some(b.as_str()) => {
                        self.documents.error = Some(e);
                    }
                    Why::LibList => self.library.error = Some(e),
                    // A search that fails narrows to nothing, and says why.
                    Why::LibSearch(a) if self.library.searched.as_ref() == Some(&a) => {
                        self.library.found = Some(Default::default());
                        self.library.page.error = Some(e);
                    }
                    Why::LibShow(r) | Why::LibSymbol(r) | Why::LibFootprint(r)
                        if self.library.page.reference == r =>
                    {
                        self.library.page.error = Some(e);
                    }
                    Why::DocEdit(title) => {
                        self.documents.saving = false;
                        self.documents.added_from = None;
                        self.toasts.error(title, &e, 0, now);
                        // Moved meanwhile: what is shown is read again.
                        if e.code == Code::Conflict {
                            self.ask_documents();
                        }
                    }
                    Why::Find(t) => self.find.answered(&t, Err(e)),
                    Why::FindSelect => self.toasts.error("Find", &e, 0, now),
                    Why::Act => self.chain_refused(&e),
                    Why::GoTo(_) => self.toasts.error("Show", &e, 0, now),
                    Why::Check => self.checked = None,
                    Why::Changes { .. } => self.changes_read(),
                    Why::History => {
                        self.history =
                            Some(History::failed(&crate::core::scene::code_word(e.code))).into();
                    }
                    Why::MergeStatus => {
                        self.merge_now(Merge::answered(self.merge.as_ref(), Err(e)));
                    }
                    Why::Resolve(ids) => {
                        self.toasts.error("Resolve", &e, 0, now);
                        self.merge_now(Merge::resolved(self.merge.as_ref(), ids, Err(e)));
                        self.ask_merge();
                        self.revisions_due = true;
                        self.send(req("project.info", json!({})), Why::ProjectInfo);
                    }
                    Why::ProjectInfo => self.revisions_read(),
                    Why::Netlist(d) => self.nav.netlist_refused(&d, &e.message),
                    Why::BoardMeasure { of, from } => {
                        if let Some(p) = self.props.as_mut().filter(|p| p.reference == of) {
                            p.rows.push(("Measured to".into(), from));
                            p.rows.push(("Distance".into(), e.message));
                        }
                    }
                    _ => {}
                }
                return;
            }
        };
        match why {
            Why::Scene => {
                let Some(sc) = Scene::from_json(&v) else {
                    return;
                };
                self.scene_error = None;
                if std::mem::take(&mut self.unloaded) {
                    // The manifest was settled: the project opens.
                    self.scene = None;
                    self.ask_all();
                }
                let moved = self.scene.as_ref().is_none_or(|o| o.block != sc.block);
                let refit = (self.refit.as_ref()).is_some_and(|(block, sheet)| {
                    *block == sc.block && sheet.as_ref().is_none_or(|s| *s == sc.sheet)
                });
                if refit {
                    self.refit = None;
                    self.camera = None;
                }
                if self.flash_on {
                    self.flash.arrived(self.scene.as_ref(), &sc, now);
                }
                self.nav.scene(&sc);
                self.findings.sheet(&sc.findings);
                let wanted: Vec<String> = self
                    .frame_ref
                    .take()
                    .into_iter()
                    .chain(std::mem::take(&mut self.frame_refs))
                    .collect();
                if !wanted.is_empty() {
                    let hit = |r: &str| wanted.iter().any(|w| w == r);
                    let boxes = sc
                        .owners
                        .iter()
                        .filter(|o| hit(&o.reference) || o.net.as_deref().is_some_and(hit))
                        .filter_map(|o| o.boxed)
                        .chain(
                            sc.ghosts
                                .iter()
                                .filter(|g| hit(&g.reference))
                                .filter_map(|g| g.boxed),
                        );
                    self.frame = boxes.reduce(|a, b| {
                        [
                            [a[0][0].min(b[0][0]), a[0][1].min(b[0][1])],
                            [a[1][0].max(b[1][0]), a[1][1].max(b[1][1])],
                        ]
                    });
                }
                if self.shown.design.is_none() {
                    self.shown.design = sc.design.clone();
                }
                self.shown.block = Some(sc.block.clone());
                self.shown.sheet = Some(sc.sheet.clone());
                let block = sc.block.clone();
                // The compared commit (#1106), from a compare scene or the
                // revision's; never from a side shown mid-merge.
                if self.peek.is_none()
                    && let Some(c) = sc
                        .against
                        .as_ref()
                        .map(|a| a.commit.clone())
                        .filter(|c| !c.is_empty())
                        .or_else(|| sc.commit.clone())
                {
                    self.blink.commit = Some(c);
                }
                self.drag_over(&sc);
                self.scene = Some(sc);
                self.view.due();
                self.ask_other_sheets();
                if moved {
                    self.send(
                        req("layout.instructions", json!({"block": block})),
                        Why::Instructions(block.clone()),
                    );
                    self.send(req("block.show", json!({"block": block})), Why::Block);
                }
            }
            Why::OtherSheet => {
                if let Some(sc) = Scene::from_json(&v) {
                    self.nav.scene(&sc);
                }
            }
            Why::Designs => {
                self.nav.designs(&v);
                let ids: Vec<String> = self.nav.design_ids().map(str::to_owned).collect();
                for d in ids {
                    self.send(
                        req("netlist", json!({"design": d})),
                        Why::Netlist(d.clone()),
                    );
                }
                // The roots design.list names: the tree grows even when
                // a netlist is refused (#1103).
                self.ask_blocks();
            }
            Why::Netlist(d) => {
                self.nav.netlist(&d, &v);
                self.ask_blocks();
            }
            Why::Libcomps => self.nav.libcomps(&v),
            Why::Boards => self.nav.boards(&v),
            // Answered above.
            Why::Board(_) => {}
            Why::Block => {
                self.nav.block(&v);
                self.ask_blocks();
            }
            Why::Rules => {
                self.findings.rules(&v);
                self.rules.lint = Some(v);
            }
            Why::Erc => {
                self.findings.erc(&v);
                self.rules.read_erc(&v);
            }
            Why::Check => {
                self.findings.check(&v);
                self.checked = Some(true);
            }
            Why::Instructions(b) => {
                if self.shown.block.as_deref() == Some(b.as_str()) {
                    self.instructions = lists::instructions(&v).into();
                }
            }
            Why::Drop => self.dropped(&v),
            Why::Activity => self.activity = lists::activity(&v).into(),
            Why::Comments => self.comments.read(&v),
            Why::BoardRules => {
                self.rules.read(&v);
                if let Some(name) = v["rules"]["preset"].as_str() {
                    self.send(req("preset.show", json!({"name": name})), Why::PresetShow);
                }
            }
            Why::PresetShow => self.rules.preset = Some(v),
            Why::LintPreview => self.rules.lint_preview = Some(v),
            Why::Stackup { .. } => self.stackup.read(&v),
            Why::StackupApply | Why::PresetApply => {
                // Back to the board's last answer, so the one asked next
                // replaces every field with what the board now holds.
                self.stackup.revert();
                self.stackup.preset_to = None;
                self.stackup.preset_preview = None;
                self.ask_stackup();
                if self.rules.show.is_some() {
                    self.ask_rules();
                }
            }
            Why::PresetPreview => self.stackup.preset_preview = Some(v),
            Why::Presets => {
                self.presets = v["presets"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| p["name"].as_str().or(p.as_str()).map(str::to_owned))
                    .collect();
            }
            Why::RuleKinds => self.rules.read_kinds(&v),
            Why::Classes => self.rules.read_classes(&v),
            Why::RulesPreview(asked) => self.rules.previewed(asked, &v),
            Why::RulesWrite(_) => {
                self.rules.edits.clear();
                self.rules.preview = None;
                self.rules.lint_preview = None;
                self.rules.fields.clear();
                self.ask_rules();
                self.send(req("lint.get", json!({})), Why::Rules);
            }
            Why::Explain => self.rules.explained = Some(v),
            Why::DocList(b) if self.documents.board.as_deref() == Some(b.as_str()) => {
                let was = self.documents.chosen.clone();
                self.documents.listed(&v);
                if self.documents.chosen != was {
                    self.ask_document();
                }
            }
            Why::DocShow(b, d)
                if self.documents.board.as_deref() == Some(b.as_str())
                    && self.documents.chosen.as_deref() == Some(d.as_str()) =>
            {
                self.documents.shown(&v);
            }
            Why::DocLint(b, d)
                if self.documents.board.as_deref() == Some(b.as_str())
                    && self.documents.chosen.as_deref() == Some(d.as_str()) =>
            {
                let (found, scores) = crate::core::documents::findings(&v, &d);
                self.documents.findings = found.into();
                self.documents.scores = scores;
            }
            Why::DocEdit(_) => {
                self.documents.saving = false;
                self.ask_documents();
            }
            // For a board or document no longer shown.
            Why::DocList(_) | Why::DocShow(..) | Why::DocLint(..) => {}
            Why::LibList => {
                self.library.listed(&v);
                for (alias, kind) in self.library.unlisted() {
                    let p = if alias == "self" {
                        json!({})
                    } else {
                        json!({"library": alias})
                    };
                    self.send(req(kind.list().0, p), Why::LibRows(alias, kind));
                }
            }
            Why::LibRows(alias, kind) => self.library.rows_of(&alias, kind, &v),
            Why::LibSearch(a) if self.library.searched.as_ref() == Some(&a) => {
                self.library.found = Some(crate::core::library::found(&v));
            }
            Why::LibShow(r) if self.library.page.reference == r => {
                // This project's own component may be a released part.
                if let ["lib", "self", "libcomp", id] = r.split('/').collect::<Vec<_>>()[..] {
                    self.send(
                        req("release.list", json!({"part": id})),
                        Why::LibRelease(r.clone()),
                    );
                }
                self.library.page.show = Some(v);
                let (symbol, footprint) = self.library.page.parts();
                if let Some(s) = symbol {
                    self.ask_library_symbol(&s);
                }
                if let Some(f) = footprint {
                    self.ask_library_footprint(&f);
                }
            }
            Why::LibSymbol(r)
                if self.library.page.reference == r
                    || self.library.page.parts().0.as_deref() == Some(r.as_str()) =>
            {
                self.library.page.symbol = crate::core::scene::Scene::from_json(&v);
                self.library.page.symbol_of = Some(r);
            }
            Why::LibFootprint(r)
                if self.library.page.reference == r
                    || self.library.page.parts().1.as_deref() == Some(r.as_str()) =>
            {
                self.library.page.facts = crate::core::library::Facts::of(&v);
                match crate::core::board::Board::from_json(&v) {
                    Ok(b) => {
                        self.library.page.footprint = Some(b);
                        self.library.page.footprint_of = Some(r);
                    }
                    Err(m) => {
                        self.library.page.error =
                            Some(ryu_doc::error::Error::new(Code::Internal, m));
                    }
                }
            }
            Why::LibRelease(r) if self.library.page.reference == r => {
                self.library.page.release = crate::core::library::release_of(&v);
            }
            // For a search or an object no longer the tile's.
            Why::LibSearch(_)
            | Why::LibShow(_)
            | Why::LibSymbol(_)
            | Why::LibFootprint(_)
            | Why::LibRelease(_) => {}
            // `handle` wrote it, with its bytes.
            Why::DocExport(_) | Why::Model3d(_) | Why::ModelMesh(_) => {}
            Why::LintRules => self.lint_rules.set(&v),
            Why::Comment(title) => {
                // Posted: the draft goes and the new comment is chosen.
                if title == "Comment" {
                    self.comments.draft = None;
                    if let Some(id) = v["comment"].as_str() {
                        self.comments.chosen = Some(id.to_owned());
                    }
                }
                self.ask_comments();
            }
            Why::Component(r) => {
                if let Some(p) = self.props.as_mut().filter(|p| p.reference == r) {
                    p.component(&v);
                    if let Some(l) = lists::libcomp_of(&v) {
                        self.send(req("libcomp.show", json!({"libcomp": l})), Why::Libcomp(r));
                    }
                }
            }
            Why::Libcomp(r) => {
                if let Some(p) = self.props.as_mut().filter(|p| p.reference == r) {
                    p.libcomp(&v);
                }
            }
            Why::Net(r) => {
                if let Some(p) = self.props.as_mut().filter(|p| p.reference == r) {
                    p.net(&v);
                }
            }
            Why::PropsInstructions(r) => {
                if let Some(p) = self.props.as_mut().filter(|p| p.reference == r) {
                    p.instructions(&v);
                }
            }
            Why::BoardShow(r) => {
                if let Some(p) = self.props.as_mut().filter(|p| p.reference == r) {
                    let scene = self
                        .board
                        .as_ref()
                        .filter(|b| v["reference"].as_str() == Some(&format!("board/{}", b.id)))
                        .and_then(|b| b.scene.as_ref());
                    p.board_owner(
                        &v,
                        scene.and_then(|s| s.owners.get(&r)),
                        scene.map_or(&[][..], |s| &s.findings[..]),
                    );
                }
            }
            Why::BoardMeasure { of, from } => {
                if let Some(p) = self.props.as_mut().filter(|p| p.reference == of) {
                    p.measured(&from, &v);
                }
            }
            Why::People => self.people.reset(&v["participants"]),
            Why::GoTo(r) => {
                // The session selected it with the show: the window takes
                // the same, as the participant's view may not have moved.
                if self.selection != [r.as_str()] {
                    self.selection = vec![r];
                    self.ask_props();
                }
                self.landed(&v["view"]);
            }
            Why::History => self.history = Some(History::read(&v)).into(),
            Why::Changes { rev, part } => {
                if let Some(c) = self.changes.as_mut().filter(|c| c.rev == rev) {
                    match part {
                        ChangesPart::Layout => c.layout(&v),
                        ChangesPart::Netlist => c.netlist(&v),
                        ChangesPart::Boards => c.boards(&v),
                    }
                }
                self.changes_read();
            }
            Why::CompareGet => {
                let commit = v["compare"]["commit"].as_str().map(str::to_owned);
                let drawn = self.scene.as_ref().and_then(|s| {
                    s.against
                        .as_ref()
                        .map(|a| a.commit.clone())
                        .or_else(|| s.commit.clone())
                });
                if commit.is_some() && drawn.is_some() && commit != drawn {
                    self.compare_moved();
                }
            }
            Why::MergeStatus => self.merge_now(Merge::answered(self.merge.as_ref(), Ok(v))),
            Why::ProjectInfo => {
                if let Ok(u) = serde_json::from_value(v["default_unit"].clone()) {
                    self.unit = u;
                }
                self.revisions = Revisions::read(&v);
                self.revisions_read();
            }
            Why::Resolve(ids) => {
                self.merge_now(Merge::resolved(self.merge.as_ref(), ids, Ok(v)));
                self.revisions_due = true;
                self.send(req("project.info", json!({})), Why::ProjectInfo);
                if self.unloaded {
                    // The manifest may be settled: try the project again.
                    self.ask_scene();
                }
            }
            Why::Write(_) | Why::Quiet => {}
            Why::Find(t) => self.find.answered(&t, Ok(v)),
            Why::FindSelect => {
                // The daemon set it: kept, not sent again.
                self.selection = v["selection"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|r| r.as_str().map(str::to_owned))
                            .collect()
                    })
                    .unwrap_or_default();
                self.described = None;
                self.ask_props();
            }
            Why::Act => self.chain_answered(&v),
        }
    }

    fn ask_blocks(&mut self) {
        if self.pending.values().any(|w| matches!(w, Why::Block)) {
            return;
        }
        for b in self.nav.wanted_blocks() {
            self.send(req("block.show", json!({"block": b})), Why::Block);
        }
    }

    fn noted(&mut self, method: &str, params: &Value) {
        let now = Instant::now();
        match method {
            "project.changed" => {
                let changed = &params["changed"];
                // The shown board's scene first: the daemon answers a
                // window's requests in order, and the others (the ERC, the
                // design list) cost a scale design's write 180 ms before
                // its board was redrawn (ryueda 14.A's bar).
                if let Some(id) = self.board.as_ref().map(|b| format!("board/{}", b.id))
                    && changed
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|k| k.as_str() == Some(id.as_str()))
                {
                    self.board_moved_to(params["revisions"][&id].as_str());
                }
                if self.scene.as_ref().is_some_and(|s| s.moved_by(changed)) {
                    self.ask_scene();
                }
                // The 3D tile, since its token: a write that moved no
                // finding sends no `board.checked`, and a footprint or
                // model changed in a library moves the board's parts too.
                // An unchanged board answers its meshes alone.
                self.ask_model3d();
                // The Documents tile's board: its documents read again.
                if let Some(id) = self.documents.board.as_ref().map(|b| format!("board/{b}"))
                    && changed
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|k| k.as_str() == Some(id.as_str()))
                {
                    self.ask_documents();
                }
                self.send(req("design.list", json!({})), Why::Designs);
                self.send(req("erc", json!({})), Why::Erc);
                self.send(req("project.info", json!({})), Why::ProjectInfo);
                // Pins follow what moved (ryueda 19.A).
                if !self.comments.list.is_empty() {
                    self.ask_comments();
                }
                // The rules by layer, and their findings (ryueda 18.D).
                if crate::core::lintrules::moved_by(changed) {
                    self.ask_lint_rules();
                }
                if self.blink.of.is_some() {
                    self.ask_changes();
                }
                self.ask_history();
                if let Some(b) = self.shown.block.clone() {
                    self.send(
                        req("layout.instructions", json!({"block": b})),
                        Why::Instructions(b),
                    );
                }
                if changed
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|k| k.as_str().is_some_and(|k| k.starts_with("lib/")))
                {
                    self.send(req("libcomp.list", json!({})), Why::Libcomps);
                    self.library_search_again();
                }
                if changed
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|k| k.as_str().is_some_and(|k| k.starts_with("board/")))
                {
                    self.send(req("board.list", json!({})), Why::Boards);
                }
                // The Rules and Stackup tiles follow what moved (ryueda 19.D).
                if self.rules.show.is_some() {
                    self.ask_rules();
                }
                if self.stackup.answer.is_some() {
                    self.ask_stackup();
                }
            }
            "participant.changed" => {
                let me = self.me().to_owned();
                let before = self.people.get(&me).map(|p| p.view.clone());
                self.people.changed(params);
                let compare = self.people.get(&me).and_then(|p| p.view.compare.clone());
                if self.blink.follow(compare.as_deref()) {
                    self.compare_polled = None;
                    self.compare_moved();
                }
                if let Some(mine) = self.people.get(&me).map(|p| p.view.clone())
                    && self
                        .sent
                        .adopts(before.as_ref(), &mine, &me, self.follow_shows)
                {
                    let selection = self
                        .people
                        .get(&me)
                        .map(|p| p.selection.clone())
                        .unwrap_or_default();
                    self.adopt(&mine);
                    self.selection = selection;
                    self.ask_props();
                }
                if let Some(f) = self.following.clone() {
                    match self.people.get(&f).map(|p| p.view.clone()) {
                        Some(v) => self.adopt(&v),
                        None => self.following = None,
                    }
                }
            }
            "activity.appended" => {
                let me = self.me().to_owned();
                self.toasts.activity(params, &me, now);
                self.send(
                    req("activity.log", json!({"limit": ACTIVITY})),
                    Why::Activity,
                );
            }
            "merge.changed" => {
                self.merge_now(Merge::noted(self.merge.as_ref(), params));
            }
            "board.checked" => {
                self.model3d_checked(params);
                self.board_checked(params);
            }
            "model3d.meshed" => self.model3d_meshed(params),
            "comment.changed" => {
                let me = self.my_name();
                let id = params["comment"].as_str().unwrap_or_default().to_owned();
                if let Some((who, text)) =
                    crate::core::comments::toast_of(params, self.comments.get(&id), &me)
                {
                    let detail = self
                        .comments
                        .get(&id)
                        .map(|c| c.text.clone())
                        .unwrap_or_default();
                    self.toasts.annotation(&who, true, &text, &detail, &id, now);
                }
                self.ask_comments();
            }
            "resync" => {
                self.send(req("participant.list", json!({})), Why::People);
                self.ask_all();
            }
            _ => {}
        }
    }

    /// `board.checked`: for the board shown, its findings moved by the
    /// delta (the overlays cut again) and its scene asked, which brings
    /// their places; an error greys the tile with it. Another board's is
    /// read when that board is opened.
    fn board_checked(&mut self, params: &Value) {
        let Some(b) = self.board.as_mut().filter(|b| {
            params["board"]
                .as_str()
                .and_then(|k| k.strip_prefix("board/"))
                == Some(b.id.as_str())
        }) else {
            return;
        };
        if !params["error"].is_null() {
            b.error = Some(
                serde_json::from_value(params["error"].clone())
                    .unwrap_or_else(|_| Error::new(Code::Daemon, params["error"].to_string())),
            );
            return;
        }
        if let Some(scene) = b.scene.as_mut() {
            scene.checked(&params["delta"]);
            scene.linted(&params["lint"]);
            if let Some(cut) = b.cut.as_mut() {
                cut.overlays = crate::core::board::overlays(scene);
            }
        }
        self.board_moved_to(params["revision"].as_str());
    }

    /// Adopts where the window's own Go to landed, from its answer. The
    /// view is one the window has now, so the session's word of it, which
    /// can come before or after, moves nothing more; and the echoes of
    /// what it sent before the Go to stay echoes (#2543).
    fn landed(&mut self, view: &Value) {
        if !view.is_object() {
            return;
        }
        use ryu_app::people::View;
        let v = SheetView::from_json(view);
        self.adopt(&v);
        self.sent.set(v);
    }

    /// Takes `v`'s sheet and camera, and its board when it shows one:
    /// that board, side and camera, the Board tile opened.
    fn adopt(&mut self, v: &SheetView) {
        if let Some(b) = &v.board {
            if self.board.as_ref().is_none_or(|s| s.id != b.id) {
                self.show_board(&b.id);
            }
            if let Some(s) = self.board.as_mut() {
                s.side = b.side;
                if let Some(c) = b.camera {
                    s.camera = Some(from_nm(c));
                }
            }
            self.front_board();
            self.board_active = true;
        } else if v.block.is_some() {
            // In front of the Board tile, as a board comes to the front
            // (#2160).
            self.front_sheet();
            self.board_active = false;
        }
        if v.block.is_none() {
            return;
        }
        let place_moved = self.shown.block != v.block
            || self.shown.sheet != v.sheet
            || self.shown.layer != v.layer;
        self.shown.design = v.design.clone().or(self.shown.design.take());
        self.shown.block = v.block.clone();
        self.shown.sheet = v.sheet.clone();
        self.shown.layer = v.layer.clone();
        self.camera = v.camera.map(from_nm);
        self.refit = None;
        if place_moved {
            self.ask_scene();
        }
    }

    /// Sends what is due, expires toasts and flashes, and reconnects a
    /// lost link. Returns how soon it needs calling again, if it does.
    pub fn tick(&mut self, now: Instant) -> Option<Duration> {
        self.toasts.expire(now);
        self.flash.expire(now);
        if self.lost {
            self.reconnect(now);
            return Some(
                self.retry
                    .as_ref()
                    .map_or(RETRY_FIRST, |r| r.at.saturating_duration_since(now)),
            );
        }
        if self.blink.of.is_some()
            && self
                .compare_polled
                .is_none_or(|t| now.saturating_duration_since(t) >= COMPARE_EVERY)
        {
            self.compare_polled = Some(now);
            let me = self.me().to_owned();
            self.send(
                req("compare.get", json!({"participant": me})),
                Why::CompareGet,
            );
        }
        if self.unloaded
            && self
                .merge_polled
                .is_none_or(|t| now.saturating_duration_since(t) >= COMPARE_EVERY)
        {
            // No session publishes while the project doesn't open.
            self.merge_polled = Some(now);
            self.ask_merge();
            self.ask_scene();
        }
        if self.select.ready(now) {
            let refs = self.selection.clone();
            self.send(req("selection.set", json!({"refs": refs})), Why::Quiet);
        }
        if self.find.is_open()
            && let Some(text) = self.find.ask()
            && let Some(mut params) = self.query_scope()
        {
            params["query"] = json!(text);
            self.send(req("query", params), Why::Find(text));
        }
        if self.view.ready(now) && self.following.is_none() {
            let v = self.view_now();
            let mut p = json!({});
            if let Some(b) = &v.board {
                p["board"] = json!({"id": b.id, "side": b.side.name(), "layers": b.layers});
                if let Some(l) = &b.layer {
                    p["board"]["layer"] = json!(l);
                }
                if let Some((centre, zoom)) = b.camera {
                    p["board"]["camera"] = json!({"centre_nm": centre, "zoom_nm_per_pt": zoom});
                }
                self.sent.set(v);
                self.send(req("view.set", p), Why::Quiet);
            } else {
                for (k, x) in [
                    ("design", &v.design),
                    ("block", &v.block),
                    ("sheet", &v.sheet),
                    ("layer", &v.layer),
                ] {
                    if let Some(x) = x {
                        p[k] = json!(x);
                    }
                }
                if let Some(c) = &self.camera {
                    p["camera"] = to_nm(c);
                }
                self.sent.set(v);
                self.send(req("view.set", p), Why::Quiet);
            }
        }
        if self.rules_due.is_some_and(|t| now >= t) {
            self.rules_due = None;
            let asked = self.rules.edits.clone();
            if let Some((method, p)) = self.rules.writes(true) {
                self.send_call(call(method, p), Why::RulesPreview(asked));
            }
        }
        if self.stackup_due.is_some_and(|t| now >= t) {
            self.stackup_due = None;
            self.ask_stackup();
        }
        if self.lint_due.as_ref().is_some_and(|(t, _)| now >= *t)
            && let Some((_, mut p)) = self.lint_due.take()
        {
            p["dry_run"] = json!(true);
            self.send_call(call("lint.configure", p), Why::LintPreview);
        }
        let rules = self
            .rules_due
            .into_iter()
            .chain(self.lint_due.as_ref().map(|(t, _)| *t))
            .chain(self.stackup_due)
            .min()
            .map(|t| t.saturating_duration_since(now));
        let flash = self.flash.due().then_some(Duration::from_millis(33));
        let compare = self.blink.of.as_ref().map(|_| COMPARE_EVERY);
        let unloaded = self.unloaded.then_some(COMPARE_EVERY);
        [
            self.select.wait(now),
            self.view.wait(now),
            flash,
            compare,
            unloaded,
            rules,
        ]
        .into_iter()
        .flatten()
        .min()
    }

    fn view_now(&self) -> SheetView {
        let nm = |c: &Camera| {
            let v = to_nm(c);
            (
                [
                    v["centre_nm"][0].as_i64().unwrap_or(0),
                    v["centre_nm"][1].as_i64().unwrap_or(0),
                ],
                v["zoom_nm_per_pt"].as_i64().unwrap_or(1),
            )
        };
        let board = self
            .board
            .as_ref()
            .filter(|_| self.board_active)
            .map(|b| BoardView {
                id: b.id.clone(),
                side: b.side,
                layers: match &b.scene {
                    Some(sc) if !b.layers.is_preset() => b
                        .layers
                        .visible(sc, b.side)
                        .into_iter()
                        .map(|l| l.name.clone())
                        .collect(),
                    _ => Vec::new(),
                },
                layer: b
                    .scene
                    .as_ref()
                    .and_then(|sc| b.layers.current(sc, b.side))
                    .map(str::to_owned),
                camera: b.camera.as_ref().map(nm),
            });
        SheetView {
            design: self.shown.design.clone(),
            block: self.shown.block.clone(),
            sheet: self.shown.sheet.clone(),
            layer: self.shown.layer.clone(),
            camera: self.camera.as_ref().map(nm),
            shown_by: Some(self.me().to_owned()),
            compare: self.blink.of.clone(),
            board,
        }
    }

    fn reconnect(&mut self, now: Instant) {
        let Some(retry) = &mut self.retry else { return };
        if let Some(rx) = &retry.trying {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(Ok(link)) => {
                    self.retry = None;
                    self.reconnected(link);
                    return;
                }
                Ok(Err(e)) => self.lost_why = Some(e),
                Err(TryRecvError::Disconnected) => {}
            }
            retry.trying = None;
            retry.at = now + retry.delay;
            retry.delay = (retry.delay * 2).min(RETRY_MAX);
            return;
        }
        if now < retry.at {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let (root, daemon, name, wake) = (
            self.root.clone(),
            self.daemon.clone(),
            self.name.clone(),
            self.wake.clone(),
        );
        std::thread::spawn(move || {
            let _ = tx.send(Link::open(&root, &daemon, &name, wake.clone()));
            wake();
        });
        retry.trying = Some(rx);
    }

    fn reconnected(&mut self, link: Link) {
        self.people.reset(&link.session["participants"]);
        self.link = link;
        self.lost = false;
        self.lost_why = None;
        self.toasts.found(Instant::now());
        self.select.due();
        self.select.reset();
        self.view.due();
        self.view.reset();
        // Another daemon's meshes are its own, and what was asked whole or
        // told meanwhile went with the link.
        self.view3d.whole = true;
        // Nothing asked while there was no link is ever answered.
        self.pending.clear();
        self.documents.saving = false;
        self.changes_asked = false;
        self.changes_again = false;
        self.ask_all();
        // The compare comes back the same and the documents aren't asked
        // with the rest, so nothing else would read either again.
        if self.blink.of.is_some() {
            self.ask_changes();
        }
        self.ask_documents();
        // A new session doesn't know this window's compare: tell it again.
        if let Some(r) = self.blink.of.clone() {
            self.set_compare(Some(r));
        }
    }
}

/// What Properties shows for a pick that isn't selected (plan 13.A): a
/// ghost (`ghost`, removed in working) or a pick on the revision's sheet
/// (`rev`), its reference and kind.
pub fn described(reference: &str, kind: &str, rev: Option<&str>, ghost: bool) -> Properties {
    let mut p = Properties::new(reference);
    p.rows.push(("Kind".into(), kind.into()));
    let status = if ghost {
        "removed in working".to_owned()
    } else {
        format!("at {}, read only", rev.unwrap_or("the revision"))
    };
    p.rows.push(("Status".into(), status));
    p
}

/// What `scene` is asked for the shown sheet: its design, block, sheet
/// and layer, the theme, and the blink's compare or revision.
pub fn scene_params(shown: &Shown, dark: bool, blink: &Blink, sheet: Option<&str>) -> Value {
    let mut p = json!({"theme": if dark { "dark" } else { "light" }});
    for (k, v) in [
        ("design", shown.design.as_deref()),
        ("block", shown.block.as_deref()),
        ("sheet", sheet),
        ("layer", shown.layer.as_deref()),
    ] {
        if let Some(v) = v {
            p[k] = json!(v);
        }
    }
    match blink.ask() {
        Ask::Plain => {}
        Ask::Compare(r) => p["compare"] = json!(r),
        Ask::Rev(r) => p["rev"] = json!(r),
    }
    p
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ryu_session::job::Ask;
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    /// A request a test's window sent, as the daemon would read it.
    #[derive(Clone, Debug)]
    pub struct Asked {
        pub method: String,
        pub params: Value,
    }

    type Queue = Receiver<(u64, Call, Ask)>;

    /// A detached link's two queues, and what was read from them.
    pub struct Line {
        queues: [Queue; 2],
        all: Vec<(u64, Asked)>,
        read: usize,
    }

    impl Line {
        fn drain(&mut self) {
            for q in &self.queues {
                while let Ok((t, r, _)) = q.try_recv() {
                    let sent = Asked {
                        method: r.method(),
                        params: r.params(),
                    };
                    self.all.push((t, sent));
                }
            }
            self.all.sort_by_key(|(t, _)| *t);
        }
    }

    impl Window {
        /// A window on a detached link (no daemon), as the human `me`,
        /// having asked everything a window asks when it opens.
        pub fn for_test() -> Window {
            Window::for_test_as("me")
        }

        /// [`Window::for_test`] as the participant `me`, showing others'
        /// shows (`ui.follow_shows` on, whatever the prefs file says).
        pub fn for_test_as(me: &str) -> Window {
            let (link, jobs, aside) = Link::detached(me);
            let daemon = Daemon {
                exe: PathBuf::new(),
                version: <ryueda::Eda as ryu_session::Serve>::version(),
            };
            let wake: Wake = std::sync::Arc::new(|| {});
            let mut w = Window::with_link(Path::new("."), &daemon, me, wake, false, link);
            w.follow_shows = true;
            w.test = Some(Line {
                queues: [jobs, aside],
                all: Vec::new(),
                read: 0,
            });
            w.ask_all();
            w
        }

        /// The link found again after [`Event::Lost`], to another daemon.
        pub fn reconnected_for_test(&mut self) {
            let (link, jobs, aside) = Link::detached("me");
            self.test = Some(Line {
                queues: [jobs, aside],
                all: Vec::new(),
                read: 0,
            });
            self.reconnected(link);
        }

        /// What the window sent since the last call, oldest first.
        pub fn sent_for_test(&mut self) -> Vec<Asked> {
            let line = self.test.as_mut().expect("a test's window");
            line.drain();
            let new = line.all[line.read..]
                .iter()
                .map(|(_, s)| s.clone())
                .collect();
            line.read = line.all.len();
            new
        }

        /// Answers the newest unanswered `method` the window sent with `v`.
        pub fn answer_for_test(&mut self, method: &str, v: Value) {
            let line = self.test.as_mut().expect("a test's window");
            line.drain();
            let ticket = line
                .all
                .iter()
                .rev()
                .find(|(t, s)| s.method == method && self.pending.contains_key(t))
                .map(|(t, _)| *t)
                .unwrap_or_else(|| panic!("the window has no {method} waiting"));
            let why = self.pending.remove(&ticket).expect("pending");
            self.answered(why, Ok(v));
        }

        /// Refuses the newest unanswered `method` the window sent with `e`.
        pub fn refuse_for_test(&mut self, method: &str, e: Error) {
            let line = self.test.as_mut().expect("a test's window");
            line.drain();
            let ticket = line
                .all
                .iter()
                .rev()
                .find(|(t, s)| s.method == method && self.pending.contains_key(t))
                .map(|(t, _)| *t)
                .unwrap_or_else(|| panic!("the window has no {method} waiting"));
            let why = self.pending.remove(&ticket).expect("pending");
            self.answered(why, Err(e));
        }

        /// The daemon's notification `method` with `params`.
        pub fn note_for_test(&mut self, method: &str, params: Value) {
            self.noted(method, &params);
        }

        /// The Board tile moved its camera to `centre` (nm) at `zoom`
        /// nm a point.
        pub fn board_moved_for_test(&mut self, centre: [i64; 2], zoom: i64) {
            self.board_moved(from_nm((centre, zoom)));
        }

        /// Ticks at `d` from now and says what that sent.
        pub fn tick_after_for_test(&mut self, d: Duration) -> Vec<Asked> {
            self.sent_for_test();
            self.tick(Instant::now() + d);
            self.sent_for_test()
        }

        /// Ticks as a frame would, well after the last, and says what
        /// that sent.
        pub fn tick_for_test(&mut self) -> Vec<Asked> {
            self.sent_for_test();
            self.view.reset();
            self.select.reset();
            self.tick(Instant::now());
            self.sent_for_test()
        }

        /// Answers the newest unanswered `board.scene` with `v` and the
        /// bytes after it, as the link hands a bytes answer over.
        pub fn answer_bytes_for_test(&mut self, v: Value, bytes: Vec<u8>) {
            self.answer_bytes_of_for_test("board.scene", v, bytes);
        }

        /// Answers the newest unanswered `method` with `v` and bytes.
        pub fn answer_bytes_of_for_test(&mut self, method: &str, v: Value, bytes: Vec<u8>) {
            let line = self.test.as_mut().expect("a test's window");
            line.drain();
            let ticket = line
                .all
                .iter()
                .rev()
                .find(|(t, s)| s.method == method && self.pending.contains_key(t))
                .map(|(t, _)| *t)
                .unwrap_or_else(|| panic!("the window has no {method} waiting"));
            self.handle(Event::Answer {
                ticket,
                answer: Ok(Answer {
                    result: v,
                    binary: Some(bytes),
                    raw: None,
                }),
            });
        }
    }

    /// A project of several designs opens on the first (#1440): the
    /// scene's "name one" refusal names them, and the window asks again
    /// for the first instead of showing the refusal.
    #[test]
    fn a_project_of_several_designs_opens_on_the_first() {
        let mut w = Window::for_test();
        w.sent_for_test();
        let e = Error::new(Code::InvalidParam, "the project has 2 designs: name one")
            .with("designs", ["d", "dp"]);
        w.refuse_for_test("scene", e);
        assert!(w.scene_error.is_none(), "{:?}", w.scene_error);
        assert_eq!(w.shown.design.as_deref(), Some("d"));
        let asked: Vec<Asked> = w
            .sent_for_test()
            .into_iter()
            .filter(|a| a.method == "scene")
            .collect();
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert_eq!(asked[0].params["design"], "d");
        // A design chosen and refused is shown, not chosen again.
        let e = Error::new(Code::InvalidParam, "the project has 2 designs: name one")
            .with("designs", ["d", "dp"]);
        w.refuse_for_test("scene", e);
        assert!(w.scene_error.is_some());
        assert!(w.sent_for_test().iter().all(|a| a.method != "scene"));
    }

    #[test]
    fn a_box_replaces_adds_to_or_takes_from_the_selection() {
        let mut w = Window::for_test();
        w.select_refs(vec!["top/r1".into(), "top/r2".into()], Mode::Replace);
        assert_eq!(w.selection, ["top/r1", "top/r2"]);
        w.select_refs(vec!["top/r3".into(), "top/r1".into()], Mode::Add);
        assert_eq!(w.selection, ["top/r1", "top/r2", "top/r3"]);
        w.select_refs(vec!["top/r2".into()], Mode::Remove);
        assert_eq!(w.selection, ["top/r1", "top/r3"]);
        let sent = w.tick_for_test();
        let set = sent
            .iter()
            .find(|a| a.method == "selection.set")
            .expect("the selection was shared");
        assert_eq!(set.params["refs"], serde_json::json!(["top/r1", "top/r3"]));
    }

    #[test]
    fn find_asks_the_query_and_enter_selects_through_the_daemon() {
        let mut w = Window::for_test();
        w.shown.block = Some("top".into());
        w.find.open();
        w.find.typed("kind=part");
        let sent = w.tick_for_test();
        let q = sent.iter().find(|a| a.method == "query").expect("asked");
        assert_eq!(
            q.params,
            serde_json::json!({"query": "kind=part", "block": "top"})
        );
        w.answer_for_test("query", serde_json::json!({"text": "kind=part", "count": 2, "kinds": {"part": 2}, "refs": ["top/r1", "top/r2"]}));
        w.find_select();
        let sent = w.sent_for_test();
        let s = sent
            .iter()
            .find(|a| a.method == "selection.set")
            .expect("selected");
        assert_eq!(s.params["query"], "kind=part");
        w.answer_for_test(
            "selection.set",
            serde_json::json!({"participant": "p", "selection": ["top/r1", "top/r2"]}),
        );
        assert_eq!(w.selection, ["top/r1", "top/r2"]);
        assert_eq!(w.recent_queries[0], "kind=part");
        assert!(!w.find.is_open());
    }

    #[test]
    fn delete_sends_each_write_guarded_and_says_how_many_undo_steps() {
        let mut w = Window::for_test();
        w.revisions.boards.insert("b".into(), "r0".into());
        w.selection = vec!["b:track/t1".into(), "b:via/v1".into(), "b:R1/1".into()];
        w.act_delete();
        let sent = w.sent_for_test();
        let first = sent
            .iter()
            .find(|a| a.method == "board.track.delete")
            .expect("tracks first");
        assert_eq!(first.params["expected_revision"], "r0");
        assert!(
            !sent.iter().any(|a| a.method == "board.via.delete"),
            "one write in flight"
        );
        w.answer_for_test(
            "board.track.delete",
            serde_json::json!({"revision": "r1", "deleted": ["b:track/t1"]}),
        );
        let sent = w.sent_for_test();
        let second = sent
            .iter()
            .find(|a| a.method == "board.via.delete")
            .expect("then vias");
        assert_eq!(second.params["expected_revision"], "r1");
        w.answer_for_test(
            "board.via.delete",
            serde_json::json!({"revision": "r2", "deleted": ["b:via/v1"]}),
        );
        let notes: Vec<String> = w.toasts.shown().iter().map(|t| t.text.clone()).collect();
        assert!(
            notes
                .iter()
                .any(|t| t.contains("2 writes") && t.contains("2 undo steps")),
            "{notes:?}"
        );
        assert!(
            notes
                .iter()
                .any(|t| t.contains("R1/1") || t.contains("1 not deleted")),
            "{notes:?}"
        );
    }

    /// The Documents tile's asks (ryueda 20.F): a board's list, then the
    /// chosen document's sheet with its items and its lint, each read
    /// back; a project change naming the board asks them again.
    #[test]
    fn documents_are_listed_shown_and_linted_and_asked_again_on_a_change() {
        let mut w = Window::for_test();
        w.sent_for_test();
        w.show_documents("buck");
        assert!(w.take_open_documents(), "the tile opens");
        let sent = w.sent_for_test();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, "board.document.list");
        assert_eq!(sent[0].params, json!({"board": "buck"}));
        w.answer_for_test(
            "board.document.list",
            json!({"board": "board/buck", "documents": [{"id": "fab", "name": "Fab", "type": "fabrication", "sheets": 1}]}),
        );
        let sent = w.sent_for_test();
        let methods: Vec<&str> = sent.iter().map(|a| a.method.as_str()).collect();
        assert_eq!(methods, ["board.document.show", "board.document.lint"]);
        assert_eq!(sent[0].params["items"], true);
        w.answer_for_test(
            "board.document.show",
            crate::core::documents::tests::answer(),
        );
        w.answer_for_test(
            "board.document.lint",
            json!({"documents": [{"document": "fab", "scores": {"s1": 92}, "findings": []}]}),
        );
        let sh = w.documents.sheet.as_ref().expect("the sheet is read");
        assert_eq!(
            (sh.document.as_str(), sh.revision.as_deref()),
            ("fab", Some("r1"))
        );
        assert_eq!(w.documents.scores.get("s1"), Some(&92), "by sheet");
        // Another board's change asks nothing; this board's asks again.
        w.note_for_test("project.changed", json!({"changed": ["board/other"]}));
        let docs = |sent: Vec<Asked>| {
            sent.into_iter()
                .filter(|a| a.method.starts_with("board.document."))
                .count()
        };
        assert_eq!(docs(w.sent_for_test()), 0);
        w.note_for_test("project.changed", json!({"changed": ["board/buck"]}));
        let methods: Vec<String> = w.sent_for_test().into_iter().map(|a| a.method).collect();
        assert!(
            methods.contains(&"board.document.list".to_owned()),
            "{methods:?}"
        );
    }

    /// `ryueda open --document` (#2516): the document named is asked and
    /// shown, not the board's first; one gone by then leaves the first.
    #[test]
    fn a_window_opened_on_a_document_shows_it() {
        for (ids, shown) in [(["asm", "fab"], "fab"), (["asm", "other"], "asm")] {
            let mut w = Window::for_test();
            w.sent_for_test();
            w.show_document("buck", "fab");
            assert!(w.take_open_documents(), "the tile opens");
            let asked = |w: &mut Window| -> Vec<Value> {
                (w.sent_for_test().into_iter())
                    .filter(|a| a.method == "board.document.show")
                    .map(|a| a.params["document"].clone())
                    .collect()
            };
            assert_eq!(asked(&mut w), ["fab"]);
            let docs = ids.map(|i| json!({"id": i, "name": i, "type": "custom", "sheets": 1}));
            w.answer_for_test(
                "board.document.list",
                json!({"board": "board/buck", "documents": docs}),
            );
            assert_eq!(w.documents.chosen.as_deref(), Some(shown));
            let again: &[&str] = if shown == "fab" { &[] } else { &[shown] };
            assert_eq!(asked(&mut w), again);
        }
    }

    /// #2185: what waits for an answer that the lost link took with it, or
    /// that was asked while there was none, doesn't wait for ever: the
    /// link found again reads it itself.
    #[test]
    fn a_link_found_again_reads_the_changes_and_the_documents_itself() {
        let methods = |w: &mut Window| -> Vec<String> {
            w.sent_for_test().into_iter().map(|a| a.method).collect()
        };
        let mut w = Window::for_test();
        w.show_documents("buck");
        w.documents.chosen = Some("fab".into());
        w.documents.shown(&crate::core::documents::tests::answer());
        // A note half typed, and a write whose answer is lost.
        w.documents.choose(Some("n1".into()));
        w.documents.note.as_mut().expect("a note").text = "HALF TYPED".into();
        w.document_drag("t1", [-10.0, 0.0]);
        assert!(w.documents.saving);
        w.handle(Event::Lost);
        w.blink.of = Some("HEAD".into());
        w.ask_changes();
        w.reconnected_for_test();
        assert!(!w.documents.saving, "Apply can be pressed");
        let sent = methods(&mut w);
        for m in [
            "diff",
            "board.document.list",
            "board.document.show",
            "board.document.lint",
        ] {
            assert!(sent.iter().any(|s| s == m), "{m}: {sent:?}");
        }
        // Read again as the lost write left it: what was typed stays, and
        // Apply goes at the revision there is now.
        let mut now = crate::core::documents::tests::answer();
        now["revision"] = json!("r2");
        w.answer_for_test("board.document.show", now);
        let note = w.documents.note.as_ref().expect("still open");
        assert_eq!(note.text, "HALF TYPED");
        let ops = note.op().expect("a note's edit");
        w.document_edit(ops, "Edit note");
        let sent = w.sent_for_test();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].params["expected_revision"], "r2");
    }

    /// #2185: documents first listed when the link went are listed by the
    /// link found again; with none shown and no compare, neither is asked.
    #[test]
    fn a_link_found_again_asks_only_the_tiles_that_show_something() {
        let mut w = Window::for_test();
        w.handle(Event::Lost);
        w.reconnected_for_test();
        let sent = w.sent_for_test();
        assert!(
            sent.iter()
                .all(|a| a.method != "diff" && !a.method.starts_with("board.document")),
            "{sent:?}"
        );
        w.show_documents("buck");
        w.handle(Event::Lost);
        w.reconnected_for_test();
        assert!(w.documents.list.is_none());
        let sent = w.sent_for_test();
        assert!(
            sent.iter().any(|a| a.method == "board.document.list"),
            "{sent:?}"
        );
    }

    /// A drag let go is one `board.document.edit` at the sheet's revision;
    /// a datum's drag moves nothing and says so; a conflict asks again.
    #[test]
    fn a_drag_is_one_move_at_the_sheets_revision_and_a_conflict_asks_again() {
        let mut w = Window::for_test();
        w.show_documents("buck");
        w.documents.chosen = Some("fab".into());
        w.documents.shown(&crate::core::documents::tests::answer());
        w.sent_for_test();
        w.document_drag("t1", [-10.0, 0.0]);
        let sent = w.sent_for_test();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, "board.document.edit");
        assert_eq!(
            sent[0].params,
            json!({"board": "buck", "document": "fab", "expected_revision": "r1",
                   "ops": [{"op": "move", "id": "t1", "at": ["290mm", "200mm"]}]})
        );
        assert!(w.documents.saving);
        w.refuse_for_test(
            "board.document.edit",
            Error::new(Code::Conflict, "the board moved on"),
        );
        assert!(!w.documents.saving);
        let methods: Vec<String> = w.sent_for_test().into_iter().map(|a| a.method).collect();
        assert!(
            methods.contains(&"board.document.show".to_owned()),
            "{methods:?}"
        );
        // Nothing moved: nothing sent.
        w.document_drag("t1", [0.0, 0.0]);
        assert!(w.sent_for_test().is_empty());
    }

    /// Export asks the daemon for the document's bytes and writes them to
    /// the file the tile names.
    #[test]
    fn an_export_writes_the_answers_bytes_to_the_named_file() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("fab.svg");
        let mut w = Window::for_test();
        w.show_documents("buck");
        w.documents.chosen = Some("fab".into());
        w.documents.shown(&crate::core::documents::tests::answer());
        w.documents.export_format = 1;
        w.documents.export_path = out.display().to_string();
        w.sent_for_test();
        w.document_export();
        let sent = w.sent_for_test();
        assert_eq!(sent[0].method, "board.document.export");
        assert_eq!(
            sent[0].params,
            json!({"board": "buck", "document": "fab", "format": "svg"})
        );
        w.answer_bytes_of_for_test(
            "board.document.export",
            json!({"format": "svg", "bytes": 5}),
            b"<svg>".to_vec(),
        );
        assert_eq!(std::fs::read(&out).unwrap(), b"<svg>");
        // No file named: nothing asked.
        w.documents.export_path = " ".into();
        w.document_export();
        assert!(w.sent_for_test().is_empty());
    }

    /// Review of #1921: a document chosen keeps none of the last one's
    /// findings or scores, so an Apply fix before its lint answers can't
    /// send the old document's ops to it; nor does a list that drops
    /// the chosen one.
    #[test]
    fn another_document_shows_none_of_the_last_ones_findings() {
        let lint = json!({"documents": [{"document": "fab", "scores": {"s1": 92},
            "findings": [{"code": "dwg_field_missing", "severity": "warning", "message": "class has no value",
                "details": {"sheet": "s1", "annotation": "n1", "field": "class", "points": 8,
                            "fixes": [[{"op": "set", "fields": {"fields": {"class": "2"}}}]]}}]}]});
        let mut w = Window::for_test();
        w.show_documents("buck");
        w.answer_for_test(
            "board.document.list",
            json!({"board": "board/buck", "documents": [
                {"id": "fab", "name": "Fab", "type": "fabrication", "sheets": 1},
                {"id": "asm", "name": "Asm", "type": "assembly", "sheets": 1}]}),
        );
        w.answer_for_test("board.document.lint", lint.clone());
        assert_eq!(w.documents.findings.len(), 1);
        w.choose_document("asm");
        assert!(w.documents.findings.is_empty(), "fab's findings went");
        assert!(w.documents.scores.is_empty());
        // A list without the chosen document: the same.
        w.choose_document("fab");
        w.answer_for_test("board.document.lint", lint);
        w.documents.export_path = "buck-fab.pdf".into();
        w.ask_documents();
        w.answer_for_test(
            "board.document.list",
            json!({"board": "board/buck", "documents": [
                {"id": "asm", "name": "Asm", "type": "assembly", "sheets": 1}]}),
        );
        assert_eq!(w.documents.chosen.as_deref(), Some("asm"));
        assert!(w.documents.findings.is_empty() && w.documents.scores.is_empty());
        assert_eq!(w.documents.export_path, "");
    }

    /// Review of #1921: a refused list or lint is said, not taken for a
    /// board with no documents; before the list answers, it isn't read.
    #[test]
    fn a_refused_list_or_lint_is_said() {
        let mut w = Window::for_test();
        w.show_documents("buck");
        assert_eq!(w.documents.list, None, "not read yet");
        w.refuse_for_test(
            "board.document.list",
            Error::new(Code::NotFound, "no board buck"),
        );
        assert_eq!(w.documents.list, None);
        assert_eq!(
            w.documents.error.as_ref().map(|e| e.message.as_str()),
            Some("no board buck")
        );
        w.show_documents("buck");
        w.answer_for_test(
            "board.document.list",
            json!({"board": "board/buck", "documents": [{"id": "fab", "name": "Fab", "type": "fabrication", "sheets": 1}]}),
        );
        w.answer_for_test(
            "board.document.show",
            crate::core::documents::tests::answer(),
        );
        assert!(w.documents.error.is_none());
        w.refuse_for_test(
            "board.document.lint",
            Error::new(Code::Internal, "lint broke"),
        );
        assert_eq!(
            w.documents.error.as_ref().map(|e| e.message.as_str()),
            Some("lint broke"),
            "said over the sheet still shown"
        );
        assert!(w.documents.sheet.is_some());
    }

    /// The 20.F round: choosing fab after asm left Export naming
    /// `<board>-asm.pdf`; another document names its own file.
    #[test]
    fn choosing_another_document_names_its_own_export_file() {
        let mut w = Window::for_test();
        w.show_documents("buck");
        w.documents.chosen = Some("asm".into());
        w.documents.export_path = "buck-asm.pdf".into();
        w.choose_document("fab");
        assert_eq!(w.documents.export_path, "", "the tile names fab's again");
    }

    /// The 20.F round: after Add note the form still showed n1; the note
    /// added is selected, its form open, once the sheet is read again.
    #[test]
    fn a_note_added_is_selected_when_the_sheet_comes_back() {
        let mut w = Window::for_test();
        w.show_documents("buck");
        w.documents.chosen = Some("fab".into());
        w.documents.shown(&crate::core::documents::tests::answer());
        w.documents.choose(Some("n1".into()));
        w.sent_for_test();
        w.document_add_note([50.0, 40.0]);
        let sent = w.sent_for_test();
        assert_eq!(sent[0].method, "board.document.edit");
        assert_eq!(sent[0].params["ops"][0]["value"]["text"], "NOTE");
        let mut after = crate::core::documents::tests::answer();
        after["file"]["annotations"]["n2"] =
            json!({"type": "note", "sheet": "s1", "at": [50_000_000, 40_000_000], "text": "NOTE"});
        after["sheets"][0]["annotations"]
            .as_array_mut()
            .unwrap()
            .push(
                json!({"annotation": "n2", "type": "note", "view": null, "items": [[5, 6]],
                         "placed": {"at_mm": [50.0, 40.0], "offset_mm": null, "normal": null}}),
            );
        // A show from before the write lands changes nothing.
        w.documents.shown(&crate::core::documents::tests::answer());
        assert_eq!(w.documents.selected.as_deref(), Some("n1"));
        w.documents.shown(&after);
        assert_eq!(w.documents.selected.as_deref(), Some("n2"));
        assert_eq!(
            w.documents.note.as_ref().map(|f| f.text.as_str()),
            Some("NOTE")
        );
        // Once: the next show keeps what the person picks.
        w.documents.choose(Some("t1".into()));
        w.documents.shown(&after);
        assert_eq!(w.documents.selected.as_deref(), Some("t1"));
    }

    /// ryueda 25.D: a window showing [`small`]'s sheet, r1 on it.
    fn on_a_sheet() -> Window {
        let mut w = Window::for_test();
        w.answer_for_test("scene", crate::core::scene::tests::small());
        w.sent_for_test();
        w
    }

    fn placed(w: &mut Window) -> Vec<Value> {
        w.sent_for_test()
            .into_iter()
            .filter(|a| a.method == "layout.place")
            .map(|a| a.params)
            .collect()
    }

    fn said(w: &Window) -> Vec<String> {
        w.toasts
            .shown()
            .iter()
            .map(|t| match &t.detail {
                Some(d) => format!("{}: {d}", t.text),
                None => t.text.clone(),
            })
            .collect()
    }

    /// [`small`] at another block revision.
    fn small_at(revision: &str) -> Value {
        let mut v = crate::core::scene::tests::small();
        v["revisions"]["block/top"] = json!(revision);
        v
    }

    #[test]
    fn a_drop_is_one_place_at_the_revision_the_drag_began_on() {
        use crate::core::drag::Phase;
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        assert_eq!(w.selection, ["top/r1"], "what moves is selected");
        assert!(w.drag.is_some());
        w.drop_drag([2, -3]);
        let sent = w.sent_for_test();
        let writes: Vec<&Asked> = sent
            .iter()
            .filter(|a| !["component.show", "layout.instructions"].contains(&a.method.as_str()))
            .collect();
        assert_eq!(writes.len(), 1, "one request: {sent:?}");
        assert_eq!(writes[0].method, "layout.place");
        assert_eq!(
            writes[0].params,
            json!({"block": "top", "moves": ["shift component:r1 right 2 alone", "shift component:r1 down 3 alone"],
                   "expected_revision": "a", "skip_fix_trials": true})
        );
        // Held in place till its sheet comes, and nothing else starts.
        w.answer_for_test("layout.place", json!({"instructions": [], "revision": "b"}));
        let h = w.drag.as_ref().expect("the preview stays");
        assert!(
            h.preview && matches!(&h.phase, Phase::Written { revision, .. } if revision == "b")
        );
        assert_eq!(h.dropped(), Some([2, -3]));
        w.start_drag("top/r1", [5.0, 0.0]);
        assert_eq!(w.drag.as_ref().unwrap().dropped(), Some([2, -3]));
        // The old sheet asked again earlier doesn't end it; its own does.
        w.ask_scene();
        w.answer_for_test("scene", small_at("a"));
        assert!(w.drag.is_some());
        w.ask_scene();
        w.answer_for_test("scene", small_at("b"));
        assert!(w.drag.is_none());
        assert!(said(&w).is_empty(), "{:?}", said(&w));
    }

    #[test]
    fn a_drop_nowhere_and_esc_write_nothing_and_keep_the_selection() {
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.drop_drag([0, 0]);
        assert!(w.drag.is_none());
        w.start_drag("top/r1", [5.0, 0.0]);
        w.cancel_drag();
        assert!(w.drag.is_none());
        w.drop_drag([1, 0]);
        assert_eq!(placed(&mut w), Vec::<Value>::new());
        assert_eq!(w.selection, ["top/r1"]);
        // A drop already sent isn't taken back by Esc.
        w.start_drag("top/r1", [5.0, 0.0]);
        w.drop_drag([1, 0]);
        w.cancel_drag();
        assert!(w.drag.is_some());
    }

    #[test]
    fn a_selected_pin_moves_its_part_and_the_selection_stays() {
        let mut w = on_a_sheet();
        w.pick(Some("top/r1/1".into()), false);
        w.start_drag("top/r1", [0.0, 0.0]);
        assert_eq!(w.drag.as_ref().unwrap().drag.parts, ["top/r1"]);
        assert_eq!(w.selection, ["top/r1/1"]);
    }

    #[test]
    fn a_refused_drop_goes_back_and_says_why() {
        for (code, message) in [
            (Code::LayoutRule, "r1 would overlap u1"),
            (Code::Conflict, "block top changed since revision a"),
        ] {
            let mut w = on_a_sheet();
            w.start_drag("top/r1", [5.0, 0.0]);
            w.drop_drag([1, 0]);
            w.refuse_for_test("layout.place", Error::new(code, message));
            assert!(w.drag.is_none());
            assert_eq!(said(&w), [format!("Move: {message}")]);
            assert_eq!(w.selection, ["top/r1"]);
        }
    }

    #[test]
    fn a_sheet_changed_under_a_drag_ends_it() {
        // While moving: with a note, nothing sent.
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.ask_scene();
        w.answer_for_test("scene", small_at("z"));
        assert!(w.drag.is_none());
        assert_eq!(
            said(&w),
            ["This sheet was changed meanwhile: nothing was moved"]
        );
        w.drop_drag([1, 0]);
        assert_eq!(placed(&mut w), Vec::<Value>::new());
        // The same revision drawn again (its theme): it goes on.
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.ask_scene();
        w.answer_for_test("scene", small_at("a"));
        assert!(w.drag.is_some());
        // Another sheet: over, nothing to say.
        let mut other = small_at("a");
        other["sheet"] = json!("s2");
        w.ask_scene();
        w.answer_for_test("scene", other);
        assert!(w.drag.is_none());
        assert!(said(&w).is_empty());
        // Between the drop and its answer: the new sheet is shown as it
        // is, and the refusal still said.
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.drop_drag([1, 0]);
        w.ask_scene();
        w.answer_for_test("scene", small_at("z"));
        assert!(!w.drag.as_ref().unwrap().preview);
        w.refuse_for_test("layout.place", Error::new(Code::Conflict, "changed"));
        assert_eq!(said(&w), ["Move: changed"]);
        assert!(w.drag.is_none());
        // Or accepted, its sheet having come first.
        w.start_drag("top/r1", [5.0, 0.0]);
        w.drop_drag([1, 0]);
        w.ask_scene();
        w.answer_for_test("scene", small_at("y"));
        w.answer_for_test("layout.place", json!({"instructions": [], "revision": "y"}));
        assert!(w.drag.is_none());
    }

    #[test]
    fn a_sheet_that_cannot_be_written_starts_no_drag_and_says_why() {
        let starts = |w: &mut Window| {
            w.start_drag("top/r1", [5.0, 0.0]);
            assert_eq!(w.selection, Vec::<String>::new());
            (w.drag.is_some(), said(w).join("|"))
        };
        for (key, value, says) in [
            ("stale", json!(true), "isn't current"),
            ("invalid", json!({"message": "m"}), "isn't current"),
            ("commit", json!("c0ffee"), "read only"),
        ] {
            let mut v = small_at("a");
            v[key] = value;
            let mut w = Window::for_test();
            w.answer_for_test("scene", v);
            let (on, why) = starts(&mut w);
            assert!(!on && why.contains(says), "{key}: {why}");
        }
        let mut w = on_a_sheet();
        w.handle(Event::Lost);
        assert!(!starts(&mut w).0);
        // Lost under a drag, or its sheet not drawn: the parts go back.
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.handle(Event::Lost);
        assert!(w.drag.is_none());
        let mut w = on_a_sheet();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.ask_scene();
        w.refuse_for_test("scene", Error::new(Code::NotFound, "gone"));
        assert!(w.drag.is_none());
    }

    #[test]
    fn a_drop_names_the_lasting_instructions_it_broke() {
        let list = |beside: &str| {
            json!({"instructions": [
                {"id": "i1", "text": "beside R1 U1 left", "state": beside, "refs": []},
                {"id": "i2", "text": "align R1 R2", "state": "held", "refs": []},
                {"id": "i3", "text": "near C1 U1", "state": "not_held", "refs": []}
            ], "revision": "b"})
        };
        let mut w = on_a_sheet();
        w.instructions = lists::instructions(&list("held")).into();
        w.start_drag("top/r1", [5.0, 0.0]);
        w.drop_drag([4, 0]);
        w.answer_for_test("layout.place", list("not_held"));
        assert_eq!(said(&w), ["Moved; no longer held: beside R1 U1 left"]);
    }

    #[test]
    fn every_request_the_window_sends_parses() {
        for (m, p) in [
            ("design.list", json!({})),
            ("merge.status", json!({})),
            ("project.info", json!({})),
            (
                "merge.resolve",
                json!({"resolutions": [{"conflict": "refdes:d/R5", "choice": "repair", "repair": "renumber"}],
                       "expected_revisions": {"project": "p1"}}),
            ),
            ("netlist", json!({"design": "d"})),
            ("libcomp.list", json!({})),
            ("lint.get", json!({})),
            ("erc", json!({})),
            ("check", json!({"offline": true})),
            ("activity.log", json!({"limit": ACTIVITY})),
            ("layout.instructions", json!({"block": "top"})),
            // ryueda 25.D: a drag's drop.
            (
                "layout.place",
                json!({"block": "top", "moves": ["shift component:r1 right 2 alone"], "expected_revision": "a"}),
            ),
            ("block.show", json!({"block": "top"})),
            ("component.show", json!({"component": "top/r1"})),
            ("libcomp.show", json!({"libcomp": "r_100k"})),
            ("net.show", json!({"net": "top/sda"})),
            (
                "scene",
                json!({"block": "top", "sheet": "s1", "theme": "dark"}),
            ),
            ("selection.set", json!({"refs": ["top/r1"]})),
            // ryueda 19.C: Find, its Enter, and acting on a selection.
            ("query", json!({"query": "kind=via", "board": "b"})),
            ("query", json!({"query": "kind=part", "block": "top"})),
            ("selection.set", json!({"query": "kind=via", "board": "b"})),
            (
                "board.track.delete",
                json!({"board": "b", "tracks": ["t1"], "expected_revision": "r"}),
            ),
            ("board.via.delete", json!({"board": "b", "vias": ["v1"]})),
            // ryueda 20.F: the Documents tile.
            ("board.document.list", json!({"board": "b"})),
            (
                "board.document.show",
                json!({"board": "b", "document": "fab", "items": true}),
            ),
            (
                "board.document.lint",
                json!({"board": "b", "document": "fab"}),
            ),
            (
                "board.document.edit",
                json!({"board": "b", "document": "fab", "expected_revision": "r1",
                       "ops": [{"op": "move", "id": "t1", "at": ["290mm", "200mm"]}]}),
            ),
            (
                "board.document.export",
                json!({"board": "b", "document": "fab", "format": "pdf"}),
            ),
            (
                "board.drawing.delete",
                json!({"board": "b", "drawings": ["d"]}),
            ),
            (
                "board.keepout.delete",
                json!({"board": "b", "keepouts": ["k"]}),
            ),
            (
                "board.track.edit",
                json!({"board": "b", "track": "t1", "width": "0.3mm"}),
            ),
            ("net.edit", json!({"net": "top/sda", "class": "power"})),
            (
                "view.set",
                json!({"block": "top", "sheet": "s1", "camera": {"centre_nm": [0, 0], "zoom_nm_per_pt": 10000}}),
            ),
            ("view.show", json!({"ref": "top/r1", "participant": "p-1"})),
            ("undo", json!({})),
            ("redo", json!({})),
            ("participant.list", json!({})),
            (
                "scene",
                json!({"block": "top", "sheet": "s1", "theme": "light", "compare": "HEAD"}),
            ),
            (
                "scene",
                json!({"block": "top", "sheet": "s1", "theme": "light", "rev": "HEAD"}),
            ),
            ("compare.set", json!({"rev": "HEAD", "participant": "p-1"})),
            ("compare.set", json!({"off": true, "participant": "p-1"})),
            ("compare.get", json!({"participant": "p-1"})),
            ("diff", json!({"from": "HEAD", "layout": true})),
            ("diff", json!({"from": "HEAD", "netlist": true})),
            ("history.log", json!({"limit": 50})),
            ("board.list", json!({})),
            ("board.scene", json!({"board": "b"})),
            (
                "board.scene",
                json!({"board": "b", "planes": "binary", "since": "t"}),
            ),
            (
                "board.scene",
                json!({"board": "b", "planes": "binary", "compare": "HEAD", "since": "t"}),
            ),
            (
                "board.scene",
                json!({"board": "b", "planes": "binary", "rev": "HEAD"}),
            ),
            ("diff", json!({"from": "HEAD", "boards": true})),
            // ryueda 19.D: the Rules tile's reads, dry runs and writes.
            ("board.rules.kinds", json!({})),
            ("board.rules.show", json!({"board": "b"})),
            ("class.list", json!({"members": true})),
            (
                "board.rules.set",
                json!({"board": "b", "set": ["clearance=0.1mm"], "expected_revision": "r", "dry_run": true}),
            ),
            (
                "board.rules.unset",
                json!({"board": "b", "class": "power", "keys": ["clearance"], "expected_revision": "r"}),
            ),
            (
                "board.rules.explain",
                json!({"board": "b", "refs": ["track/t1", "track/t2"]}),
            ),
            ("preset.list", json!({})),
            ("preset.show", json!({"name": "jlc-4l"})),
            ("board.stackup", json!({"board": "b"})),
            (
                "board.stackup",
                json!({"board": "b", "stackup": "template:jlc04161h-7628"}),
            ),
            (
                "board.edit",
                json!({"board": "b", "preset": "jlc-4l", "expected_revision": "r", "dry_run": true}),
            ),
            (
                "lint.configure",
                json!({"weights": {"x": 1.0}, "expected_revision": "r", "dry_run": true}),
            ),
        ] {
            assert!(Call::from_rpc(m, Some(p.clone())).is_ok(), "{m} {p}");
        }
    }

    #[test]
    fn a_findings_rule_opens_its_page_and_two_items_explain() {
        let mut w = Window::for_test();
        let f = crate::core::board::Finding {
            id: "f1".into(),
            code: "drc_clearance".into(),
            severity: "error".into(),
            message: "too close".into(),
            refs: vec!["b1:track/t1".into(), "b1:track/t2".into()],
            at: None,
            waived: false,
            rule: Some(json!({"id": "u1", "kind": "clearance", "source": "rule:u1"})),
        };
        w.show_rule_of(&f);
        assert_eq!(
            w.rules.chosen,
            Some(crate::core::rules::Node::Scoped("u1".into()))
        );
        assert!(w.take_open_rules());
        // A lint rule's opens the tile that lists them.
        w.show_rule_of(&crate::core::board::Finding {
            code: "lint_mandatory".into(),
            rule: Some(json!("project:passives")),
            ..f.clone()
        });
        assert!(w.take_open_lint_rules() && !w.take_open_rules());
        let g = crate::core::board::Finding {
            rule: Some(json!("class:power")),
            ..f.clone()
        };
        w.show_rule_of(&g);
        assert_eq!(
            w.rules.chosen,
            Some(crate::core::rules::Node::Class("power".into()))
        );
        w.show_board("b1");
        w.selection = vec!["b1:track/t1".into(), "b1:track/t2".into()];
        w.sent_for_test();
        w.explain_selection();
        let ex = w
            .sent_for_test()
            .into_iter()
            .find(|a| a.method == "board.rules.explain")
            .unwrap();
        assert_eq!(ex.params["refs"], json!(["track/t1", "track/t2"]));
    }

    #[test]
    fn the_stackup_tile_proposes_applies_and_changes_preset() {
        let mut w = Window::for_test();
        w.answer_for_test(
            "board.list",
            json!({"boards": [{"id": "b1", "name": "buck"}]}),
        );
        w.sent_for_test();
        w.open_stackup();
        let asked = w.sent_for_test();
        assert!(
            asked
                .iter()
                .any(|a| a.method == "board.stackup" && a.params == json!({"board": "b1"}))
        );
        assert!(asked.iter().any(|a| a.method == "preset.list"));
        assert!(w.take_open_stackup());
        w.answer_for_test(
            "board.stackup",
            json!({"board": "board/b1", "revision": "r1", "layers": [
            {"kind": "copper", "layer": "top", "thickness_nm": 35000},
            {"kind": "dielectric", "thickness_nm": 1530000},
            {"kind": "copper", "layer": "bottom", "thickness_nm": 35000}], "warnings": []}),
        );
        w.stackup.take_template("jlc04161h-7628");
        w.stackup_edited(Instant::now());
        let asked = w.tick_after_for_test(Duration::from_millis(400));
        let p = asked.iter().find(|a| a.method == "board.stackup").unwrap();
        assert_eq!(p.params["stackup"], json!("template:jlc04161h-7628"));
        w.apply_stackup();
        let e = w
            .sent_for_test()
            .into_iter()
            .find(|a| a.method == "board.edit")
            .unwrap();
        assert_eq!(e.params["expected_revision"], json!("r1"));
        w.stackup.preset_to = Some("jlc-4l".into());
        w.preview_preset();
        let e = w
            .sent_for_test()
            .into_iter()
            .find(|a| a.method == "board.edit")
            .unwrap();
        assert_eq!(
            e.params,
            json!({"board": "b1", "preset": "jlc-4l", "expected_revision": "r1", "dry_run": true})
        );
        w.answer_for_test(
            "board.edit",
            json!({"drc": {"added": []}, "warnings": [{"code": "preset_layers_mismatch"}]}),
        );
        assert_eq!(
            w.stackup.preset_preview.as_ref().unwrap()["warnings"][0]["code"],
            json!("preset_layers_mismatch")
        );
    }

    /// A proposal refused while it's typed (`0` of `0.9mm`) says why; it
    /// isn't the board's stackup failing to be read, and locks nothing.
    #[test]
    fn a_refused_stackup_proposal_is_a_fault_not_an_error() {
        let mut w = Window::for_test();
        w.answer_for_test(
            "board.list",
            json!({"boards": [{"id": "b1", "name": "buck"}]}),
        );
        w.open_stackup();
        w.sent_for_test();
        let own = json!({"board": "board/b1", "revision": "r1", "layers": [
            {"kind": "copper", "layer": "top", "thickness_nm": 35000},
            {"kind": "dielectric", "thickness_nm": 1530000},
            {"kind": "copper", "layer": "bottom", "thickness_nm": 35000}], "warnings": []});
        w.answer_for_test("board.stackup", own.clone());
        let refusal =
            || ryueda::error::Error::new(Code::InvalidParam, "a stackup has positive thicknesses");
        // Typed, asked, refused.
        w.stackup.edit()[1].thickness = "0".into();
        w.stackup_edited(Instant::now());
        w.tick_after_for_test(Duration::from_millis(400));
        w.refuse_for_test("board.stackup", refusal());
        assert!(w.stackup.error.is_none(), "the tile is locked");
        assert!(w.stackup.fault.as_deref().unwrap().contains("positive"));
        assert_eq!(w.stackup.layers()[1].thickness, "0", "what is typed stays");
        // The next key clears it, and a proposal that is taken leaves none.
        w.stackup.edit()[1].thickness = "0.9mm".into();
        w.stackup_edited(Instant::now());
        assert!(w.stackup.fault.is_none());
        w.tick_after_for_test(Duration::from_millis(400));
        let mut proposed = own.clone();
        proposed["proposed"] = json!(true);
        w.answer_for_test("board.stackup", proposed);
        assert!(w.stackup.fault.is_none() && w.stackup.error.is_none());
        // A number that can't be read is said in the same place, and not
        // asked.
        w.stackup.edit()[1].er = "4,4".into();
        w.stackup_edited(Instant::now());
        let asked = w.tick_after_for_test(Duration::from_millis(400));
        assert!(!asked.iter().any(|a| a.method == "board.stackup"));
        assert!(
            w.stackup
                .fault
                .as_deref()
                .unwrap()
                .contains("isn't a number")
        );
        assert!(w.toasts.shown().is_empty(), "no toast a key");
        // Revert drops the fault with the edits.
        w.stackup.revert();
        assert!(w.stackup.fault.is_none() && !w.stackup.dirty());
        // The board's own, refused, is still an error, and the next
        // answer clears it.
        w.stackup_edited(Instant::now());
        w.tick_after_for_test(Duration::from_millis(400));
        w.refuse_for_test("board.stackup", refusal());
        assert!(w.stackup.error.is_some() && w.stackup.fault.is_none());
        w.note_for_test("project.changed", json!({"changed": ["board/b1"]}));
        w.answer_for_test("board.stackup", own);
        assert!(w.stackup.error.is_none());
    }

    /// Tiles a saved layout opens are read without the View menu, once,
    /// and again after a dropped link lost the answer.
    #[test]
    fn a_restored_tile_reads_what_it_shows() {
        let mut w = Window::for_test();
        w.sent_for_test();
        let asked = |w: &mut Window| -> Vec<String> {
            for t in ["rules", "stackup", "library", "findings"] {
                w.tile_shown(t);
            }
            w.sent_for_test().into_iter().map(|a| a.method).collect()
        };
        // No board is listed yet: the library alone can be read.
        assert_eq!(asked(&mut w), ["lib.list"]);
        w.answer_for_test("lib.list", json!({"libraries": []}));
        w.answer_for_test(
            "board.list",
            json!({"boards": [{"id": "b1", "name": "buck"}]}),
        );
        w.sent_for_test();
        assert_eq!(
            asked(&mut w),
            [
                "board.rules.kinds",
                "board.rules.show",
                "class.list",
                "board.stackup",
                "preset.list"
            ]
        );
        assert!(asked(&mut w).is_empty(), "an answer is awaited");
        assert!(!w.take_open_rules() && !w.take_open_stackup() && !w.take_open_library());
        // The link dropped before they came.
        w.reconnected_for_test();
        let again = asked(&mut w);
        for m in ["board.rules.show", "board.stackup"] {
            assert_eq!(again.iter().filter(|a| *a == m).count(), 1, "{again:?}");
        }
        w.answer_for_test(
            "board.rules.show",
            json!({"board": "board/b1", "rules": {}}),
        );
        w.refuse_for_test(
            "board.stackup",
            ryueda::error::Error::new(Code::InvalidDocument, "bad"),
        );
        w.sent_for_test();
        assert!(asked(&mut w).is_empty(), "read, or refused and shown so");
    }

    #[test]
    fn the_rules_tile_asks_previews_and_applies() {
        let mut w = Window::for_test();
        w.answer_for_test(
            "board.list",
            json!({"boards": [{"id": "b1", "name": "buck"}]}),
        );
        w.sent_for_test();
        w.open_rules();
        let asked: Vec<String> = w.sent_for_test().into_iter().map(|a| a.method).collect();
        assert!(asked.contains(&"board.rules.kinds".to_owned()), "{asked:?}");
        assert!(asked.contains(&"board.rules.show".to_owned()), "{asked:?}");
        assert!(asked.contains(&"class.list".to_owned()), "{asked:?}");
        assert!(w.take_open_rules());
        w.answer_for_test(
            "board.rules.show",
            json!({"board": "board/b1", "revision": "r1", "file": {"defaults": {}}, "rules": {"preset": "jlc-4l", "board": {}}, "floors": {"clearance_nm": 90000}}),
        );
        w.rules.choose(crate::core::rules::Node::Board);
        w.rules.edits.insert("clearance".into(), "0.1mm".into());
        w.rules_edited(Instant::now());
        // Nothing yet: the dry run waits for typing to stop.
        assert!(
            w.sent_for_test()
                .iter()
                .all(|a| a.method != "board.rules.set")
        );
        let asked = w.tick_after_for_test(Duration::from_millis(400));
        let set = asked
            .iter()
            .find(|a| a.method == "board.rules.set")
            .expect("a dry run");
        assert_eq!(set.params["dry_run"], json!(true));
        assert_eq!(set.params["expected_revision"], json!("r1"));
        w.answer_for_test(
            "board.rules.set",
            json!({"drc": {"added": [], "removed": ["f1"]}}),
        );
        assert_eq!(
            w.rules.preview.as_ref().unwrap().1["removed"],
            json!(["f1"])
        );
        w.apply_rules();
        let set = w
            .sent_for_test()
            .into_iter()
            .find(|a| a.method == "board.rules.set")
            .unwrap();
        assert!(set.params.get("dry_run").is_none());
        // A refusal toasts and keeps the edit.
        w.refuse_for_test("board.rules.set", Error::new(Code::Conflict, "moved"));
        assert_eq!(w.rules.edits["clearance"], "0.1mm");
        assert!(!w.toasts.shown().is_empty());
    }

    #[test]
    fn plus_and_minus_step_the_current_layer_and_shift_s_cycles_single_layer_mode() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.board.as_mut().unwrap().scene = Some(Board {
            copper: ["copper.top", "copper.in1", "copper.in2", "copper.bottom"]
                .map(String::from)
                .to_vec(),
            ..Default::default()
        });
        let current = |w: &Window| {
            let b = w.board.as_ref().unwrap();
            b.layers
                .current(b.scene.as_ref().unwrap(), b.side)
                .map(str::to_owned)
        };
        assert_eq!(current(&w).as_deref(), Some("copper.top"));
        w.step_layer(1);
        assert_eq!(current(&w).as_deref(), Some("copper.in1"));
        w.step_layer(-2);
        assert_eq!(current(&w).as_deref(), Some("copper.bottom"));
        let single = |w: &Window| w.board.as_ref().unwrap().layers.single;
        w.single_layer();
        assert_eq!(single(&w), crate::core::board::Single::Dim);
        w.single_layer();
        w.single_layer();
        assert_eq!(single(&w), crate::core::board::Single::Off);
        // No board: nothing to step.
        let mut none = Window::for_test();
        none.step_layer(1);
        none.single_layer();
        assert!(none.board.is_none());
    }

    #[test]
    fn b_flips_the_board_unless_a_compared_sheet_has_it() {
        let mut w = Window::for_test();
        w.show_board("b");
        let side = |w: &Window| w.board.as_ref().unwrap().side;
        w.flip_key();
        assert_eq!(side(&w), BoardSide::Bottom, "nothing compared");
        w.blink.of = Some("HEAD".into());
        w.flip_key();
        assert_eq!(side(&w), BoardSide::Bottom, "a compared sheet takes B");
        w.board.as_mut().unwrap().hovered = true;
        w.flip_key();
        assert_eq!(side(&w), BoardSide::Top, "over the board, B is the board's");
        w.flip_board();
        assert_eq!(side(&w), BoardSide::Bottom);
    }

    #[test]
    fn a_ghost_or_a_revision_s_pick_is_described_never_selected() {
        let p = described("top/c3", "component", Some("HEAD"), true);
        assert_eq!(p.reference, "top/c3");
        assert!(
            p.rows
                .contains(&("Status".to_owned(), "removed in working".to_owned()))
        );
        let p = described("top/r1", "component", Some("HEAD"), false);
        assert!(
            p.rows
                .contains(&("Status".to_owned(), "at HEAD, read only".to_owned()))
        );
    }

    #[test]
    fn the_scene_asked_follows_the_blink() {
        let shown = Shown {
            block: Some("top".into()),
            ..Shown::default()
        };
        let mut b = Blink::default();
        let p = scene_params(&shown, false, &b, Some("s1"));
        assert!(p.get("compare").is_none() && p.get("rev").is_none());
        b.follow(Some("HEAD"));
        assert_eq!(
            scene_params(&shown, false, &b, Some("s1"))["compare"],
            "HEAD"
        );
        b.set(Side::Rev);
        let p = scene_params(&shown, true, &b, Some("s1"));
        assert_eq!(
            (p["rev"].as_str(), p["theme"].as_str()),
            (Some("HEAD"), Some("dark"))
        );
        assert!(p.get("compare").is_none());
    }

    /// #2247: another sheet chosen in the Navigator, or stepped to, is
    /// fitted when it arrives: until then the canvas draws the last sheet,
    /// and keeps a camera for it. The drawn sheet chosen again stays.
    #[test]
    fn another_sheet_shown_is_fitted_and_the_same_one_stays() {
        let small = crate::core::scene::tests::small;
        let io = || {
            let mut v = small();
            v["sheet"] = json!("s2");
            v["name"] = json!("IO");
            v
        };
        let at = |x: f64| Camera {
            centre: [x, 0.0],
            zoom: 40.0,
        };
        let mut w = Window::for_test();
        w.answer_for_test("scene", small());
        w.moved(at(5.0));
        for sheet in [Some("s1".to_owned()), None] {
            w.choose_sheet("top".into(), sheet, None);
            assert_eq!(w.camera, Some(at(5.0)), "the drawn sheet stays");
            w.answer_for_test("scene", small());
            assert_eq!(w.camera, Some(at(5.0)), "and once it is drawn again");
        }
        type Go = fn(&mut Window);
        let to_io: [Go; 2] = [
            |w| w.choose_sheet("top".into(), Some("s2".into()), None),
            |w| w.step_sheet(1),
        ];
        for go in to_io {
            go(&mut w);
            assert_eq!(w.camera, None);
            // A frame before the answer: the canvas fits the last sheet.
            w.moved(at(7.0));
            w.answer_for_test("scene", io());
            assert_eq!(w.camera, None, "fitted to the sheet that came");
            // Drawn, it keeps where it is moved to.
            w.moved(at(9.0));
            w.ask_scene();
            w.answer_for_test("scene", io());
            assert_eq!(w.camera, Some(at(9.0)));
            // Back by the block's row, which is its first sheet.
            w.choose_sheet("top".into(), None, None);
            w.moved(at(9.0));
            w.answer_for_test("scene", small());
            assert_eq!(w.camera, None, "the block's first sheet");
            w.moved(at(5.0));
        }
    }

    #[test]
    fn cameras_turn_between_millimetres_and_nanometres() {
        let c = Camera {
            centre: [12.5, -3.0],
            zoom: 4.0,
        };
        let n = to_nm(&c);
        assert_eq!(
            n,
            json!({"centre_nm": [12_500_000, -3_000_000], "zoom_nm_per_pt": 250_000})
        );
        assert_eq!(from_nm(([12_500_000, -3_000_000], 250_000)), c);
    }

    #[test]
    fn a_throttle_sends_the_last_value_at_most_every_150_ms() {
        let t0 = Instant::now();
        let mut t = Throttle::default();
        assert!(!t.ready(t0), "nothing due");
        t.due();
        assert!(t.ready(t0));
        t.due();
        assert!(!t.ready(t0 + Duration::from_millis(100)));
        assert!(t.ready(t0 + SELECT_EVERY));
        assert_eq!(t.wait(t0 + SELECT_EVERY), None);
        t.due();
        assert_eq!(
            t.wait(t0 + SELECT_EVERY + Duration::from_millis(50)),
            Some(Duration::from_millis(100))
        );
    }

    fn at(sheet: &str, camera: i64, by: Option<&str>) -> SheetView {
        SheetView {
            block: Some("top".into()),
            sheet: Some(sheet.into()),
            camera: Some(([camera, 0], 100)),
            shown_by: by.map(str::to_owned),
            ..Default::default()
        }
    }

    #[test]
    fn a_window_adopts_shows_it_didn_t_send() {
        let mut sent = Sent::default();
        let start = at("s1", 0, Some("me"));
        sent.set(at("s1", 0, None));
        assert!(
            !sent.adopts(None, &start, "me", true),
            "its own view comes back"
        );
        let go = at("s2", 0, Some("me"));
        assert!(
            sent.adopts(Some(&start), &go, "me", false),
            "its own Go to, always"
        );
        let agent = at("s2", 0, Some("agent"));
        assert!(sent.adopts(Some(&start), &agent, "me", true));
        assert!(
            !sent.adopts(Some(&start), &agent, "me", false),
            "ui.follow_shows off"
        );
        assert!(
            !sent.adopts(Some(&agent), &agent, "me", true),
            "a notification that leaves the view as it was"
        );
        let empty = SheetView::default();
        assert!(
            !sent.adopts(Some(&start), &empty, "me", true),
            "a view that shows nothing"
        );
    }

    #[test]
    fn an_older_send_s_echo_is_never_adopted() {
        // The window sends a view without a camera, then (the canvas
        // laid out) with one: the first's echo arrives after the second
        // went.
        let mut sent = Sent::default();
        let mut bare = at("s1", 0, None);
        bare.camera = None;
        sent.set(bare.clone());
        sent.set(at("s1", 5, None));
        let mut echo = bare;
        echo.shown_by = Some("me".into());
        assert!(!sent.adopts(None, &echo, "me", true));
        assert!(!sent.adopts(Some(&echo), &at("s1", 5, Some("me")), "me", true));
    }

    #[test]
    fn r1_r2_r1_adopts_each() {
        // An agent's shows, the window sending where each left it.
        let mut sent = Sent::default();
        let (r1, r2) = (at("s1", 7, Some("agent")), at("s2", 3, Some("agent")));
        let mut was = at("s1", 0, Some("me"));
        for v in [&r1, &r2, &r1] {
            assert!(sent.adopts(Some(&was), v, "me", true), "{v:?}");
            sent.set(SheetView {
                shown_by: None,
                ..v.clone()
            });
            let echo = SheetView {
                shown_by: Some("me".into()),
                ..v.clone()
            };
            assert!(!sent.adopts(Some(v), &echo, "me", true), "its echo");
            was = echo;
        }
        // The same agent show twice, nothing between: nothing moves.
        assert!(!sent.adopts(Some(&r1), &r1, "me", true));
    }

    #[test]
    fn opening_a_board_asks_its_scene_and_opens_the_tile() {
        let mut w = Window::for_test();
        w.answer_for_test(
            "board.list",
            json!({"boards": [{"id": "b", "name": "buck", "design": "d"}]}),
        );
        assert_eq!(w.nav.boards, vec![("b".into(), "buck".into(), "d".into())]);
        w.show_board("b");
        assert!(
            w.sent_for_test()
                .iter()
                .any(|r| r.method == "board.scene" && r.params["board"] == "b")
        );
        assert!(w.take_open_board());
    }

    #[test]
    fn changes_ask_boards_only_when_the_project_has_one() {
        let diffs = |w: &mut Window| -> Vec<Value> {
            w.sent_for_test()
                .into_iter()
                .filter(|r| r.method == "diff")
                .map(|r| r.params)
                .collect()
        };
        let mut w = Window::for_test();
        w.sent_for_test();
        w.blink.follow(Some("HEAD"));
        w.ask_changes();
        let asked = diffs(&mut w);
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert!(!w.changes.as_ref().unwrap().wants_boards);
        let mut w = Window::for_test();
        w.nav.boards = vec![("b".into(), "buck".into(), "supply".into())];
        w.sent_for_test();
        w.blink.follow(Some("HEAD"));
        w.ask_changes();
        let asked = diffs(&mut w);
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert_eq!(asked[2], json!({"from": "HEAD", "boards": true}));
        assert!(w.changes.as_ref().unwrap().wants_boards);
    }

    #[test]
    fn the_board_is_asked_as_the_blink_says_and_whole_when_the_mode_changes() {
        let mut w = Window::for_test();
        w.show_board("b");
        let last = |w: &mut Window| {
            w.sent_for_test()
                .into_iter()
                .rfind(|r| r.method == "board.scene")
                .map(|r| r.params)
        };
        assert_eq!(
            last(&mut w).unwrap(),
            json!({"board": "b", "planes": "binary"})
        );
        let whole = json!({
            "id": "b", "name": "buck", "revision": "r1", "bbox": [0, 0, 10, 10], "token": "t1",
            "layers": [], "owners": [], "ratsnest": [], "findings": [], "unplaced": [],
        });
        w.answer_bytes_for_test(whole.clone(), Vec::new());
        assert!(w.board.as_ref().unwrap().error.is_none());
        // Plain again: since its token.
        w.ask_board();
        assert_eq!(last(&mut w).unwrap()["since"], "t1");
        w.answer_bytes_for_test(
            json!({"id": "b", "name": "buck", "revision": "r1", "bbox": [0, 0, 10, 10],
            "token": "t1", "since": "t1", "removed": [], "layers": [], "owners": [], "ratsnest": [],
            "findings": [], "unplaced": []}),
            Vec::new(),
        );
        // A compare starts: asked whole, with the compare.
        w.blink.follow(Some("HEAD"));
        w.compare_moved();
        let a = last(&mut w).unwrap();
        assert_eq!(a["compare"], "HEAD");
        assert!(a.get("since").is_none() && a.get("have").is_none(), "{a}");
        let mut compared = whole.clone();
        compared["against"] = json!({"rev": "HEAD", "commit": "abc"});
        compared["marks"] = json!({});
        compared["token"] = json!("t2");
        w.answer_bytes_for_test(compared, Vec::new());
        assert!(
            w.board
                .as_ref()
                .unwrap()
                .scene
                .as_ref()
                .unwrap()
                .compare
                .is_some()
        );
        // The same mode again: since its token.
        w.ask_board();
        let a = last(&mut w).unwrap();
        assert_eq!(
            (a["compare"].clone(), a["since"].clone()),
            (json!("HEAD"), json!("t2"))
        );
        w.answer_bytes_for_test(json!({"id": "b", "name": "buck", "revision": "r1", "bbox": [0, 0, 10, 10],
            "token": "t2", "since": "t2", "removed": [], "layers": [], "owners": [], "ratsnest": [],
            "findings": [], "unplaced": [], "against": {"rev": "HEAD", "commit": "abc"}, "marks": {}}), Vec::new());
        // The revision's side: `rev`, whole.
        w.side(crate::core::compare::Side::Rev);
        let a = last(&mut w).unwrap();
        assert_eq!(a["rev"], "HEAD");
        assert!(
            a.get("compare").is_none() && a.get("since").is_none(),
            "{a}"
        );
    }

    #[test]
    fn a_board_is_asked_in_bytes_then_since_its_token() {
        let mut w = Window::for_test();
        w.show_board("b");
        let asked: Vec<Asked> = w
            .sent_for_test()
            .into_iter()
            .filter(|r| r.method == "board.scene")
            .collect();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].params, json!({"board": "b", "planes": "binary"}));
        let answer = |owners: Value, extra: Value, polys: &[Vec<Vec<[i64; 2]>>]| {
            let mut bytes = Vec::new();
            for p in polys {
                ryueda::board::scene::encode_polygons(&mut bytes, std::slice::from_ref(p));
            }
            let mut v = json!({
                "id": "b", "name": "buck", "revision": "r1", "bbox": [0, 0, 10, 10],
                "layers": [{"name": "copper.top", "side": "top", "colour": [1, 2, 3], "alpha": 200}],
                "owners": owners, "ratsnest": [], "findings": [], "unplaced": [],
                "binary": {"encoding": crate::core::board::PLANES, "length": bytes.len()},
            });
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            (v, bytes)
        };
        let tri = |d: i64| vec![vec![[0, 0], [d, 0], [d, d]]];
        let owner = |r: &str, h: &str| json!({"ref": r, "kind": "track", "net": null, "bbox": [0, 0, 1, 1], "hash": h, "layers": ["copper.top"]});
        let (v, bytes) = answer(
            json!([owner("b:track/a", "ha"), owner("b:track/b", "hb")]),
            json!({"token": "t1"}),
            &[tri(1), tri(2)],
        );
        w.answer_bytes_for_test(v, bytes);
        let b = w.board.as_ref().unwrap();
        assert!(b.error.is_none(), "{:?}", b.error);
        let held = b.scene.as_ref().unwrap();
        assert_eq!(held.token.as_deref(), Some("t1"));
        assert_eq!(held.owners["b:track/b"].layers["copper.top"], vec![tri(2)]);
        // Asked again: since the token, and only b's change and a's going
        // arrive.
        w.ask_board();
        let again = w.sent_for_test();
        assert_eq!(
            again.last().unwrap().params,
            json!({"board": "b", "planes": "binary", "since": "t1"})
        );
        let (v, bytes) = answer(
            json!([owner("b:track/b", "hb2"), owner("b:track/c", "hc")]),
            json!({"token": "t2", "since": "t1", "removed": ["b:track/a"]}),
            &[tri(5), tri(6)],
        );
        w.answer_bytes_for_test(v, bytes);
        let held = w.board.as_ref().unwrap().scene.as_ref().unwrap();
        assert_eq!(held.token.as_deref(), Some("t2"));
        assert_eq!(
            held.owners.keys().collect::<Vec<_>>(),
            ["b:track/b", "b:track/c"]
        );
        assert_eq!(held.owners["b:track/b"].layers["copper.top"], vec![tri(5)]);
        // A delta since a token the window doesn't hold keeps the scene,
        // with why, and the next ask is whole.
        w.ask_board();
        w.sent_for_test();
        let (v, bytes) = answer(
            json!([]),
            json!({"token": "t9", "since": "t8", "removed": []}),
            &[],
        );
        w.answer_bytes_for_test(v, bytes);
        let b = w.board.as_ref().unwrap();
        assert!(b.error.is_some());
        assert_eq!(b.scene.as_ref().unwrap().owners.len(), 2);
        w.ask_board();
        assert_eq!(
            w.sent_for_test().last().unwrap().params,
            json!({"board": "b", "planes": "binary"})
        );
    }

    /// A `participant.changed` for the human `id`, whose view is `view`.
    fn participant(id: &str, view: Value) -> Value {
        let mut p =
            json!({"id": id, "kind": "human", "name": id, "selection": [], "highlights": []});
        for (k, v) in view.as_object().into_iter().flatten() {
            p[k] = v.clone();
        }
        json!({"participant": p})
    }

    #[test]
    fn a_shown_board_is_adopted_and_an_echo_of_its_own_isnt() {
        let mut w = Window::for_test_as("me");
        w.note_for_test(
            "participant.changed",
            participant(
                "me",
                json!({"board": {"id": "b", "side": "top",
                "camera": {"centre_nm": [1, 2], "zoom_nm_per_pt": 50_000}}, "shown_by": "agent"}),
            ),
        );
        assert_eq!(w.board.as_ref().unwrap().id, "b");
        assert!(w.take_open_board());
        // The window pans, sends its view, and hears it back: not adopted again.
        w.board_moved_for_test([5, 5], 60_000);
        let sent = w.tick_for_test();
        assert!(
            sent.iter()
                .any(|r| r.method == "view.set" && r.params["board"]["id"] == "b")
        );
        w.note_for_test(
            "participant.changed",
            participant(
                "me",
                json!({"board": {"id": "b", "side": "top",
                "camera": {"centre_nm": [5, 5], "zoom_nm_per_pt": 60_000}}, "shown_by": "me"}),
            ),
        );
        assert!(!w.take_open_board(), "its own echo");
    }

    /// The board view a window sent, as the session echoes it, and where a
    /// Go to R1 lands (#2543).
    fn board_then_r1() -> (Window, Value, Value) {
        let mut w = Window::for_test_as("me");
        w.show_board("b");
        w.board_active(true);
        w.board_moved_for_test([5, 5], 60_000);
        assert!(
            w.tick_for_test().iter().any(|r| r.method == "view.set"),
            "the board's view goes"
        );
        assert!(w.take_open_board());
        let echo = json!({"board": {"id": "b", "side": "top",
            "camera": {"centre_nm": [5, 5], "zoom_nm_per_pt": 60_000}}, "shown_by": "me"});
        let r1 = json!({"design": null, "block": "top", "sheet": "s1", "layer": null,
            "camera": {"centre_nm": [7, 8], "zoom_nm_per_pt": 40_000}, "board": null,
            "shown_by": "me"});
        (w, echo, r1)
    }

    #[test]
    fn a_late_echo_after_a_go_to_leaves_its_sheet_in_front() {
        let (mut w, echo, r1) = board_then_r1();
        w.go_to("top/r1");
        w.note_for_test("participant.changed", participant("me", echo));
        assert!(!w.take_open_board(), "its own board view, come back late");
        w.note_for_test("participant.changed", participant("me", r1.clone()));
        w.answer_for_test("view.show", json!({"ref": "top/r1", "view": r1}));
        assert!(w.take_open_sheet() && !w.take_open_board());
        assert!(!w.board_active);
        assert_eq!(w.selection, ["top/r1"]);
    }

    #[test]
    fn a_go_to_s_answer_shows_where_it_landed() {
        // The answer first, then the session's word of it, which moves
        // nothing: the window may have panned since.
        let (mut w, _, r1) = board_then_r1();
        w.go_to("top/r1");
        w.answer_for_test("view.show", json!({"ref": "top/r1", "view": r1.clone()}));
        assert!(w.take_open_sheet() && !w.take_open_board());
        assert_eq!(w.shown.sheet.as_deref(), Some("s1"));
        assert_eq!(w.camera, Some(from_nm(([7, 8], 40_000))));
        w.note_for_test("participant.changed", participant("me", r1.clone()));
        assert!(!w.take_open_sheet(), "taken once");
        // Panned, then the same Go to again: it moves back, though the
        // window once sent that very view.
        w.camera = Some(from_nm(([9, 9], 40_000)));
        w.go_to("top/r1");
        w.answer_for_test("view.show", json!({"ref": "top/r1", "view": r1}));
        assert_eq!(w.camera, Some(from_nm(([7, 8], 40_000))));
        assert!(w.take_open_sheet());
    }

    #[test]
    fn the_last_tile_shown_is_the_one_in_front() {
        // Both within one frame: the app would open the Board tile last.
        let mut w = Window::for_test_as("me");
        w.show_board("b");
        w.choose_sheet("top".into(), Some("s1".into()), None);
        assert!(!w.take_open_board() && w.take_open_sheet());
        w.choose_sheet("top".into(), Some("s1".into()), None);
        w.show_board("b");
        assert!(!w.take_open_sheet() && w.take_open_board());
    }

    #[test]
    fn following_adopts_the_board_and_the_sheet_sends_clear_it() {
        let mut w = Window::for_test_as("me");
        w.follow_shows = false;
        let agent = json!({"block": "top", "sheet": "s1", "board": {"id": "b", "side": "bottom",
            "camera": {"centre_nm": [7, 8], "zoom_nm_per_pt": 40_000}}, "shown_by": "agent"});
        let mut a = participant("agent", agent);
        a["participant"]["kind"] = json!("agent");
        w.note_for_test("participant.changed", a);
        assert!(w.board.is_none(), "not followed, not shown to me");
        w.follow(Some("agent".into()));
        let b = w.board.as_ref().unwrap();
        assert_eq!((b.id.as_str(), b.side), ("b", BoardSide::Bottom));
        assert_eq!(b.camera, Some(from_nm(([7, 8], 40_000))));
        assert!(w.take_open_board());
        assert_eq!(w.shown.sheet.as_deref(), Some("s1"));
        // Unfollowed, the person picks the Sheet tab: the sheet goes,
        // which clears the session's board.
        w.follow(None);
        w.board_active(false);
        let sent = w.tick_for_test();
        let set = sent.iter().find(|r| r.method == "view.set").unwrap();
        assert!(set.params.get("board").is_none() && set.params["sheet"] == "s1");
        // And the Board tab again: the board goes.
        w.board_active(true);
        let sent = w.tick_for_test();
        let set = sent.iter().find(|r| r.method == "view.set").unwrap();
        assert_eq!(set.params["board"]["side"], "bottom");
        assert_eq!(
            set.params["board"]["camera"],
            json!({"centre_nm": [7, 8], "zoom_nm_per_pt": 40_000})
        );
        assert!(
            Request::from_rpc("view.set", Some(set.params.clone())).is_ok(),
            "{}",
            set.params
        );
    }

    #[test]
    fn a_board_place_s_echo_is_never_adopted_but_another_side_is() {
        let board = |side, by: &str| SheetView {
            board: Some(crate::core::people::BoardView {
                id: "b".into(),
                side,
                camera: Some(([0, 0], 100)),
                ..Default::default()
            }),
            shown_by: Some(by.into()),
            ..Default::default()
        };
        let mut sent = Sent::default();
        sent.set(board(BoardSide::Top, "me"));
        assert!(!sent.adopts(None, &board(BoardSide::Top, "me"), "me", true));
        assert!(sent.adopts(None, &board(BoardSide::Bottom, "me"), "me", false));
        assert!(sent.adopts(None, &board(BoardSide::Top, "agent"), "me", true));
    }

    /// A board scene (JSON planes, no token) of two pads, with findings
    /// `ids` on them.
    fn scene_with_findings(ids: &[&str]) -> Value {
        let owner = |r: &str, x: i64| {
            json!({"ref": r, "kind": "pad", "net": "n1", "bbox": [x, 0, x + 1_000_000, 1_000_000],
                "hash": format!("h{x}"),
                "layers": {"copper.top": [[[[x, 0], [x + 1_000_000, 0], [x + 1_000_000, 1_000_000]]]]}})
        };
        let findings: Vec<Value> = ids
            .iter()
            .map(|id| json!({"id": id, "code": "drc_clearance", "severity": "error",
                "message": "m", "refs": ["b:R1/1", "b:R2/1"], "at": [500_000, 500_000], "waived": false}))
            .collect();
        json!({"id": "b", "name": "buck", "revision": "r1", "bbox": [0, 0, 6_000_000, 1_000_000],
            "layers": [{"name": "copper.top", "side": "top", "colour": [1, 2, 3], "alpha": 200}],
            "owners": [owner("b:R1/1", 0), owner("b:R2/1", 5_000_000)],
            "ratsnest": [], "findings": findings, "unplaced": []})
    }

    /// A board item's row (plan 14.C), concerning board `b`'s two pads.
    fn board_row() -> crate::core::merge::Row {
        crate::core::merge::rows(&json!({"conflicts": [{
            "id": "board:b/f1", "kind": "board_clash", "cause": "both", "message": "m",
            "files": [], "choices": [], "repairs": [],
            "concerns": {"board": "b", "refs": ["b:R1/1", "b:R2/1"]}}]}))
        .remove(0)
    }

    #[test]
    fn a_board_rows_show_opens_the_board_and_frames_its_refs() {
        let mut w = Window::for_test();
        let row = board_row();
        w.show_conflict(&row);
        assert_eq!(w.board.as_ref().map(|b| b.id.as_str()), Some("b"));
        assert!(w.take_open_board() && w.board_active);
        assert_eq!(w.selection, row.refs);
        assert_eq!(w.board.as_ref().unwrap().frame_refs, row.refs);
        w.answer_for_test("board.scene", scene_with_findings(&[]));
        let b = w.board.as_ref().unwrap();
        assert!(b.frame_refs.is_empty(), "framed once");
        let m = crate::core::board::FRAME_MARGIN;
        assert_eq!(b.frame, Some([-m, -m, 6_000_000 + m, 1_000_000 + m]));
    }

    #[test]
    fn show_theirs_on_a_board_row_asks_the_board_at_their_commit() {
        let mut w = Window::for_test();
        *w.merge = Some(Merge::of(
            json!({"step": "merge", "clean": false, "conflicts": [],
            "ours": {"commit": "o1"}, "theirs": {"commit": "t1"}, "base": {"commit": null}}),
        ));
        w.show_side(&board_row(), "theirs");
        let asked = w
            .sent_for_test()
            .into_iter()
            .rfind(|r| r.method == "board.scene")
            .expect("the board asked");
        assert_eq!(asked.params["board"], "b");
        assert_eq!(asked.params["rev"], "t1");
        assert!(w.board_read_only());
    }

    #[test]
    fn board_checked_updates_the_boards_findings_and_asks_the_scene() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.answer_for_test("board.scene", scene_with_findings(&["f1", "f2"]));
        w.note_for_test("board.checked", json!({"board": "board/b", "revision": "r2",
            "delta": {"added": [{"id": "f3", "code": "drc_clearance", "severity": "error", "refs": ["b:R1/1"], "message": "m"}],
                      "removed": ["f1"]}, "errors": 2, "warnings": 0, "waived": 0}));
        let ids: Vec<_> = w
            .board
            .as_ref()
            .unwrap()
            .scene
            .as_ref()
            .unwrap()
            .findings
            .iter()
            .map(|f| f.id.clone())
            .collect();
        // In the scene's order, not appended (#2090): one code, and f3's
        // references (`b:R1/1`) come before f2's (`b:R1/1`, `b:R2/1`).
        assert_eq!(ids, ["f3", "f2"]);
        assert!(
            w.sent_for_test()
                .iter()
                .any(|r| r.method == "board.scene" && r.params["have"].is_array())
        );
    }

    #[test]
    fn a_scene_of_the_same_revision_with_a_new_finding_and_link_is_cut_again() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.answer_for_test("board.scene", scene_with_findings(&[]));
        let drawn = |w: &Window, group: &str| {
            let cut = w.board.as_ref().unwrap().cut.as_ref().unwrap();
            cut.overlays
                .owners
                .get(group)
                .is_some_and(|r| !r.is_empty())
        };
        assert!(!drawn(&w, "error") && !drawn(&w, "ratsnest"));
        let top = |w: &Window| {
            let cut = w.board.as_ref().unwrap().cut.as_ref().unwrap();
            std::sync::Arc::clone(&cut.layers["copper.top"])
        };
        let before = top(&w);
        // A change to the design alone: the board folder's revision is
        // the same, but a finding and a ratsnest link are new.
        let mut v = scene_with_findings(&["f1"]);
        v["ratsnest"] = json!([{"net": "n1", "a": "b:R1/1", "a_at": [500_000, 500_000],
            "b": "b:R2/1", "b_at": [5_500_000, 500_000]}]);
        w.show_board("b");
        w.answer_for_test("board.scene", v);
        assert!(drawn(&w, "error"), "the new finding is drawn");
        assert!(drawn(&w, "ratsnest"), "the new link is drawn");
        assert!(
            std::sync::Arc::ptr_eq(&before, &top(&w)),
            "the owners didn't change, so their fans are kept"
        );
    }

    #[test]
    fn another_boards_check_does_nothing_and_an_error_greys_the_tile() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.answer_for_test("board.scene", scene_with_findings(&["f1"]));
        w.sent_for_test();
        w.note_for_test(
            "board.checked",
            json!({"board": "board/other", "revision": "r2",
                "delta": {"added": [], "removed": ["f1"]}, "errors": 0, "warnings": 0, "waived": 0}),
        );
        assert!(w.sent_for_test().is_empty());
        let b = w.board.as_ref().unwrap();
        assert_eq!(b.scene.as_ref().unwrap().findings.len(), 1);
        assert!(b.error.is_none());
        w.note_for_test(
            "board.checked",
            json!({"board": "board/b", "revision": "r3",
                "error": {"code": "board_not_found", "message": "gone"}}),
        );
        let b = w.board.as_ref().unwrap();
        assert_eq!(b.error.as_ref().unwrap().message, "gone");
        assert_eq!(b.scene.as_ref().unwrap().findings.len(), 1, "kept, greyed");
    }

    #[test]
    fn a_board_finding_s_show_frames_it_and_selects_its_refs() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.answer_for_test("board.scene", scene_with_findings(&["f1"]));
        let f = w.board.as_ref().unwrap().scene.as_ref().unwrap().findings[0].clone();
        w.show_board_finding(&f);
        assert_eq!(w.selection, ["b:R1/1", "b:R2/1"]);
        let frame = w.board.as_ref().unwrap().frame.unwrap();
        assert!(frame[0] < 500_000 && frame[2] > 500_000, "{frame:?}");
        // Without a point, its refs' boxes.
        let mut g = f.clone();
        g.at = None;
        w.show_board_finding(&g);
        let frame = w.board.as_ref().unwrap().frame.unwrap();
        assert!(frame[0] <= 0 && frame[2] >= 6_000_000, "{frame:?}");
    }

    #[test]
    fn a_board_owner_s_properties_come_from_board_show_and_two_are_measured() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.answer_for_test("board.scene", scene_with_findings(&[]));
        w.sent_for_test();
        w.pick(Some("b:R1/1".into()), false);
        let sent = w.sent_for_test();
        let show = sent.iter().find(|r| r.method == "board.show").unwrap();
        assert_eq!(show.params["board"], "b");
        assert_eq!(show.params["pads"], true);
        assert_eq!(
            (
                &show.params["pours"],
                &show.params["tracks"],
                &show.params["vias"]
            ),
            (&json!(true), &json!(true), &json!(true))
        );
        assert!(Request::from_rpc("board.show", Some(show.params.clone())).is_ok());
        assert!(!sent.iter().any(|r| r.method == "component.show"));
        w.answer_for_test(
            "board.show",
            json!({"reference": "board/b", "pads": [
                {"reference": "b:R1/1", "occurrence": "r1", "number": "1", "net": "n1"}]}),
        );
        let rows = &w.props.as_ref().unwrap().rows;
        assert!(rows.contains(&("Net".into(), "n1".into())), "{rows:?}");
        assert!(rows.contains(&("Part".into(), "b:R1".into())), "{rows:?}");
        w.pick(Some("b:R2/1".into()), true);
        let sent = w.sent_for_test();
        let m = sent.iter().find(|r| r.method == "board.measure").unwrap();
        assert_eq!(
            (m.params["a"].as_str(), m.params["b"].as_str()),
            (Some("b:R1/1"), Some("b:R2/1"))
        );
        w.answer_for_test("board.show", json!({"reference": "board/b", "pads": []}));
        w.answer_for_test(
            "board.measure",
            json!({"closest": {"distance_nm": 4_000_000, "layer": "copper.top",
                "clearance": {"value": 200_000, "source": "preset"}, "under": false}}),
        );
        let rows = &w.props.as_ref().unwrap().rows;
        assert!(
            rows.contains(&("Distance".into(), "4 mm".into())),
            "{rows:?}"
        );
        assert!(
            rows.contains(&("Clearance".into(), "0.2 mm".into())),
            "{rows:?}"
        );
        assert!(rows.contains(&("Rule".into(), "preset".into())), "{rows:?}");
    }

    /// `project.changed` naming board `b` at `revision`.
    fn board_changed(revision: &str) -> Value {
        json!({"changed": ["board/b"], "revisions": {"board/b": revision}})
    }

    /// The board scenes the window sent since the last look.
    fn scenes_sent(w: &mut Window) -> Vec<Asked> {
        w.sent_for_test()
            .into_iter()
            .filter(|r| r.method == "board.scene")
            .collect()
    }

    #[test]
    fn a_change_to_the_shown_board_asks_since_its_token_and_a_lost_one_asks_whole() {
        let mut w = Window::for_test();
        w.show_board("b");
        let mut v = scene_with_findings(&[]);
        v["token"] = json!("t1");
        w.answer_for_test("board.scene", v);
        w.sent_for_test();
        w.note_for_test("project.changed", board_changed("r2"));
        let r = scenes_sent(&mut w).pop().expect("a board.scene");
        assert_eq!(
            r.params,
            json!({"board": "b", "planes": "binary", "since": "t1"})
        );
        // A delta since a token the window doesn't hold: asked whole.
        w.answer_for_test(
            "board.scene",
            json!({"id": "b", "revision": "r2", "token": "t3", "since": "t9", "removed": [], "owners": []}),
        );
        let again = scenes_sent(&mut w).pop().expect("asked again");
        assert_eq!(again.params, json!({"board": "b", "planes": "binary"}));
        // That whole ask failing too isn't asked again.
        w.answer_for_test("board.scene", json!({"owners": "not a list"}));
        assert!(scenes_sent(&mut w).is_empty());
        w.note_for_test(
            "project.changed",
            json!({"changed": ["board/other"], "revisions": {"board/other": "x"}}),
        );
        assert!(
            scenes_sent(&mut w).is_empty(),
            "another board's change asks no board.scene"
        );
    }

    #[test]
    fn a_change_to_a_scene_without_a_token_asks_with_have_and_a_lost_hash_asks_whole() {
        let mut w = Window::for_test();
        w.show_board("b");
        w.answer_for_test("board.scene", scene_with_findings(&[]));
        w.sent_for_test();
        w.note_for_test("project.changed", board_changed("r2"));
        let r = scenes_sent(&mut w).pop().expect("a board.scene");
        assert!(r.params.get("since").is_none());
        assert_eq!(r.params["have"].as_array().unwrap().len(), 2);
        w.answer_for_test(
            "board.scene",
            json!({"id": "b", "revision": "r2", "owners": [{"ref": "b:R1/1", "hash": "unknown"}]}),
        );
        let again = scenes_sent(&mut w).pop().expect("asked again");
        assert!(again.params.get("have").is_none(), "{:?}", again.params);
        assert!(again.params.get("since").is_none(), "{:?}", again.params);
    }

    #[test]
    fn one_board_scene_is_in_flight_and_a_change_meanwhile_asks_after_it() {
        let mut w = Window::for_test();
        w.show_board("b");
        let mut v = scene_with_findings(&[]);
        v["token"] = json!("t1");
        w.answer_for_test("board.scene", v);
        w.sent_for_test();
        w.note_for_test("project.changed", board_changed("r2"));
        assert_eq!(scenes_sent(&mut w).len(), 1);
        w.note_for_test("project.changed", board_changed("r3"));
        assert!(scenes_sent(&mut w).is_empty(), "one in flight");
        let mut v = scene_with_findings(&[]);
        v["revision"] = json!("r2");
        v["token"] = json!("t2");
        w.answer_for_test("board.scene", v);
        let r = scenes_sent(&mut w);
        assert_eq!(r.len(), 1, "the change meanwhile asked after the answer");
        assert_eq!(r[0].params["since"], "t2");
        let mut v = scene_with_findings(&[]);
        v["revision"] = json!("r3");
        v["token"] = json!("t3");
        w.answer_for_test("board.scene", v);
        assert!(scenes_sent(&mut w).is_empty(), "nothing more was due");
    }

    #[test]
    fn one_write_s_check_and_change_ask_one_board_scene() {
        let checked = json!({"board": "board/b", "revision": "r2",
            "delta": {"added": [], "removed": []}, "errors": 0, "warnings": 0, "waived": 0});
        for checked_first in [true, false] {
            let mut w = Window::for_test();
            w.show_board("b");
            let mut v = scene_with_findings(&[]);
            v["token"] = json!("t1");
            w.answer_for_test("board.scene", v);
            w.sent_for_test();
            if checked_first {
                w.note_for_test("board.checked", checked.clone());
                w.note_for_test("project.changed", board_changed("r2"));
            } else {
                w.note_for_test("project.changed", board_changed("r2"));
                w.note_for_test("board.checked", checked.clone());
            }
            assert_eq!(
                scenes_sent(&mut w).len(),
                1,
                "checked first: {checked_first}"
            );
            let mut v = scene_with_findings(&[]);
            v["revision"] = json!("r2");
            v["token"] = json!("t2");
            w.answer_for_test("board.scene", v);
            assert!(
                scenes_sent(&mut w).is_empty(),
                "nothing due after it, checked first: {checked_first}"
            );
            // A later check of the same revision (a waiver moved) asks.
            w.note_for_test("board.checked", checked.clone());
            assert_eq!(scenes_sent(&mut w).len(), 1);
        }
    }

    /// The Library tile's previews say which object they draw (#1966),
    /// and a theme change asks the symbol again in its colours (#1968).
    #[test]
    fn library_previews_follow_the_part_and_the_theme() {
        use crate::core::library::Kind;
        let mut w = Window::for_test();
        let fp = crate::core::board::tests::fixture("full");
        let mut drawn = Vec::new();
        for (id, footprint) in [("u", "hsop8"), ("r", "r0402")] {
            w.library_choose(Kind::Libcomp, &format!("lib/self/libcomp/{id}"));
            w.answer_for_test(
                "libcomp.show",
                json!({"libcomp": {"symbol": {"id": id},
                                   "footprints": [{"footprint": {"id": footprint}}]}}),
            );
            w.answer_for_test("symbol.scene", crate::core::scene::tests::small());
            w.answer_for_test("footprint.scene", fp.clone());
            let p = &w.library.page;
            assert!(p.footprint.is_some());
            drawn.push((p.symbol_of.clone(), p.footprint_of.clone()));
        }
        assert_eq!(
            drawn,
            [
                (
                    Some("lib/self/symbol/u".to_owned()),
                    Some("lib/self/footprint/hsop8".to_owned())
                ),
                (
                    Some("lib/self/symbol/r".to_owned()),
                    Some("lib/self/footprint/r0402".to_owned())
                ),
            ]
        );
        w.sent_for_test();
        w.set_dark(true);
        let asked: Vec<Value> = w
            .sent_for_test()
            .into_iter()
            .filter(|a| a.method == "symbol.scene")
            .map(|a| a.params)
            .collect();
        assert_eq!(
            asked,
            [json!({"symbol": "lib/self/symbol/r", "theme": "dark"})]
        );
    }

    /// The 3D tile's asks (ryueda 19.F).
    mod model3d {
        use super::*;

        fn answer(token: &str, meshes: &[(&str, &str)]) -> Value {
            let mut v = crate::core::view3d::tests::answer(false);
            v["token"] = json!(token);
            v["meshes"] = meshes
                .iter()
                .map(|(k, s)| json!({"key": k, "state": s}))
                .collect();
            v
        }

        fn sent(w: &mut Window, method: &str) -> Vec<Asked> {
            w.sent_for_test()
                .into_iter()
                .filter(|r| r.method == method)
                .collect()
        }

        /// One triangle's mesh, as `board.model_mesh` sends it.
        fn mesh_bytes() -> Vec<u8> {
            use ryu_mcad::mesh::{WireBody, WireFace, WireMesh, encode};
            encode(
                &[WireBody {
                    feature: "model".into(),
                    hash: "0".repeat(64),
                    mesh: Ok(WireMesh {
                        origin: [0.0; 3],
                        chord: 1e-5,
                        angle: 0.3,
                        positions: vec![[0.0, 0.0, 0.0], [0.001, 0.0, 0.0], [0.0, 0.001, 0.0]],
                        corners: vec![
                            (0, [0.0, 0.0, 1.0]),
                            (1, [0.0, 0.0, 1.0]),
                            (2, [0.0, 0.0, 1.0]),
                        ],
                        triangles: vec![[0, 1, 2]],
                        faces: vec![WireFace {
                            name: [7; 16],
                            corners: (0, 3),
                            triangles: (0, 1),
                        }],
                        edges: vec![],
                        vertices: vec![],
                        faults: vec![],
                    }),
                }],
                false,
            )
        }

        fn shown() -> Window {
            let mut w = Window::for_test();
            w.show_board("b");
            w.sent_for_test();
            w.show_3d();
            w
        }

        #[test]
        fn opening_the_tile_asks_model3d_once() {
            let mut w = shown();
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].params, json!({"board": "b"}));
            w.show_3d();
            assert!(
                sent(&mut w, "board.model3d").is_empty(),
                "shown again, held"
            );
        }

        #[test]
        fn a_cached_mesh_is_asked_once_and_drawn() {
            let mut w = shown();
            w.answer_for_test(
                "board.model3d",
                answer("t1", &[("k1", "cached"), ("k2", "pending")]),
            );
            let r = sent(&mut w, "board.model_mesh");
            assert_eq!(r.len(), 1, "the cached one alone");
            assert_eq!(r[0].params, json!({"key": "k1"}));
            // Answered again meanwhile: not asked twice.
            w.note_for_test(
                "board.checked",
                json!({"board": "board/b", "revision": "r1", "delta": {}}),
            );
            w.answer_for_test("board.model3d", json!({"board": "board/b", "token": "t1", "since": "t1",
                                                      "meshes": [{"key": "k1", "state": "cached"}]}));
            assert!(sent(&mut w, "board.model_mesh").is_empty());
            w.answer_bytes_of_for_test(
                "board.model_mesh",
                json!({"key": "k1", "looks": [{"solid": "model", "colour": "#ff0000"}]}),
                mesh_bytes(),
            );
            let m = &w.view3d.meshes["k1"];
            assert_eq!(m.vertices.len(), 3);
            assert_eq!(m.vertices[0].colour, [255, 0, 0, 255]);
            assert!(w.view3d.model.is_some());
        }

        #[test]
        fn a_meshed_note_asks_its_mesh_and_a_failure_asks_the_board_whole() {
            let mut w = shown();
            w.answer_for_test(
                "board.model3d",
                answer("t1", &[("k1", "pending"), ("k2", "pending")]),
            );
            assert!(sent(&mut w, "board.model_mesh").is_empty());
            w.note_for_test("model3d.meshed", json!({"key": "k1", "ok": true}));
            let r = sent(&mut w, "board.model_mesh");
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].params["key"], "k1");
            let e = json!({"code": "mesher_failed", "message": "no"});
            w.note_for_test(
                "model3d.meshed",
                json!({"key": "k2", "ok": false, "error": e}),
            );
            assert_eq!(w.view3d.mesh_errors["k2"], e);
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1);
            assert!(
                r[0].params.get("since").is_none(),
                "whole: {:?}",
                r[0].params
            );
            // Another key's note asks nothing.
            w.note_for_test("model3d.meshed", json!({"key": "zz", "ok": true}));
            assert!(w.sent_for_test().is_empty());
        }

        /// A write that moves no finding sends no `board.checked` (the
        /// daemon tells only a moved check), so the 3D tile follows
        /// `project.changed` too: CI's buck saw L1 moved by an agent and
        /// never redrawn in 3D.
        #[test]
        fn a_project_change_asks_model3d_since_the_token() {
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "cached")]));
            w.sent_for_test();
            w.note_for_test(
                "project.changed",
                json!({"changed": ["board/b"], "revisions": {"board/b": "r2"}}),
            );
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1, "asked again");
            assert_eq!(r[0].params["since"], "t1");
        }

        #[test]
        fn board_checked_asks_since_the_token_and_keeps_the_meshes() {
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "cached")]));
            w.answer_bytes_of_for_test(
                "board.model_mesh",
                json!({"key": "k1", "looks": []}),
                mesh_bytes(),
            );
            w.sent_for_test();
            w.note_for_test(
                "board.checked",
                json!({"board": "board/b", "revision": "r2",
                                                    "delta": {"added": [], "removed": []}}),
            );
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].params["since"], "t1");
            // The part moved: the board whole again, its mesh still held.
            let mut v = answer("t2", &[("k1", "cached")]);
            v["parts"][0]["models"][0]["pose"]["t"] = json!([0.016, 0.005, 0.0]);
            w.answer_for_test("board.model3d", v);
            assert!(
                sent(&mut w, "board.model_mesh").is_empty(),
                "no mesh asked again"
            );
            let m = w.view3d.model.as_ref().unwrap();
            assert!((m.parts[0].models[0].matrix[3][0] - 0.006).abs() < 1e-7);
            // Another board's check asks nothing.
            w.note_for_test(
                "board.checked",
                json!({"board": "board/c", "revision": "r3",
                                                    "delta": {"added": [], "removed": []}}),
            );
            assert!(sent(&mut w, "board.model3d").is_empty());
        }

        #[test]
        fn a_pick_in_3d_selects_and_a_selection_marks_its_part() {
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[]));
            w.sent_for_test();
            // What the tile does with a pick: the Board tile's click.
            w.board_click(Some("b1:R1".into()), false);
            // Sent on the next tick, as any pick's selection is.
            let r: Vec<Asked> = w
                .tick_for_test()
                .into_iter()
                .filter(|r| r.method.starts_with("selection."))
                .collect();
            assert_eq!(r.len(), 1, "{r:?}");
            assert!(
                r[0].params.to_string().contains("b1:R1"),
                "{:?}",
                r[0].params
            );
            assert_eq!(w.selection, ["b1:R1"]);
            let m = w.view3d.model.as_ref().unwrap();
            let shown = w.view3d.controls.shown(m, &w.selection, None);
            assert_eq!(shown[0].marked, Some(crate::core::view3d::SELECTED));
            assert_eq!(shown[1].marked, None);
        }

        /// Notes and answers come on connections of their own, so a mesh's
        /// note can overtake the answer that still says it is pending: the
        /// board is asked again, or the model would never be drawn.
        #[test]
        fn a_meshed_note_before_the_answer_it_overtook_isnt_lost() {
            let e = json!({"code": "mesher_failed", "message": "no"});
            for ok in [true, false] {
                // Before the first answer, then during a later ask.
                for held in [false, true] {
                    let mut w = shown();
                    if held {
                        w.answer_for_test("board.model3d", answer("t1", &[("k1", "pending")]));
                        w.note_for_test(
                            "project.changed",
                            json!({"changed": ["board/b"], "revisions": {"board/b": "r2"}}),
                        );
                    }
                    w.sent_for_test();
                    let mut note = json!({"key": "k1", "ok": ok});
                    if !ok {
                        note["error"] = e.clone();
                    }
                    w.note_for_test("model3d.meshed", note);
                    assert!(sent(&mut w, "board.model3d").is_empty(), "one in flight");
                    w.answer_for_test("board.model3d", answer("t2", &[("k1", "pending")]));
                    let r = sent(&mut w, "board.model3d");
                    assert_eq!(r.len(), 1, "asked again: ok {ok}, held {held}");
                    // A failure's placeholders come only with the whole.
                    let since = r[0].params.get("since").and_then(Value::as_str);
                    assert_eq!(since, ok.then_some("t2"), "held {held}");
                    let state = if ok { "cached" } else { "failed" };
                    w.answer_for_test("board.model3d", answer("t2", &[("k1", state)]));
                    let r = w.sent_for_test();
                    assert!(r.iter().all(|r| r.method != "board.model3d"), "settled");
                }
            }
        }

        /// However many notes come while the board is asked, it is asked
        /// once more after each answer and no more; a mesh that always
        /// fails is told once, so it asks once.
        #[test]
        fn many_notes_ask_the_board_once_more_and_a_failing_mesh_doesnt_loop() {
            let mut w = shown();
            w.sent_for_test();
            let e = json!({"code": "mesher_failed", "message": "no"});
            let failed = json!({"key": "k1", "ok": false, "error": e});
            let states = [("k1", "pending"), ("k2", "pending")];
            for round in 0..3 {
                for _ in 0..5 {
                    w.note_for_test("model3d.meshed", failed.clone());
                    w.note_for_test("model3d.meshed", json!({"key": "k2", "ok": true}));
                }
                assert!(sent(&mut w, "board.model3d").is_empty(), "one in flight");
                w.answer_for_test("board.model3d", answer("t1", &states));
                let r = sent(&mut w, "board.model3d");
                assert_eq!(r.len(), 1, "round {round}");
                assert!(r[0].params.get("since").is_none(), "whole");
            }
            // No note since: the last answer, still failed, asks nothing.
            let states = [("k1", "failed"), ("k2", "cached")];
            w.answer_for_test("board.model3d", answer("t1", &states));
            assert!(sent(&mut w, "board.model3d").is_empty());
            for _ in 0..3 {
                w.tick_for_test();
                assert!(sent(&mut w, "board.model3d").is_empty(), "no loop");
            }
        }

        /// The tile's board changed while the old one's ask and note are
        /// in flight: the old answer is dropped, and the new board's own
        /// ask is the only one.
        #[test]
        fn another_board_shown_mid_ask_isnt_mixed_with_the_first() {
            let mut w = shown();
            w.note_for_test("model3d.meshed", json!({"key": "k1", "ok": false}));
            assert!(w.view3d.due && w.view3d.whole);
            w.show_board("c");
            w.sent_for_test();
            w.show_3d();
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1);
            assert_eq!(r[0].params, json!({"board": "c"}));
            assert!(!w.view3d.due && !w.view3d.whole, "the first board's");
            // The first board's answer, by name: the newest is c's.
            let old = Ok(Answer::json(answer("t1", &[("k1", "pending")])));
            w.model3d_answered("b", old);
            assert!(w.view3d.model.is_none());
            w.answer_for_test("board.model3d", answer("t9", &[("k9", "cached")]));
            assert_eq!(w.view3d.model.as_ref().unwrap().meshes[0].0, "k9");
            assert!(sent(&mut w, "board.model3d").is_empty());
        }

        /// A whole ask refused is still owed: the next is whole too, though
        /// a token is held, and its answer takes the refusal back at the
        /// same revision.
        #[test]
        fn a_refused_whole_ask_is_whole_again_and_its_refusal_goes() {
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "pending")]));
            let e = json!({"code": "mesher_failed", "message": "no"});
            w.note_for_test(
                "model3d.meshed",
                json!({"key": "k1", "ok": false, "error": e}),
            );
            let moved = json!({"changed": ["board/b"], "revisions": {"board/b": "r2"}});
            // Refused, then answered with what can't be read.
            for unread in [false, true] {
                w.sent_for_test();
                if unread {
                    w.answer_for_test("board.model3d", json!({"token": "t1", "parts": 7}));
                } else {
                    w.refuse_for_test("board.model3d", Error::new(Code::BoardNotFound, "no board"));
                }
                assert!(w.view3d.error.is_some(), "unread {unread}");
                assert!(sent(&mut w, "board.model3d").is_empty(), "no loop");
                w.note_for_test("project.changed", moved.clone());
                let r = sent(&mut w, "board.model3d");
                assert_eq!(r.len(), 1);
                assert!(r[0].params.get("since").is_none(), "whole: {r:?}");
            }
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "failed")]));
            assert!(w.view3d.error.is_none());
            // Since the token again, refused, and put back as it was.
            w.note_for_test("project.changed", moved.clone());
            assert_eq!(sent(&mut w, "board.model3d")[0].params["since"], "t1");
            w.refuse_for_test("board.model3d", Error::new(Code::BoardNotFound, "no board"));
            assert!(w.view3d.error.is_some());
            w.note_for_test("project.changed", moved);
            assert!(
                sent(&mut w, "board.model3d")[0]
                    .params
                    .get("since")
                    .is_none()
            );
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "failed")]));
            assert!(w.view3d.error.is_none(), "drawn again");
        }

        /// The daemon went while the board was asked whole: another one's
        /// models are its own, so it is asked whole, not since the token.
        #[test]
        fn a_daemon_restarted_mid_ask_is_asked_the_board_whole() {
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "pending")]));
            let e = json!({"code": "mesher_failed", "message": "no"});
            w.note_for_test(
                "model3d.meshed",
                json!({"key": "k1", "ok": false, "error": e}),
            );
            let r = sent(&mut w, "board.model3d");
            assert!(r.last().unwrap().params.get("since").is_none(), "in flight");
            w.handle(Event::Lost);
            // Asked while there is no link: nothing will answer it.
            w.retry_3d();
            w.reconnected_for_test();
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1);
            assert!(r[0].params.get("since").is_none(), "whole: {r:?}");
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "failed")]));
            assert!(sent(&mut w, "board.model3d").is_empty());
        }

        /// The daemon can say a ryucad is too old in an answer since the
        /// token, which has no parts, before it tells the mesh failed: the
        /// message is said at once, the board asked whole for its
        /// placeholders, and the note that follows leaves them.
        #[test]
        fn a_ryucad_found_too_old_since_the_token_brings_its_placeholders() {
            let placeholders = |w: &Window| {
                let m = w.view3d.model.as_ref().unwrap();
                m.parts.iter().filter(|p| p.placeholder.is_some()).count()
            };
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "pending")]));
            let before = placeholders(&w);
            w.sent_for_test();
            w.note_for_test(
                "project.changed",
                json!({"changed": ["board/b"], "revisions": {"board/b": "r2"}}),
            );
            assert_eq!(sent(&mut w, "board.model3d")[0].params["since"], "t1");
            let e = json!({"code": "mesher_failed", "message": "update ryucad"});
            w.answer_for_test(
                "board.model3d",
                json!({"board": "board/b", "token": "t1", "since": "t1", "mesher_error": e,
                       "meshes": [{"key": "k1", "state": "mesher_too_old"}]}),
            );
            assert_eq!(w.view3d.no_models(), Some("update ryucad"));
            assert_eq!(placeholders(&w), before, "none in that answer");
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1, "asked at once");
            assert!(r[0].params.get("since").is_none(), "whole: {r:?}");
            // The mesh's failure is told while that ask is out.
            w.note_for_test(
                "model3d.meshed",
                json!({"key": "k1", "ok": false, "error": e}),
            );
            let mut whole = answer("t1", &[("k1", "mesher_too_old")]);
            whole["mesher_error"] = e;
            for p in whole["parts"].as_array_mut().unwrap() {
                p["placeholder"] = json!({"reason": "mesher_too_old", "outline": [],
                                          "height_nm": 1_000_000});
            }
            let parts = whole["parts"].as_array().unwrap().len();
            w.answer_for_test("board.model3d", whole);
            assert_eq!(placeholders(&w), parts);
            assert_eq!(w.view3d.no_models(), Some("update ryucad"));
        }

        #[test]
        fn a_ryucad_too_old_is_said_once_until_another_is_found() {
            let mut w = shown();
            let mut a = answer("t1", &[("k1", "mesher_too_old")]);
            a["mesher_error"] = json!({"code": "mesher_failed", "message": "update ryucad"});
            w.answer_for_test("board.model3d", a);
            assert_eq!(w.view3d.no_models(), Some("update ryucad"));
            assert!(sent(&mut w, "board.model_mesh").is_empty());
            // Asked since its token with another ryucad: asked whole, for
            // the placeholders.
            w.note_for_test(
                "board.checked",
                json!({"board": "board/b", "revision": "r1", "delta": {}}),
            );
            sent(&mut w, "board.model3d");
            w.answer_for_test(
                "board.model3d",
                json!({"board": "board/b", "token": "t1", "since": "t1",
                       "meshes": [{"key": "k1", "state": "pending"}]}),
            );
            assert_eq!(w.view3d.no_models(), None);
            let r = sent(&mut w, "board.model3d");
            assert_eq!(r.len(), 1);
            assert!(r[0].params.get("since").is_none());
        }

        #[test]
        fn a_refusal_greys_the_tile_and_no_mesher_shows() {
            let mut w = shown();
            w.refuse_for_test("board.model3d", Error::new(Code::NotFound, "no board b"));
            assert!(w.view3d.error.is_some());
            let mut w = shown();
            w.answer_for_test("board.model3d", answer("t1", &[("k1", "no_mesher")]));
            assert!(w.view3d.no_mesher());
            assert!(sent(&mut w, "board.model_mesh").is_empty());
        }
    }
}
