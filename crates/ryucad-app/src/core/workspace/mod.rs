//! An open project: the link to its daemon and what the window knows, kept
//! up to date from answers and notifications.

use crate::core::activity::{Activity, LOADED};
use crate::core::bom::BomTab;
use crate::core::branches::Branches;
use crate::core::compare::{Blink, Compare, Front};
use crate::core::deps::{Deps, Picker, Update};
use crate::core::edit::{DimForm, Form, Why};
use crate::core::equations::Equations;
use crate::core::interference::Interference;
use crate::core::link::{Event, Link, Wake};
use crate::core::measure::{Clearance, Mass, Tool};
use crate::core::merge::Merge;
use crate::core::model::{BodyKey, Listed, Model, Opened, Part, Pose};
use crate::core::params::Params;
use crate::core::pdm::States;
use crate::core::people::{People, Person};
use crate::core::progress::Progress;
use crate::core::props::PartProps;
use crate::core::releases::ReleaseTab;
use crate::core::settings::Settings;
use crate::core::toast::Toasts;
use route::{Effects, Then};
use ryucad::client::{Ask, Daemon};
use ryucad::error::{Code, Error, Result};
use ryucad::live::SelectMode;
use ryucad::proto::{Answer, Request, Transfer};
use ryucad::view::{Camera, CameraArg, Projection, ProjectionArg};
use serde_json::{Value, json};
use stale::Stale;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

pub mod activity;
pub mod annotations;
pub mod assembly;
pub mod branches;
pub mod comparing;
pub mod deps;
pub mod drawings;
pub mod exchange;
pub mod forms;
pub mod model;
pub mod opening;
pub mod parameters;
pub mod pdm;
mod route;
pub mod session;
mod stale;
pub mod view;

/// Projects of at most this many parts load whole when the window opens;
/// a larger one loads what the window shows, and each part as its row in
/// the tree opens or something in it is chosen.
pub const LOAD_WHOLE: usize = 200;

/// How many of an assembly's bodies one `mesh.get` asks for.
const MESH_BATCH: usize = 4;
/// How many requests the bodies asked for at once are at most cut into:
/// more bodies go more to a request. Each request looks a whole part or
/// assembly over in the daemon, so a request for every 4 of 10,000
/// occurrences would cost the square of them.
const MESH_REQUESTS: usize = 256;
/// The most connections a window asks for meshes on, whatever its threads:
/// the daemon runs two threads for each and holds a file, of which macOS
/// gives a process 256 by default, and several windows may be open. A slow
/// body keeps about one thread busy, so past this many threads a model of
/// nothing but slow bodies leaves some idle.
const MESH_CONNECTIONS: usize = 32;

/// How many of `n` bodies go to a request.
fn mesh_batch(n: usize) -> usize {
    MESH_BATCH.max(n.div_ceil(MESH_REQUESTS))
}

/// How many connections meshes are asked for on, on a machine of `threads`:
/// as many as it has, so that slow bodies keep each busy.
fn mesh_connections(threads: usize) -> usize {
    threads.clamp(1, MESH_CONNECTIONS)
}

/// Which sub-state an answer goes to (design 541, "Typed handles"): one
/// route per sub-state, holding its own `Asked`, plus a proposal (which
/// wraps any route) and a request whose answer only matters if it fails.
#[derive(Clone, Debug, PartialEq)]
enum Route {
    /// A model edit sent as a proposal in Annotate: what its own answer
    /// was for.
    Proposal(Box<Route>, bool),
    /// Only a failure matters.
    Quiet,
    Model(model::Asked),
    Forms(forms::Asked),
    Parameters(parameters::Asked),
    Drawings(drawings::Asked),
    Activity(activity::Asked),
    Branches(branches::Asked),
    Deps(deps::Asked),
    Pdm(pdm::Asked),
    Annotations(annotations::Asked),
    Comparing(comparing::Asked),
    Session(session::Asked),
    Assembly(assembly::Asked),
    View(view::Asked),
    Exchange(exchange::Asked),
}

/// How often a drag asks the daemon to solve at most.
pub const DRAG_EVERY: Duration = Duration::from_millis(50);

/// A freehand drag's suggestion says this until the person says more.
pub const ROUGH_COMMENT: &str = "Move about here";

/// What a request proposed in Annotate says beside its change.
#[derive(Clone, Debug, Default)]
struct Proposal {
    comment: Option<String>,
    rough: bool,
}

/// An instance being dragged: its assembly, how far it has been moved
/// from where it was, when the last preview was asked for and whether
/// its answer is awaited.
#[derive(Clone, Debug, PartialEq)]
pub struct Drag {
    pub part: String,
    pub instance: String,
    pub translate: [f64; 3],
    asked: Option<(Instant, [f64; 3])>,
    waiting: bool,
}

/// How often the window's camera is shared at most while it moves: often
/// enough for a follower, rarely enough not to flood watching agents.
pub const CAMERA_EVERY: Duration = Duration::from_millis(150);
/// A long request of the window's that ran this long and finished while
/// the window wasn't focused gets a toast.
pub const DONE_TOAST_AFTER: Duration = Duration::from_secs(2);

/// How long the status line shows a failed request.
pub const ERROR_SHOWN: Duration = Duration::from_secs(8);

/// How long a window that lost its daemon waits before trying again, at
/// first and at most: each failure doubles the wait.
pub const RETRY_FIRST: Duration = Duration::from_millis(250);
pub const RETRY_MAX: Duration = Duration::from_secs(5);

/// How often the History tab reads the Git history again while it is
/// shown: commits made outside ryucad change no project file, so no
/// notification says so.
pub const HISTORY_EVERY: Duration = Duration::from_secs(5);

/// A lost window's next attempt to reconnect.
struct Retry {
    at: Instant,
    delay: Duration,
    /// An attempt in progress, on a thread: connecting may start a daemon.
    trying: Option<Receiver<Result<Link>>>,
}

/// The faces a feature made, as the model shows them: by solid, by name
/// (hex), at a part revision; and the edges where they meet faces it
/// didn't make (a shell's opening, a fillet's rails), by solid. A fill's
/// sides and a sew's sewn edges (`lines`), and a thicken's walls
/// (`walls`), by their origins (ryucad 18).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Made {
    pub feature: BodyKey,
    pub revision: String,
    pub faces: std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>>,
    pub rims: std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>>,
    /// Edges whose origin is the feature's `side` (a fill's) or `sewn` (a
    /// sew's): drawn dashed when it is chosen.
    pub lines: std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>>,
    /// Faces whose origin is the feature's `wall_of` (a thicken's walls):
    /// painted in place of all it made.
    pub walls: std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>>,
    /// The faces it made by what each is of, for its panel's hover: a
    /// form's place (`origin.form_at`: a point, a bead's first path
    /// entity, a loop's entity, #1510), a hole's point (`origin.point`),
    /// or the stable name of an edge a blend replaced (`origin.replaces`).
    pub places: std::collections::BTreeMap<
        String,
        std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>>,
    >,
}

impl Made {
    /// The faces of an `inspect` of the model whose origin is `feature`;
    /// of a tweak's or direct edit's own `inspect`, the faces it modified
    /// and made (`tweaks::modified`).
    pub fn from_inspect(feature: &BodyKey, revision: &str, v: &Value) -> Made {
        if let Some(kind) = crate::core::tweaks::KINDS
            .into_iter()
            .find(|k| v[*k].is_object())
        {
            return Made {
                feature: feature.clone(),
                revision: revision.to_owned(),
                faces: crate::core::tweaks::modified(v, kind),
                rims: std::collections::BTreeMap::new(),
                lines: std::collections::BTreeMap::new(),
                walls: std::collections::BTreeMap::new(),
                places: std::collections::BTreeMap::new(),
            };
        }
        let mut faces = std::collections::BTreeMap::new();
        let mut rims = std::collections::BTreeMap::new();
        let mut lines = std::collections::BTreeMap::new();
        let mut walls = std::collections::BTreeMap::new();
        let mut places: std::collections::BTreeMap<
            String,
            std::collections::BTreeMap<BodyKey, std::collections::BTreeSet<String>>,
        > = std::collections::BTreeMap::new();
        // The names in `list` whose origin is this feature's and, given
        // `keys`, holds one of them.
        let named = |list: &Value, keys: &[&str]| -> std::collections::BTreeSet<String> {
            list.as_array()
                .into_iter()
                .flatten()
                .filter(|e| e["origin"]["feature"] == feature.1.as_str())
                .filter(|e| keys.is_empty() || keys.iter().any(|k| e["origin"].get(*k).is_some()))
                .filter_map(|e| e["name"].as_str().map(str::to_owned))
                .collect()
        };
        for b in v["bodies"].as_array().into_iter().flatten() {
            let Some(solid) = b["solid"].as_str() else {
                continue;
            };
            let key = (feature.0.clone(), solid.to_owned());
            // A sew makes no face of its own: its sheets' faces keep theirs.
            let marked = named(&b["edges"], &["side", "sewn"]);
            if !marked.is_empty() {
                lines.insert(key.clone(), marked);
            }
            let names = named(&b["faces"], &[]);
            if names.is_empty() {
                continue;
            }
            for e in b["faces"].as_array().into_iter().flatten() {
                if e["origin"]["feature"] != feature.1.as_str() {
                    continue;
                }
                let Some(n) = e["name"].as_str() else {
                    continue;
                };
                let o = &e["origin"];
                let sites = (o["replaces"].as_array().into_iter().flatten())
                    .chain([&o["form_at"], &o["point"]])
                    .filter_map(Value::as_str);
                for site in sites {
                    places
                        .entry(site.to_owned())
                        .or_default()
                        .entry(key.clone())
                        .or_default()
                        .insert(n.to_owned());
                }
            }
            let wall = named(&b["faces"], &["wall_of"]);
            if !wall.is_empty() {
                walls.insert(key.clone(), wall);
            }
            // An edge between a face it made and one it didn't.
            let rim: std::collections::BTreeSet<String> = b["edges"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| {
                    let on: Vec<bool> = e["faces"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(Value::as_str)
                        .map(|f| names.contains(f))
                        .collect();
                    on.contains(&true) && on.contains(&false)
                })
                .filter_map(|e| e["name"].as_str().map(str::to_owned))
                .collect();
            if !rim.is_empty() {
                rims.insert(key.clone(), rim);
            }
            faces.insert(key, names);
        }
        Made {
            feature: feature.clone(),
            revision: revision.to_owned(),
            faces,
            rims,
            lines,
            walls,
            places,
        }
    }

    /// The faces it made at `site`, as references (`p/plate/<name>`).
    pub fn place_faces(&self, site: &str) -> Vec<String> {
        self.places
            .get(site)
            .into_iter()
            .flatten()
            .flat_map(|((part, solid), names)| {
                names.iter().map(move |n| format!("{part}/{solid}/{n}"))
            })
            .collect()
    }
}

/// A translation as a request takes it: quantities in meters.
fn meters(t: [f64; 3]) -> [Value; 3] {
    t.map(|x| json!(format!("{x} m")))
}

/// The findings of a check report.
fn findings(report: &Value) -> Vec<Value> {
    report["findings"].as_array().cloned().unwrap_or_default()
}

/// A camera as a request gives it: points as quantities in meters.
pub fn camera_arg(c: &Camera) -> CameraArg {
    let q = |x: f64| json!(format!("{x} m"));
    CameraArg {
        eye: c.eye.map(q),
        target: c.target.map(q),
        up: c.up,
        projection: match c.projection {
            Projection::Perspective { fov_deg } => ProjectionArg::Perspective { fov_deg },
            Projection::Orthographic { height } => {
                ProjectionArg::Orthographic { height: q(height) }
            }
        },
    }
}

pub struct Workspace {
    pub root: PathBuf,
    pub link: Link,
    /// The project's annotations (design 374), read when the window opens
    /// and followed from `annotation.changed`.
    pub annotations: crate::core::annotations::Annotations,
    pub model: Model,
    /// The property panel's forms (design 541's sub-states, 27.F).
    pub forms: forms::Forms,
    /// The parameter panel and the Equations tile.
    pub parameters: parameters::Parameters,
    /// Releases, PDM settings, properties, where-used and the BOM.
    pub pdm: pdm::Pdm,
    /// A compare with a Git revision.
    pub comparing: comparing::Comparing,
    /// This window's mode, participants, settings, doctor and cache.
    pub session: session::Session,
    /// The shown assembly's tools.
    pub assembly: assembly::Assembly,
    /// Named views, appearance, sections, Measure and Mass.
    pub view: view::View,
    /// Import and export.
    pub exchange: exchange::Exchange,
    /// The Drawings tile (see `show_drawings`).
    pub drawings: crate::core::drawings::Tile,
    pub activity: Activity,
    /// The Branches tab: the worktrees and their merge previews, once
    /// asked for; when they were last read and whether a reading is on its
    /// way.
    pub branches: Branches,
    /// The project's dependencies, the lock's labels and what is
    /// outdated: the Dependencies tab's, and the marks' in the tree.
    pub deps: Deps,
    /// A tile the window should open (the app opens it next frame): the
    /// Annotations tile after a rough drag's proposal.
    pub wants_tile: Option<&'static str>,
    /// Tests only: notifications are dropped as they arrive, as if lost,
    /// to see what the window does from its answers alone.
    #[doc(hidden)]
    pub deaf: bool,
    /// Someone asked for this window (`ryucad open`): bring it forward.
    pub raised: bool,
    /// Requests of the window's that failed, newest last.
    pub errors: Vec<Error>,
    /// When the newest of them came.
    error_at: Option<Instant>,
    /// Whether the last Cancel of meshes has been said: many requests
    /// answer to it.
    cancel_said: bool,
    /// The daemon is gone: the window shows its last state, greyed, and
    /// reconnects (see `tick`).
    pub lost: bool,
    /// Why the last attempt to reconnect failed.
    pub lost_why: Option<Error>,
    /// Long requests: the window's own, with their progress and Cancel,
    /// and other participants', from the `progress` topic (design 199).
    pub progress: Progress,
    /// The toasts to draw.
    pub toasts: Toasts,
    /// The failure whose error card is open, by its place in `errors`.
    pub card: Option<usize>,
    /// Whether the window has the system's focus: a long request of its
    /// own that finishes while it hasn't gets a toast.
    pub focused: bool,
    pending: HashMap<u64, Route>,
    /// What notifications made stale, asked for at the end of the poll.
    stale: Stale,
    /// The camera to share, and when one was last shared.
    camera_due: Option<Camera>,
    camera_sent: Option<Instant>,
    /// The camera last shared, to share again with a new daemon.
    camera_last: Option<Camera>,
    daemon: Daemon,
    name: String,
    wake: Wake,
    retry: Option<Retry>,
    /// The panel row under the pointer (see [`crate::core::hover`]).
    pub hover: crate::core::hover::PanelHover,
    /// The tree's rows, kept while what they are built from is unchanged
    /// (`ui::tiles::tree::rows`, #1503).
    pub(crate) tree_rows: std::sync::Mutex<crate::core::tree::Cached>,
    /// What the window opens and had open.
    pub opening: opening::Opening,
}

impl Workspace {
    /// The project's default unit, for forms.
    /// Opens the project at `root` (canonical) as the human `name`, and
    /// starts loading it.
    pub fn open(root: &Path, daemon: &Daemon, name: &str, wake: Wake) -> Result<Workspace> {
        let link = Link::open(root, daemon, name, wake.clone())?;
        Ok(Workspace::with_link(root, daemon, name, wake, link))
    }

    /// [`Workspace::open`] on a link already made.
    fn with_link(root: &Path, daemon: &Daemon, name: &str, wake: Wake, link: Link) -> Workspace {
        let mut people = People::default();
        people.reset(&link.session["participants"]);
        let mut ws = Workspace {
            root: root.to_path_buf(),
            link,
            annotations: Default::default(),
            model: Model::default(),
            forms: Default::default(),
            parameters: Default::default(),
            pdm: Default::default(),
            comparing: Default::default(),
            session: session::Session {
                people,
                ..Default::default()
            },
            assembly: Default::default(),
            view: Default::default(),
            exchange: Default::default(),
            drawings: Default::default(),
            activity: Activity::default(),
            branches: Branches::default(),
            deps: Deps::default(),
            wants_tile: None,
            deaf: false,
            raised: false,
            camera_due: None,
            camera_sent: None,
            camera_last: None,
            errors: Vec::new(),
            error_at: None,
            cancel_said: false,
            lost: false,
            lost_why: None,
            progress: Progress::default(),
            toasts: Toasts::default(),
            card: None,
            focused: true,
            pending: HashMap::new(),
            stale: Stale::default(),
            daemon: daemon.clone(),
            name: name.to_owned(),
            wake,
            retry: None,
            hover: Default::default(),
            tree_rows: Default::default(),
            opening: Default::default(),
        };
        ws.opening.found = ws.myself().and_then(|m| m.focus.clone());
        ws.load();
        ws
    }

    /// Asks for everything again: on opening, and after `resync`.
    fn load(&mut self) {
        // What was asked for before a resync may never be answered.
        self.model.loading.clear();
        self.model.again.clear();
        self.model.asked_at.clear();
        self.opening.asked_uses = false;
        self.send(Request::ProjectInfo {}, Route::Model(model::Asked::Info));
        self.send(Request::PartList {}, Route::Model(model::Asked::Parts));
        self.read_drawn();
        let log = Request::ActivityLog {
            limit: Some(LOADED),
            before: None,
        };
        self.send(log, Route::Activity(activity::Asked::Activity));
        self.load_settings();
        self.send(
            Request::MergeStatus {},
            Route::Branches(branches::Asked::Merge),
        );
        // The status line's branch (#671); a resync may have lost the
        // last reading's answer.
        self.branches.branch_list_waiting = false;
        self.load_branch_list();
        self.send(
            Request::ReleaseList { part: None },
            Route::Pdm(pdm::Asked::States),
        );
        self.send(Request::PdmConfig {}, Route::Pdm(pdm::Asked::PdmConfig));
        self.read_appearance();
        self.load_deps();
        let list = Request::AnnotationList {
            status: Vec::new(),
            part: None,
            by: None,
            open: false,
            ty: None,
        };
        self.send(list, Route::Annotations(annotations::Asked::Annotations));
        self.list_measures();
    }

    /// Undoes an activity entry, or this window's latest change. A failure
    /// (`undo_conflict`, `nothing_to_undo`) lands in `errors`.
    pub fn undo(&mut self, entry: Option<u64>) {
        self.send(Request::Undo { entry }, Route::Quiet);
    }

    /// Redoes an undo, or this window's latest undo.
    pub fn redo(&mut self, entry: Option<u64>) {
        self.send(Request::Redo { entry }, Route::Quiet);
    }

    /// The project's default unit.
    pub fn unit(&self) -> ryucad::units::Unit {
        self.model.unit()
    }

    /// Shows `part` in this window, or (with `None`) the whole project,
    /// through `view.focus`: the window follows when the session says so,
    /// as it does when an agent sets it. What the person opens goes by
    /// [`Workspace::open_part`], which remembers the way.
    pub fn set_focus(&mut self, part: Option<String>) {
        let req = Request::ViewFocus {
            project: part.is_none(),
            part,
            participant: Some(self.link.participant.clone()),
        };
        self.session.focus_asked += 1;
        self.send(req, Route::Session(session::Asked::Focus));
    }

    /// Whether View > Follow agents' work is on (`view.follow_work`, off
    /// by default; #812).
    pub fn follows_work(&self) -> bool {
        self.session
            .settings
            .get("view.follow_work")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// How often following the agents' work may move the camera: once
    /// per `daemon.publish_max_ms`, the pace the daemon tells of a burst's
    /// changes at (#849).
    pub fn publish_every(&self) -> Duration {
        self.session
            .settings
            .get("daemon.publish_max_ms")
            .and_then(Value::as_u64)
            .map_or(crate::core::work::EVERY, Duration::from_millis)
    }

    /// The person moved the camera by hand (#812): following a
    /// participant's camera ends, with a toast saying so and the session
    /// told, and following the agents' work pauses for
    /// [`crate::core::work::PAUSE`].
    pub fn hand_moved(&mut self) {
        let now = Instant::now();
        self.view.work.hand(now);
        if let Some(f) = self.session.following.clone() {
            let name = self
                .session
                .people
                .get(&f)
                .map_or_else(|| f.clone(), |p| p.name.clone());
            self.toasts.note(
                &format!("Following {name}: your move stopped it"),
                false,
                now,
            );
            self.follow(None);
        }
    }

    /// Shows `part` if the window doesn't already (#737, #778, #780):
    /// what is chosen from the tree or the palette is shown with its
    /// part, so the viewport, `ryucad focus` and File > Export… are about
    /// what the person chose. A part a shown assembly places counts as
    /// not shown: choosing its feature shows the part itself.
    pub fn show_part(&mut self, part: &str) {
        if !self.model.shown().contains(&part) {
            self.open_part(Some(part.to_owned()), None);
        }
    }

    /// Cuts with the planes this window's participant has; the scene and
    /// picking read them from [`Workspace::sections`].
    /// Not while a request of its own is on its way: its answer says.
    fn follow_sections(&mut self) {
        if self.session.sections_asked > 0 {
            return;
        }
        let planes = self
            .myself()
            .map(|m| m.sections.clone())
            .unwrap_or_default();
        if self.view.sections.follow(&planes) {
            self.model.generation += 1;
        }
    }

    /// The explode this window's participant shows, its list read when it
    /// is another assembly's, and where it moves occurrences. Not while a
    /// request of the window's own is on its way: its answer says.
    fn follow_explode(&mut self) {
        if self.session.moved_asked > 0 {
            return;
        }
        let shown = self.myself().and_then(|m| m.explode.clone());
        if self.assembly.explodes.shown != shown {
            self.assembly.explodes.shown = shown;
            self.assembly.explodes.sliding = None;
        }
        let part = self
            .assembly
            .explodes
            .shown
            .as_ref()
            .map(|s| s.part.clone())
            .or_else(|| self.shown_assembly());
        if part.is_some() && part != self.assembly.explodes.part {
            self.assembly.explodes.part = part;
            self.assembly.explodes.list.clear();
            self.read_explodes();
        }
        self.sync_explode();
    }

    /// The motion this window's participant shows: its list read when it
    /// is another assembly's, its frames fetched when they aren't this
    /// motion's at this revision, Play started or stopped as the session
    /// says, and where it moves occurrences. Not while a request of the
    /// window's own is on its way: its answer says.
    fn follow_motion(&mut self) {
        if self.session.moved_asked > 0 {
            return;
        }
        let shown = self.myself().and_then(|m| m.motion.clone());
        if self.assembly.motions.shown != shown {
            let was_playing = self
                .assembly
                .motions
                .shown
                .as_ref()
                .is_some_and(|s| s.playing);
            self.assembly.motions.shown = shown.clone();
            self.assembly.motions.sliding = None;
            match &shown {
                Some(s) if s.playing && !was_playing => {
                    self.assembly.motions.started = Some((Instant::now(), s.fraction));
                }
                Some(s) if s.playing => {}
                _ => self.assembly.motions.started = None,
            }
        }
        let part = shown
            .as_ref()
            .map(|s| s.part.clone())
            .or_else(|| self.shown_assembly());
        if part.is_some() && part != self.assembly.motions.part {
            self.assembly.motions.part = part;
            self.assembly.motions.list.clear();
            self.assembly.motions.frames = None;
            self.read_motions();
        }
        if shown.is_some() && !self.assembly.motions.frames_current() {
            self.read_frames();
        }
        self.sync_moved();
    }

    /// Once the window's own `explode.show` and `motion.show` are all
    /// answered: the sliders and Play are as the session has them, where
    /// it refused too.
    pub(super) fn moved_shown(&mut self) {
        if self.session.moved_asked > 0 {
            return;
        }
        self.assembly.explodes.sliding = None;
        self.assembly.motions.sliding = None;
        self.follow_explode();
        self.follow_motion();
        let m = &mut self.assembly.motions;
        m.started = match &m.shown {
            Some(s) if s.playing => m.started.or(Some((Instant::now(), s.fraction))),
            _ => None,
        };
        self.sync_moved();
    }

    /// Shows what this window's participant's focus says, and hides what
    /// its hidden set says.
    fn follow_focus(&mut self) {
        self.follow_open();
        let hidden: std::collections::BTreeSet<String> = self
            .myself()
            .map(|m| m.hidden.iter().cloned().collect())
            .unwrap_or_default();
        if self.model.hidden != hidden {
            self.model.hidden = hidden;
            self.model.generation += 1;
        }
        self.follow_xray();
    }

    /// Opens what this window's participant's focus says: at once when it
    /// is loaded, else once its report comes (#2403), or its failure. Not
    /// while a request of the window's own is on its way: its answer says.
    pub(super) fn follow_open(&mut self) {
        if self.session.focus_asked > 0 {
            return;
        }
        let want = self.myself().and_then(|m| m.focus.clone());
        let waited = self.model.opening.clone();
        let was = self.model.focus.clone();
        match self.model.open(want) {
            Opened::Already => self.arrived(was, false),
            Opened::Waits => {
                if self.model.opening != waited
                    && let Some(f) = self.model.opening.clone()
                {
                    self.load_part(&f);
                }
            }
            Opened::Now => {
                self.view.refocused = true;
                self.arrived(was, true);
                // The BOM tab shows what the window shows, and so does the
                // appearance.
                self.reload_bom();
                self.read_appearance();
            }
        }
    }

    /// Sends `req`, as the window's mode allows: as it is, as a proposed
    /// change (`annotation.propose`, its answer the request's own), or
    /// not at all, its refusal answered where its answer would have gone
    /// (a form's error, else an error card), saying which mode allows it.
    fn send(&mut self, req: Request, why: Route) {
        self.send_with(req, why, Proposal::default());
    }

    /// [`Workspace::send`], with what a proposal of it says: its comment,
    /// and whether it is rough (a freehand drag's).
    fn send_with(&mut self, req: Request, why: Route, proposal: Proposal) {
        use crate::core::modes::{Gate, gate};
        // While the compared revision is drawn, nothing writes: the model
        // on screen isn't the files (design 447).
        if self.comparing.blink.draws_rev() && req.needs().is_some() {
            let method = req.method();
            let e = Error::new(
                Code::ParticipantMode,
                format!("{method}: {}", crate::core::compare::SWAPPED),
            )
            .with("showing", &self.comparing.blink.of)
            .with("method", &method);
            self.answer(why, Err(e));
            return;
        }
        match gate(self.session.mode, &req) {
            Gate::Send => self.send_now(req, why),
            Gate::Propose => {
                let request = json!({"method": req.method(), "params": req.params()});
                let rough = proposal.rough;
                let wrapped = Request::AnnotationPropose {
                    request,
                    comment: proposal.comment,
                    pins: Vec::new(),
                    rough,
                    author: None,
                };
                self.send_now(wrapped, Route::Proposal(Box::new(why), rough));
            }
            Gate::Refuse(because) => {
                let method = req.method();
                let e = Error::new(Code::ParticipantMode, format!("{method}: {because}"))
                    .with("mode", self.session.mode.as_str())
                    .with("method", &method);
                self.answer(why, Err(e));
            }
        }
    }

    /// What a control that writes by `method` does in the window's mode
    /// (see `core::modes::control`); nothing while the compared revision
    /// is drawn.
    pub fn control(&self, method: &str) -> crate::core::modes::Gate {
        if self.comparing.blink.draws_rev() {
            return crate::core::modes::Gate::Refuse(crate::core::compare::SWAPPED);
        }
        crate::core::modes::control(self.session.mode, method)
    }

    fn send_now(&mut self, req: Request, why: Route) {
        let method = req.method();
        if !ryucad::daemon::LONG.contains(&method.as_str()) {
            let ticket = self.link.send(req);
            self.pending.insert(ticket, why);
            return;
        }
        // A long request: its progress for the status line, and a token
        // its Cancel names.
        let part = req.params()["part"].as_str().map(str::to_owned);
        let token = self.progress.token();
        let ask = Ask {
            progress: true,
            token: Some(token.clone()),
        };
        let ticket = self.link.send_job(req, ask);
        let label = crate::core::progress::label(&method, part.as_deref());
        self.progress
            .started(ticket, &token, &method, label, Instant::now());
        self.pending.insert(ticket, why);
    }

    /// Asks for the meshes of `bodies` bodies, on one of the connections
    /// kept for them, so that slow bodies hold back neither the window's
    /// other requests nor each other (#2492).
    fn send_meshes(&mut self, req: Request, why: Route, bodies: usize) {
        let part = req.params()["part"].as_str().map(str::to_owned);
        let token = self.progress.token();
        let ask = Ask {
            progress: true,
            token: Some(token.clone()),
        };
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let ticket = self.link.send_side(req, ask, mesh_connections(threads));
        let label = crate::core::progress::label("mesh.get", part.as_deref());
        self.progress
            .started_mesh(ticket, &token, label, bodies as u64, Instant::now());
        self.pending.insert(ticket, why);
    }

    /// How many connections meshes are being asked for on now: none a
    /// second after the last came.
    pub fn mesh_connections_open(&self) -> usize {
        self.link.sides()
    }

    /// [`Workspace::send`] on the link's second connection: for requests
    /// that may wait on another repository. Long, so the status line shows
    /// their progress and Cancel.
    fn send_aside(&mut self, req: Request, why: Route) {
        let method = req.method();
        let token = self.progress.token();
        let ask = Ask {
            progress: true,
            token: Some(token.clone()),
        };
        let ticket = self.link.send_aside(req, ask);
        let label = crate::core::progress::label(&method, None);
        self.progress
            .started(ticket, &token, &method, label, Instant::now());
        self.pending.insert(ticket, why);
    }

    /// Cancels the long request the status line shows: it stops at its
    /// next boundary and answers `cancelled`. Meshing stops whole, what
    /// isn't asked yet with it.
    pub fn cancel(&mut self) {
        self.cancel_said = false;
        let whole = self.progress.meshing();
        let Some(token) = self.progress.cancel(Instant::now()) else {
            return;
        };
        if !whole {
            self.link.cancel(&token);
            return;
        }
        let e = Error::new(Code::Cancelled, "meshing stopped before it was done");
        for ticket in self.link.stop_side() {
            let answer = Err(e.clone());
            self.handle(Event::Answer { ticket, answer });
        }
    }

    /// Asks again for the cancels a request hasn't answered to
    /// ([`Progress::cancel_again`](crate::core::progress::Progress::cancel_again)).
    fn cancel_again(&mut self) {
        for token in self.progress.cancel_again(Instant::now()) {
            self.link.cancel(&token);
        }
    }

    /// Tries the lost daemon again now, not when the backoff says.
    pub fn retry_now(&mut self) {
        if let Some(r) = &mut self.retry
            && r.trying.is_none()
        {
            r.at = Instant::now();
            r.delay = RETRY_FIRST;
        }
        (self.wake)();
    }

    /// When something feedback shows is due to change: a long request's
    /// bar to show, a toast to go, a failed mesh to ask for again.
    pub fn feedback_due(&self, now: Instant) -> Option<Duration> {
        let retry = self.model.mesh_retry_at();
        [
            self.progress.due(now),
            self.progress.cancel_due(now),
            self.toasts.due(now),
            retry.map(|at| at.saturating_duration_since(now)),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// This window's participant ID.
    pub fn me(&self) -> &str {
        &self.link.participant
    }

    /// This window's person's draft as a revision, while they have one in
    /// Annotate: `draft:<name>`.
    fn draft_rev(&self) -> Option<String> {
        (self.session.mode == crate::core::modes::Mode::Annotate
            && !self.annotations.draft(&self.name).is_empty())
        .then(|| format!("{}{}", ryucad::session::DRAFT, self.name))
    }

    /// The revision the window's model is read at: the draft, unless the
    /// person looks at the agent's model or compares with a revision;
    /// the compared revision while it is swapped in front; else the
    /// working files.
    pub fn model_rev(&self) -> Option<String> {
        // Swapped: the compared revision, as the participant gave it.
        if self.comparing.blink.draws_rev() {
            return self.comparing.blink.of.clone();
        }
        let comparing = self.myself().is_some_and(|m| m.compare.is_some());
        self.draft_rev()
            .filter(|_| !self.annotations.show_agent && !comparing)
    }

    /// The revision forms read at: the draft whenever there is one, since
    /// proposals run over it (and are guarded by its revisions).
    pub fn form_rev(&self) -> Option<String> {
        self.draft_rev()
    }

    /// Reads the model again when what is drawn changed: the mode, Show
    /// agent's model, a compare, or the person's draft (a suggestion made,
    /// applied, closed or gone stale); and follows the compare.
    fn follow_draft(&mut self) {
        // A compare that changed or ended starts the blink again: both
        // sides, the working files in front.
        let compared = self.myself().and_then(|m| m.compare.clone());
        if self.comparing.blink.follow(compared.as_deref()) {
            self.model.generation += 1;
        }
        let now = (self.model_rev(), self.annotations.draft(&self.name));
        if now != self.model.drawn {
            let rev_moved = now.0 != self.model.drawn.0 || now.0.is_some();
            self.model.drawn = now;
            if rev_moved {
                let loaded: Vec<String> = self.model.parts.keys().cloned().collect();
                for id in loaded {
                    self.model.loading.remove(&id);
                    self.ask_part(&id);
                }
                for part in self.model.clear_sketches() {
                    self.fetch_sketches(&part);
                }
                self.read_appearance();
            }
            if let Some(f) = &self.forms.form {
                let (part, id) = (f.part.clone(), f.feature.clone());
                self.read_form(part, id, None);
            }
        }
        self.follow_compare();
    }

    /// This window's participant name, as annotations name their author.
    pub fn my_name(&self) -> &str {
        &self.name
    }

    /// Opens the error card on a refusal a form holds (#750): kept with
    /// the window's failures, which the card reads, without a toast or the
    /// status line.
    pub fn open_card(&mut self, e: Error) {
        self.errors.push(e);
        self.card = Some(self.errors.len() - 1);
    }

    /// Shares this window's camera with the session, at most every
    /// [`CAMERA_EVERY`]; the last one always goes out (see `tick`).
    pub fn share_camera(&mut self, camera: &Camera) {
        self.camera_due = Some(camera.clone());
        self.tick(Instant::now());
    }

    fn fail(&mut self, e: Error) {
        // While a revision is drawn, a part it lacks is no failure: an
        // added part, swapped to the revision (#1021).
        if self.comparing.blink.draws_rev() && model::absent_at(&e).is_some() {
            return;
        }
        let now = Instant::now();
        // A cancel the window asked for isn't a failure to dwell on.
        if e.code == Code::Cancelled {
            self.toasts
                .note(&format!("Cancelled: {}", e.message), false, now);
        } else {
            let title = crate::core::feedback::title(e.code);
            self.toasts.error(&title, &e, self.errors.len(), now);
        }
        self.errors.push(e);
        self.error_at = Some(now);
    }

    /// The failure the status line shows at `now`: the newest, for
    /// [`ERROR_SHOWN`] after it came.
    pub fn shown_error(&self, now: Instant) -> Option<&Error> {
        self.error_at
            .filter(|t| now.saturating_duration_since(*t) < ERROR_SHOWN)
            .and(self.errors.last())
    }

    /// How long until the shown failure goes, to repaint then.
    pub fn error_due(&self, now: Instant) -> Option<Duration> {
        self.error_at
            .map(|t| ERROR_SHOWN.saturating_sub(now.saturating_duration_since(t)))
            .filter(|d| !d.is_zero())
    }

    /// Sends a camera that is due, and reconnects a lost window when it is
    /// time. Call it every frame.
    pub fn tick(&mut self, now: Instant) {
        self.toasts.expire(now);
        let model = &self.model;
        self.toasts.keep_loads(|part| model.leaves_out(part));
        self.doctor_tick(now);
        self.take_org();
        if self.lost {
            self.reconnect(now);
            return;
        }
        self.mesh_tick(now);
        self.follow_views();
        // What others show in Measure (35.D).
        self.others_measured();
        // Play moves the model on every frame.
        if self.assembly.motions.playing() {
            self.sync_moved();
        }
        let ready = self
            .camera_sent
            .is_none_or(|t| now.saturating_duration_since(t) >= CAMERA_EVERY);
        if ready && let Some(c) = self.camera_due.take() {
            self.camera_sent = Some(now);
            self.camera_last = Some(c.clone());
            let req = Request::CameraSet {
                camera: Some(camera_arg(&c)),
                view: None,
                fit: Vec::new(),
                normal_to: None,
                part: None,
                orbit_about: None,
            };
            self.send(req, Route::Quiet);
        }
    }

    /// Asks again for the meshes that failed in passing and are due.
    fn mesh_tick(&mut self, now: Instant) {
        let again = self.model.take_mesh_retries(now);
        if !again.is_empty() {
            self.fetch(again);
        }
    }

    /// When a lost window tries again next, for the window to wake then.
    pub fn retry_at(&self) -> Option<Instant> {
        self.retry.as_ref().map(|r| r.at)
    }

    fn reconnect(&mut self, now: Instant) {
        let Some(retry) = &mut self.retry else {
            return;
        };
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
            let link = Link::open(&root, &daemon, &name, wake.clone());
            let _ = tx.send(link);
            wake();
        });
        retry.trying = Some(rx);
    }

    /// A new link after a lost one: everything is fetched again; meshes of
    /// bodies that didn't change are kept.
    fn reconnected(&mut self, link: Link) {
        self.session.people.reset(&link.session["participants"]);
        self.link = link;
        // A reconnected window starts in View, as the daemon starts every
        // participant: Direct edit isn't kept across a daemon's restart.
        self.session.mode = Default::default();
        self.lost = false;
        self.lost_why = None;
        self.toasts.found(Instant::now());
        // A new session knows nothing of this window's camera: tell it.
        if self.camera_due.is_none() {
            self.camera_due = self.camera_last.clone();
        }
        self.camera_sent = None;
        // …nor that it is in X-ray: told once the rest is, below.
        let xray = self.model.xray;
        self.session.xray_asked = 0;
        self.session.focus_asked = 0;
        self.session.sections_asked = 0;
        self.session.selection_asked = 0;
        self.session.moved_asked = 0;
        if self
            .session
            .following
            .as_ref()
            .is_some_and(|f| self.session.people.get(f).is_none())
        {
            self.session.following = None;
        }
        self.load();
        // A new session knows nothing of this window's compare or focus
        // either.
        // (A draft's compare is the window's own: the window is in View
        // again, so it goes.)
        if let Some(rev) = self
            .comparing
            .compare
            .as_ref()
            .filter(|c| c.to.is_none())
            .map(|c| c.rev.clone())
        {
            self.set_compare(Some(rev));
            self.ask_diff();
        }
        // …and nothing of whom it follows (#812).
        self.session.following_seen = None;
        self.session.following_asked = 0;
        if let Some(f) = self.session.following.clone() {
            self.follow(Some(f));
        }
        let opening = self.model.opening.take();
        if let Some(part) = opening.or_else(|| self.model.focus.clone()) {
            self.set_focus(Some(part));
        }
        if xray {
            self.set_xray(true);
        }
        // A new daemon may see damage, and commits, the old one didn't.
        self.rediagnose();
        self.reload_history();
        // Panels asked for whose answers were lost are asked for again.
        if let Some(part) = self.parameters.params_part.clone()
            && self.parameters.params.is_none()
        {
            self.read_params(part, None);
        }
        if self.parameters.equations_open && self.parameters.equations.is_none() {
            self.read_equations(Why::Shown);
        }
        if let Some((part, id)) = self.forms.form_for.clone()
            && self.forms.form.is_none()
        {
            self.read_form(part, id, None);
        }
        if let Some(part) = self.pdm.props_part.clone()
            && self.pdm.props.is_none()
        {
            self.read_props(part, None);
        }
        if self.pdm.releases_open {
            self.load_releases();
        }
        self.reload_bom();
        if self.pdm.where_used.is_none() {
            self.read_where_used();
        }
        if let Some((part, sketch, constraint)) = self.forms.dimension_for.clone()
            && self.forms.dimension.is_none()
        {
            self.read_dimension(part, sketch, constraint, Why::Shown);
        }
    }

    /// Whether a camera is waiting to be shared.
    pub fn camera_due(&self) -> bool {
        self.camera_due.is_some()
    }

    /// Handles every event that has arrived, then asks what they made
    /// stale, each reader once. Returns whether there were any.
    pub fn pump(&mut self) -> bool {
        let mut any = false;
        while let Some(e) = self.link.try_event() {
            self.handle(e);
            any = true;
        }
        self.cancel_again();
        self.flush_stale();
        any
    }

    /// Asks what notifications made stale, each reader once (#849): a
    /// burst's notifications cost the daemon one round of reads per poll,
    /// not one per notification. In the order `model.changed` asked
    /// before.
    fn flush_stale(&mut self) {
        self.model.follow_uses();
        let s = std::mem::take(&mut self.stale);
        if self.lost {
            return; // reconnecting asks for everything
        }
        if s.part_list {
            self.send(Request::PartList {}, Route::Model(model::Asked::Parts));
        }
        if s.pdm_config {
            self.send(Request::PdmConfig {}, Route::Pdm(pdm::Asked::PdmConfig));
        }
        if s.bom {
            self.reload_bom();
        }
        if s.where_used {
            self.read_where_used();
        }
        if s.drawing_list {
            self.read_drawing_list();
        }
        let parts: Vec<String> = (s.parts.iter())
            .filter(|id| self.model.listed.contains_key(*id))
            .cloned()
            .collect();
        self.ask_parts_again(parts);
        if s.diff {
            self.ask_diff();
        }
        if s.release_check {
            let req = Request::ReleaseCheck { results: false };
            self.send(req, Route::Pdm(pdm::Asked::ReleaseCheck));
        }
        if s.doctor {
            self.rediagnose();
        }
        if s.history {
            self.reload_history();
        }
        if s.appearance {
            self.read_appearance();
        }
        if s.branches {
            self.reload_branches();
        }
        if s.branch {
            self.load_branch_list();
        }
        if s.deps {
            self.load_deps();
        }
        if s.equations {
            self.reload_equations();
        }
        if s.drawn {
            self.read_drawn();
        }
        // Who uses what, for the strip, after everything else: first once
        // something is drawn or nothing is waited for, a report just asked
        // for included, so the window's first picture doesn't wait for it;
        // then whenever it moved.
        let first = !self.opening.asked_uses
            && !self.model.listed.is_empty()
            && (self.model.drawn().next().is_some() || self.idle());
        if first || (s.uses && self.opening.asked_uses) {
            self.opening.asked_uses = true;
            self.send(Request::PartUses {}, Route::Model(model::Asked::Uses));
        }
    }

    /// Handles events until `done` holds or `timeout` passes; returns
    /// whether it holds. It gives up at once when the daemon is lost. For
    /// tests and the smoke run.
    pub fn wait_until(
        &mut self,
        timeout: Duration,
        mut done: impl FnMut(&Workspace) -> bool,
    ) -> bool {
        let start = Instant::now();
        loop {
            if done(self) {
                return true;
            }
            // Lost in this wait or before it: only `tick` reconnects, so
            // nothing more would come (#2818).
            if self.lost {
                return false;
            }
            let mut left = timeout.saturating_sub(start.elapsed());
            // A deferred doctor's report is asked when due (#849).
            if let Some(due) = self.session.doctor_due {
                left = left.min(due.saturating_duration_since(Instant::now()));
            }
            self.cancel_again();
            let again = self.progress.cancel_due(Instant::now());
            left = again.map_or(left, |d| left.min(d));
            // And a mesh that failed in passing, as `tick` does (#2799).
            self.mesh_tick(Instant::now());
            if let Some(at) = self.model.mesh_retry_at() {
                left = left.min(at.saturating_duration_since(Instant::now()));
            }
            match self.link.wait_event(left) {
                Some(e) => {
                    self.handle(e);
                    // Whatever else has arrived, then one round of asks.
                    while let Some(e) = self.link.try_event() {
                        self.handle(e);
                    }
                    self.flush_stale();
                }
                // Something came due before the time was up.
                None if start.elapsed() < timeout => self.doctor_tick(Instant::now()),
                None => return done(self),
            }
        }
    }

    /// Whether every answer the window waits for has arrived.
    /// The daemon this window talks to, for a connection of its own (a
    /// thumbnail's render).
    pub fn daemon(&self) -> &Daemon {
        &self.daemon
    }

    /// How many times the tree's rows were built (#1503): tests count
    /// them to show an idle repaint builds none.
    pub fn tree_builds(&self) -> u64 {
        self.tree_rows
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .builds
    }

    pub fn idle(&self) -> bool {
        self.pending.is_empty()
    }

    /// What the window still waits for, for a test's failure to name: each
    /// request without its answer (oldest ticket first) and the doctor's
    /// deferred report (#849), as text.
    pub fn waiting_on(&self) -> String {
        let mut asked: Vec<(&u64, &Route)> = self.pending.iter().collect();
        asked.sort_by_key(|(t, _)| **t);
        let due = self
            .session
            .doctor_due
            .map(|d| d.saturating_duration_since(Instant::now()));
        format!(
            "pending {asked:?}; doctor due in {due:?}, waiting {}, again {}",
            self.session.doctor_waiting, self.session.doctor_again
        )
    }

    fn handle(&mut self, e: Event) {
        match e {
            Event::Note { .. } if self.deaf => {}
            Event::Answer { ticket, answer } => {
                if let Some(m) = self.progress.answered(ticket, Instant::now()) {
                    let now = Instant::now();
                    let long = now.saturating_duration_since(m.started) >= DONE_TOAST_AFTER;
                    if !self.focused && long && answer.is_ok() {
                        self.toasts.note(&format!("{} done", m.label), false, now);
                    }
                }
                if let Some(why) = self.pending.remove(&ticket) {
                    self.answered(why, answer);
                }
            }
            Event::Progress { ticket, params } => {
                self.progress.line(ticket, &params, Instant::now());
            }
            Event::Note { method, params } => self.noted(&method, &params),
            Event::Lost if !self.lost => {
                self.lost = true;
                self.pending.clear();
                self.stale = Stale::default();
                self.progress.lost();
                self.toasts.lost(Instant::now());
                // Saves that went unanswered can be tried again, and what
                // was asked for asked again.
                self.forms.on_lost();
                self.parameters.on_lost();
                self.pdm.on_lost();
                self.model.on_lost();
                self.comparing.on_lost();
                self.session.on_lost();
                self.view.on_lost();
                self.drawings.on_lost();
                self.activity.on_lost();
                self.branches.on_lost();
                self.retry = Some(Retry {
                    at: Instant::now() + RETRY_FIRST,
                    delay: RETRY_FIRST,
                    trying: None,
                });
            }
            Event::Lost => {}
        }
    }

    fn answered(&mut self, why: Route, answer: Result<Answer>) {
        if let Ok(Answer {
            binary: Some(b), ..
        }) = &answer
        {
            self.model.received += b.len() as u64;
        }
        self.answer(why, answer);
    }

    /// Hands an answer to the sub-state that asked (design 541, "Typed
    /// handles"), then carries out what it left.
    fn answer(&mut self, why: Route, answer: Result<Answer>) {
        // Only a rebuild's answer is judged by the revision drawn.
        let rebuild =
            |a: &model::Asked| matches!(a, model::Asked::Rebuild(..) | model::Asked::Rebuilds(..));
        let drawn = matches!(&why, Route::Model(a) if rebuild(a)).then(|| self.model_rev());
        let mut fx = Effects::default();
        match why {
            Route::Proposal(inner, rough) => self.proposed(*inner, rough, answer),
            // Only a failure matters.
            Route::Quiet => {
                if let Err(e) = answer {
                    self.fail(e);
                }
            }
            Route::Model(a) => self.model.answer(a, answer, drawn, &mut fx),
            Route::Forms(a) => self
                .forms
                .answer(a, answer, &self.model, &self.pdm.states, &mut fx),
            Route::Parameters(a) => {
                self.parameters
                    .answer(a, answer, &self.model.default_unit, &mut fx)
            }
            Route::Drawings(a) => self.drawings.answer(a, answer, &mut fx),
            Route::Activity(a) => self.activity.answer(a, answer, &mut fx),
            Route::Branches(a) => self.branches.answer(a, answer, &mut fx),
            Route::Deps(a) => self.deps.answer(a, answer, &mut fx),
            Route::Pdm(a) => self.pdm.answer(a, answer, &mut fx),
            Route::Annotations(a) => self.annotations.answer(a, answer, &mut fx),
            Route::Comparing(a) => self.comparing.answer(a, answer, &mut fx),
            Route::Session(a) => self
                .session
                .answer(a, answer, &self.link.participant, &mut fx),
            Route::Assembly(a) => self.assembly.answer(a, answer, &mut fx),
            Route::View(a) => self.view.answer(a, answer, &mut fx),
            Route::Exchange(a) => self.exchange.answer(a, answer, &mut fx),
        }
        self.apply(fx);
    }

    /// A proposal's answer: its own toast and, for a rough one, its
    /// comment open to edit; then the answer it wraps, routed.
    fn proposed(&mut self, inner: Route, rough: bool, r: Result<Answer>) {
        // A rough suggestion's comment opens to edit, its
        // annotation chosen in the Annotations tile.
        if rough
            && let Ok(a) = &r
            && let Some(id) = a.result["annotation"]["id"].as_str()
        {
            let id = id.to_owned();
            let comment = a.result["annotation"]["comment"]
                .as_str()
                .unwrap_or(ROUGH_COMMENT)
                .to_owned();
            self.choose_annotation(Some(&id));
            self.annotations.annotation_ui.editing = Some((id, comment));
            self.wants_tile = Some("annotations");
        }
        let r = r.map(|a| Answer {
            result: a.result["answer"].clone(),
            binary: None,
            raw: None,
        });
        if r.is_ok() {
            self.toasts
                .note("Suggested: the agent will see it", false, Instant::now());
        }
        self.answer(inner, r);
    }

    /// Hands the window a notification as if it came now: a test's late one.
    #[doc(hidden)]
    pub fn hear(&mut self, method: &str, params: &Value) {
        self.noted(method, params);
    }

    fn noted(&mut self, method: &str, params: &Value) {
        match method {
            "measure.changed" => {
                for name in self.view.measures.changed(params) {
                    self.toasts.note(
                        &format!("{name} fails its range"),
                        true,
                        std::time::Instant::now(),
                    );
                }
            }
            "annotation.changed" => {
                let me = self.name.clone();
                // A closed annotation loses its number: the one it had
                // names it where it has no comment (a suggestion, #744).
                let before = self.annotations.numbers();
                let chosen_was_open = self
                    .annotations
                    .chosen_annotation
                    .as_ref()
                    .and_then(|c| self.annotations.all.get(c))
                    .is_some_and(crate::core::annotations::Entry::is_open);
                let news = self.annotations.changed(params, &me);
                let numbers = self.annotations.numbers();
                let tag = |id: &str| {
                    numbers
                        .get(id)
                        .map_or_else(String::new, |n| format!(" #{n}"))
                };
                let now = Instant::now();
                for (id, r) in &news.replies {
                    let text = format!("replied on{}", tag(id));
                    self.toasts
                        .annotation(&r.by, r.agent, &text, &r.text, id, now);
                }
                for (id, _, note) in &news.closed {
                    let Some(e) = self.annotations.all.get(id) else {
                        continue;
                    };
                    let by = e
                        .resolution
                        .as_ref()
                        .map_or("agent", |r| r.by.as_str())
                        .to_owned();
                    let text = crate::core::annotations::closed_text(e, before.get(id).copied());
                    let note = note.clone().unwrap_or_default();
                    self.toasts.annotation(&by, true, &text, &note, id, now);
                }
                // Gone, or closed by this change: a chosen annotation someone
                // closed is put down, so its marks stop drawing where the
                // geometry has moved (#1052); Show Done or All chooses it
                // again.
                if self
                    .annotations
                    .chosen_annotation
                    .as_ref()
                    .is_some_and(|c| {
                        self.annotations
                            .all
                            .get(c)
                            .is_none_or(|e| chosen_was_open && !e.is_open())
                    })
                {
                    self.choose_annotation(None);
                }
                self.model.generation += 1;
                self.follow_draft();
            }
            "model.changed" => {
                // Before the parts' lines are taken: what was there.
                if self.looks_may_change(params) {
                    self.stale.appearance = true;
                }
                // What the BOM reads changed, or parts went.
                let parts = params["parts"].as_array().into_iter().flatten();
                if parts
                    .filter_map(|r| r["part"].as_str())
                    .any(|p| self.pdm.bom.reads(p))
                    || params["removed"].as_array().is_some_and(|r| !r.is_empty())
                    || self.pdm.bom.root.is_none()
                {
                    self.stale.bom = true;
                }
                // Any assembly may now reach the part, or no longer.
                self.stale.where_used = true;
                // The Drawings tile's part's revision (its drawings') moved.
                if self.drawings.open
                    && let Some(part) = self.drawings.part.clone()
                {
                    let read = self.drawings.list.as_ref().and_then(|l| l.revision.clone());
                    let moved = params["parts"].as_array().into_iter().flatten().any(|r| {
                        r["part"] == part.as_str() && r["revision"].as_str() != read.as_deref()
                    });
                    if moved {
                        self.stale.drawing_list = true;
                    }
                }
                for report in params["parts"].as_array().into_iter().flatten() {
                    let Some(id) = report["part"].as_str() else {
                        continue;
                    };
                    let mut l = Listed::from_json(report);
                    l.features = report["features"].as_array().map_or(0, Vec::len);
                    if self.model.listed.insert(id.to_owned(), l).is_none() {
                        self.model.uses_moved = true;
                    }
                    // What the window hasn't loaded and doesn't show stays
                    // a line in the tree.
                    let shown = self.model.shown().contains(&id);
                    if !self.model.parts.contains_key(id) && !shown {
                        self.model.generation += 1;
                        continue;
                    }
                    // An assembly's occurrences come only when asked for;
                    // the draft is rebuilt over the files that moved.
                    if report["kind"] == "assembly" && report["occurrences"].is_null() {
                        self.stale.parts.insert(id.to_owned());
                    } else if self.model_rev().is_some() {
                        self.model.loading.remove(id);
                        self.stale.parts.insert(id.to_owned());
                    } else {
                        self.part_changed(report);
                    }
                }
                for id in params["removed"].as_array().into_iter().flatten() {
                    self.stale.parts.remove(id.as_str().unwrap_or_default());
                    self.model.remove_part(id.as_str().unwrap_or_default());
                    // The project's model shows in the open part's place.
                    if self.model.gone.is_some() && self.model.gone.as_deref() == id.as_str() {
                        self.view.refocused = true;
                    }
                }
                if params["uses_changed"] == true {
                    self.stale.uses = true;
                }
                // What the working files differ by changed with them, and
                // so may their damage (a conflict record comes and goes
                // with a file) and the history's uncommitted changes.
                self.stale.diff = true;
                // A proposal may be stale now.
                if self.pdm.releases_open {
                    self.stale.release_check = true;
                }
                self.stale.doctor = true;
                self.stale.history = true;
                self.stale.branches = true;
                self.stale.branch = true;
                self.stale.deps = true;
                self.stale.equations = true;
                // A drawing came, went or changed its name.
                self.stale.drawn = true;
            }
            "project.changed" => {
                // The project's parameters may have changed.
                self.stale.equations = true;
                // Parts came or went: the list, and what the window shows.
                self.stale.part_list = true;
                // The manifest may have its ID now, or ryupdm.json changed.
                self.stale.pdm_config = true;
                // Parts came or went, or the declared properties changed.
                self.stale.bom = true;
                self.stale.where_used = true;
                // Parts came or went: damage may have too.
                self.stale.doctor = true;
                self.stale.history = true;
                self.stale.branches = true;
                self.stale.branch = true;
                self.stale.deps = true;
                if let Some(u) = params["default_unit"].as_str()
                    && u != self.model.default_unit
                {
                    self.model.default_unit = u.to_owned();
                    self.model.generation += 1;
                    // Dimensions' labels say their values in it.
                    for part in self.model.clear_sketches() {
                        self.fetch_sketches(&part);
                    }
                }
            }
            "config.changed" => {
                self.session.settings.changed(params);
                if params["key"] == "display.quality" {
                    self.model.base = self.display_quality();
                    let all = self.model.clear_meshes();
                    self.fetch(all);
                    for part in self.model.clear_sketches() {
                        self.fetch_sketches(&part);
                    }
                    if let Some(c) = &mut self.comparing.compare {
                        c.clear_ghosts();
                        self.fetch_ghosts();
                    }
                }
                if params["scope"] == "project" {
                    self.load_settings();
                }
            }
            "merge.changed" => {
                // A resolution in hand, and why the last one failed, outlast
                // a status the files' moving made.
                self.branches.merge_rev += 1;
                self.branches.merge = match (params["merging"].as_bool(), params.get("status")) {
                    (Some(true), Some(s)) => {
                        Some(Merge::of(s.clone()).keeping(self.branches.merge.as_ref()))
                    }
                    (Some(true), None) => Some(Merge::broken(
                        serde_json::from_value(params["error"].clone())
                            .unwrap_or_else(|_| Error::new(Code::Internal, "no merge status")),
                    )),
                    _ => None,
                };
                self.rediagnose();
            }
            "pdm.changed" => {
                self.pdm.states.changed(params);
                if self.pdm.releases_open {
                    self.load_releases();
                }
                // Labels resolve differently, and rows' states moved; a
                // release may have become official.
                self.reload_bom();
                self.read_where_used();
            }
            "progress" => {
                let me = self.link.participant.clone();
                self.progress.published(&me, params, Instant::now());
            }
            "activity.appended" => {
                self.activity.appended(params);
                // An agent's change is work to keep in frame (#812).
                if self.follows_work() {
                    self.view.work.activity(params, Instant::now());
                }
                let me = self.link.participant.clone();
                self.toasts.activity(params, &me, Instant::now());
                // The material library defines no part, yet colours them.
                if params
                    .to_string()
                    .contains(ryucad::doc::materials::MATERIALS)
                {
                    self.read_appearance();
                }
            }
            // The worktree this window compares with changed: its diff,
            // and (once read) its row and preview.
            "compare.changed" => {
                self.ask_diff();
                self.reload_branches();
            }
            "app.open" => self.raised = true,
            "participant.changed" => {
                // What an agent points at now, against before, is work to
                // keep in frame (#812).
                let id = params["participant"]["id"].as_str().map(str::to_owned);
                let before = id
                    .as_deref()
                    .and_then(|i| self.session.people.get(i))
                    .map(crate::core::work::pointing)
                    .unwrap_or_default();
                self.session
                    .heard(&self.link.participant, |all| all.changed(params));
                if self.follows_work()
                    && let Some(p) = id.as_deref().and_then(|i| self.session.people.get(i))
                {
                    self.view.work.pointed(&before, p, Instant::now());
                }
                self.follow_draft();
                self.follow_focus();
                self.follow_sections();
                self.follow_explode();
                self.follow_motion();
                self.follow_following();
                // Following someone who left ends.
                if self
                    .session
                    .following
                    .as_ref()
                    .is_some_and(|f| self.session.people.get(f).is_none())
                {
                    self.session.following = None;
                }
            }
            // Too much was missed: start again from the daemon's state.
            "resync" => {
                self.load();
                self.send(
                    Request::ParticipantList {},
                    Route::Session(session::Asked::People),
                );
            }
            _ => {}
        }
    }

    fn part_changed(&mut self, report: &Value) {
        // Its explodes may have changed with it.
        if self
            .assembly
            .explodes
            .part
            .as_deref()
            .is_some_and(|p| report["part"] == p)
        {
            self.read_explodes();
        }
        // Its motions and their frames may have changed with it; the last
        // sweep goes stale (asked again only when someone asks).
        if self
            .assembly
            .motions
            .part
            .as_deref()
            .is_some_and(|p| report["part"] == p)
        {
            self.assembly.motions.frames = None;
            self.read_motions();
            if let Some(w) = self.assembly.motions.sweep.as_mut() {
                w.stale = true;
            }
        }
        // Its named views may have changed with it.
        if self
            .view
            .views
            .part
            .as_deref()
            .is_some_and(|p| report["part"] == p)
        {
            self.read_views();
        }
        // Interference found for this assembly goes stale: it is asked
        // again only when someone asks (design 525).
        if let Some(i) = self
            .assembly
            .interference
            .as_mut()
            .filter(|i| report["part"] == i.part.as_str())
        {
            i.mark_stale();
            self.model.generation += 1;
        }
        // So are clearances, a weight and the Measure tool's picks that
        // read the part.
        let changed = report["part"].as_str().unwrap_or_default();
        let reads = |r: &str| r == changed || r.starts_with(&format!("{changed}/"));
        if self
            .assembly
            .clearance
            .as_ref()
            .is_some_and(|c| c.part == changed)
        {
            self.check_clearance();
        }
        if let Some(of) = self
            .view
            .mass
            .as_ref()
            .map(|m| m.of.clone())
            .filter(|of| reads(of))
        {
            self.weigh(&of);
        }
        // A pick's reference, or a meeting point's two (35.D).
        let named = |p: &serde_json::Value| -> Vec<String> {
            match p["intersection"].as_array() {
                Some(m) => m
                    .iter()
                    .filter_map(|r| r.as_str().map(str::to_owned))
                    .collect(),
                None => p
                    .as_str()
                    .or_else(|| p["ref"].as_str())
                    .map(str::to_owned)
                    .into_iter()
                    .collect(),
            }
        };
        if self
            .view
            .measure
            .picks
            .iter()
            .flat_map(named)
            .any(|r| reads(&r))
        {
            self.measure_now();
        }
        // A form nobody is typing in follows the files.
        if let Some(f) = &self.forms.form
            && report["part"] == f.part.as_str()
            && report["revision"] != f.revision.as_str()
            && !f.dirty()
            && !f.saving
        {
            let (part, id) = (f.part.clone(), f.feature.clone());
            self.read_form(part, id, None);
        }
        // So do the parameters, and a dimension's form.
        if let Some(p) = &self.parameters.params
            && report["part"] == p.part.as_str()
            && report["revision"] != p.revision.as_str()
            && !p.dirty()
            && !p.saving
        {
            let part = p.part.clone();
            self.read_params(part, None);
        }
        if let Some(p) = &self.pdm.props
            && report["part"] == p.part.as_str()
            && report["revision"] != p.revision.as_str()
            && !p.dirty()
            && !p.saving
        {
            let part = p.part.clone();
            self.read_props(part, None);
        }
        if let Some(f) = &self.forms.dimension
            && report["part"] == f.part.as_str()
            && report["revision"] != f.revision.as_str()
            && !f.dirty()
            && !f.saving
        {
            let (p, s, c) = (f.part.clone(), f.sketch.clone(), f.constraint.clone());
            self.read_dimension(p, s, c, Why::Shown);
        }
        let wanted = self.model.apply_part(report);
        self.fetch(wanted);
        // What the chosen feature made moves with its part.
        if let Some(key) = self.model.made_for.clone()
            && report["part"] == key.0.as_str()
            && self
                .model
                .made
                .as_ref()
                .is_none_or(|m| report["revision"] != m.revision.as_str())
        {
            self.ask_made(key);
        }
        // So does what a chosen unfold or refold paints.
        if let Some(key) = self.model.made_for.clone()
            && report["part"] == key.0.as_str()
        {
            self.ask_sheet_paint(&key);
        }
        // And the flat view, read again at the part's new revision.
        if let Some(v) = &mut self.model.flat_view
            && report["part"] == v.part.as_str()
            && let Some(r) = report["revision"].as_str()
            && r != v.revision
        {
            v.revision = r.to_owned();
            v.lines = None;
            v.error = None;
            self.read_flat_view();
        }
        // So does how the chosen sweep or loft is drawn.
        if let Some(key) = self.model.made_for.clone()
            && report["part"] == key.0.as_str()
            && self.model.swept_at.as_deref() != report["revision"].as_str()
        {
            self.model.swept = None;
            self.ask_swept(&key);
        }
        if let Some(part) = report["part"].as_str() {
            self.fetch_sketches(part);
        }
        // What waited for it opens.
        if self.model.opening.is_some() {
            self.follow_open();
        }
    }
}

/// An `import` of the file at `path`, replacing `update` when given; a
/// dry run plans without writing. Bodies are references unless `solid`.
fn import_request(path: &str, update: Option<String>, dry_run: bool, solid: bool) -> Request {
    Request::Import {
        path: absolute(path).display().to_string(),
        part: None,
        into: None,
        product: None,
        dry_run,
        expected_revision: None,
        update,
        solid,
        flatten: false,
        search: Vec::new(),
    }
}

/// `path` made absolute against the app's own folder: the daemon reads a
/// relative path against the project's.
fn absolute(path: &str) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| PathBuf::from(path))
}

#[cfg(test)]
mod tests;
