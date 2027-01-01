//! The app's window: a project open (the viewport between the feature
//! tree, the participants bar, the property panel, the activity and the
//! status line), or a damaged project being repaired.

use crate::core::doctor::Offline;
use crate::core::geometry::{self, Geometry, Tracker};
use crate::core::link::Wake;
use crate::core::model::PROJECTS_MODEL;
use crate::core::nav::Navigation;
use crate::core::workspace::Workspace;
use crate::ui::start::{self, Start};
use crate::ui::style::{self, Contrast, Look};
use crate::ui::view::View;
use crate::ui::{commands, dialogs, doctor, menu, panels};
use eframe::egui;
use ryucad::client::Daemon;
use ryucad::doc::project::find_project;
use ryucad::error::{Code, Result};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// The name a window says hello with: the OS user and the first window
/// number no other window of theirs has, `dana (window 2)`.
pub fn window_name(user: &str, participants: &serde_json::Value) -> String {
    let taken: Vec<&str> = participants
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["kind"] == "human")
        .filter_map(|p| p["name"].as_str())
        .collect();
    (1..)
        .map(|n| format!("{user} (window {n})"))
        .find(|name| !taken.contains(&name.as_str()))
        .expect("a free number")
}

/// How often the tiles are saved while they change.
pub const LAYOUT_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

/// How long a closing window waits for its tiles' last save: long enough
/// for a daemon to answer, short enough that a hung one can't hold the
/// window open.
pub const LAYOUT_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a closing window waits for its thumbnail: a render of what
/// the daemon has built takes milliseconds, and a hung one can't hold the
/// window open.
pub const THUMBNAIL_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// Close, on the start window and the repair window, which have no
/// keymap of their own: `file.close`'s default.
const CLOSE: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::W);

/// The OS user's name.
pub fn os_user() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("USERNAME"))
        .unwrap_or_else(|_| "someone".to_owned())
}

/// Opens the project at `root` as a new window of the OS user's.
pub fn open_workspace(root: &Path, daemon: &Daemon, wake: Wake) -> Result<Workspace> {
    let mut conn = daemon.connect(root)?;
    let list = conn
        .call(&ryucad::proto::Request::ParticipantList {})
        .map_err(|e| ryucad::error::Error::new(ryucad::error::Code::Daemon, e.to_string()))??;
    let name = window_name(&os_user(), &list["participants"]);
    drop(conn);
    Workspace::open(root, daemon, &name, wake)
}

/// The window geometry the `app.window` preference holds, if sensible.
pub fn saved_geometry() -> Option<Geometry> {
    Geometry::from_value(&ryucad::config::user("app.window"))
}

/// The `ui.style` preference as the preferences file has it.
fn user_look() -> Look {
    Look::parse(
        ryucad::config::user("ui.style")
            .as_str()
            .unwrap_or_default(),
    )
}

/// The `ui.contrast` preference as the preferences file has it.
fn user_contrast() -> Contrast {
    Contrast::parse(
        ryucad::config::user("ui.contrast")
            .as_str()
            .unwrap_or_default(),
    )
}

/// The zoom factor a `ui.scale` value gives: within its bounds, 1 when it
/// isn't a number.
pub fn scale_of(v: &serde_json::Value) -> f32 {
    v.as_f64()
        .unwrap_or(1.0)
        .clamp(ryucad::config::MIN_SCALE, ryucad::config::MAX_SCALE) as f32
}

/// The desktop's text scale the window itself must apply (#1026), as
/// `f32` bits: 1 unless [`set_desktop_text_scale`] said otherwise.
static DESKTOP_TEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// The desktop's text scale, which the window multiplies `ui.scale` by:
/// on native Wayland GNOME's Large Text (`text-scaling-factor`) reaches no
/// app through the compositor's scale, as it does through XWayland's DPI
/// (#1026). `main` sets it for the real window only.
pub fn set_desktop_text_scale(f: f32) {
    let f = if f.is_finite() {
        f.clamp(0.5, 3.0)
    } else {
        1.0
    };
    DESKTOP_TEXT.store(f.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

fn desktop_text_scale() -> f32 {
    f32::from_bits(DESKTOP_TEXT.load(std::sync::atomic::Ordering::Relaxed))
}

/// GNOME's text scaling factor, as `gsettings get
/// org.gnome.desktop.interface text-scaling-factor` prints it (`1.5`).
pub fn parse_text_scale(out: &str) -> Option<f32> {
    out.trim()
        .parse::<f32>()
        .ok()
        .filter(|f| f.is_finite() && *f > 0.0)
}

/// Gives the window `scale` (`ui.scale`) as egui's zoom factor, times the
/// desktop's text scale where the window applies it itself (#1026).
/// egui's own Ctrl+= and Ctrl+- are off: View > Zoom in and Zoom out write
/// the preference, so the size lasts and every window takes it.
pub fn apply_scale(ctx: &egui::Context, scale: f32) {
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    let scale = scale * desktop_text_scale();
    if (ctx.zoom_factor() - scale).abs() > 1e-4 {
        ctx.set_zoom_factor(scale);
    }
}

/// An open project's window.
pub struct Opened {
    pub ws: Workspace,
    pub view: View,
    /// A text field had the keyboard when the last frame ended: egui lets
    /// go of a field on Esc before the window's keys are read, so this
    /// frame's Esc is still the field's (a form's revert, not clearing the
    /// selection). The tree's rows don't count: Esc there clears.
    pub typing: bool,
    /// The tiles round the viewport (`ui::shell`, the `ui.layout`
    /// preference).
    pub tiles: egui_tiles::Tree<crate::ui::shell::Pane>,
    /// The tiles changed: saved at most once a second (`LAYOUT_EVERY`).
    pub layout_dirty: bool,
    /// What the tiles' tables keep between frames.
    pub kept: crate::ui::tiles::Kept,
    layout_saved: Option<Instant>,
    /// The tree's rows opened or closed by hand changed: saved to
    /// `ui.tree`, this project's own preference, at most once a second.
    tree_dirty: bool,
    tree_saved: Option<Instant>,
    /// A SpaceMouse's events, motion and status (#1276).
    pub device: crate::core::spacemouse::Held,
    /// Why the saved layout wasn't used, said once in the status line.
    pub layout_note: Option<String>,
    pub dialogs: menu::Dialogs,
    pub doctor: doctor::State,
    /// Recent projects, newest first, for the File menu.
    pub recent: Vec<PathBuf>,
    /// A revision being typed to compare with (View > Compare with…).
    pub compare_with: Option<String>,
    /// A STEP dialog's Browse… was pressed: the OS's file dialog opens
    /// once the frame is done.
    pub browse: Option<crate::ui::step::Browse>,
    /// The command palette, while it is open.
    pub palette: Option<crate::ui::palette::Palette>,
    /// Commands the palette ran, newest first.
    pub recent_commands: Vec<&'static str>,
    /// The Shortcuts tile's search and the chord it waits for.
    pub shortcuts: crate::ui::shortcuts::Shortcuts,
    /// A merge was in progress at the last frame: its start opens the
    /// Conflicts tile, its end closes it.
    merging: bool,
    /// The effective keys: the registry's, the navigation preset's, then
    /// `ui.keys` ([`crate::core::keys::Keymap`]).
    pub keymap: crate::core::keys::Keymap,
    /// What the keymap was made from, so it is made again only when that
    /// changes.
    keymap_from: (Navigation, serde_json::Value),
    /// Which tile has the keyboard (F6, a click, Tab; `core::focus`).
    pub focus: crate::core::focus::Focus,
    /// Tab was pressed into the tile F6 reached: its first control takes
    /// the keyboard as it is drawn.
    pub enter: bool,
    /// The project's thumbnail was asked for, once its first full rebuild
    /// was in (`core::thumbs`).
    thumbnailed: bool,
    /// A thumbnail being made, which a closing window waits for a little.
    thumbnail: Option<std::thread::JoinHandle<()>>,
}

/// What the window shows.
pub enum Screen {
    /// No project: recent projects and Open.
    Start(Box<Start>),
    Opened(Box<Opened>),
    /// A folder with parts but no manifest: repaired before it opens.
    Damaged(Box<(Offline, doctor::State)>),
}

/// The app's state.
pub struct App {
    pub screen: Screen,
    pub daemon: Daemon,
    wake: Wake,
    /// The window title last set.
    titled: Option<String>,
    /// The window has asked for the foreground once, when it first showed.
    shown: bool,
    /// Open…, New project… or Open sample… was chosen: the folder dialog
    /// runs once the frame is done, not in the middle of drawing it.
    pick: Option<start::Pick>,
    /// Gives the folder in place of the OS's dialog: for the window tests,
    /// which can't answer one.
    pub choose_folder: Option<Box<dyn FnMut(start::Pick) -> Option<PathBuf>>>,
    /// A Ctrl+click (macOS) is down, so its release is a right one too.
    ctrl_click: bool,
    /// The window's inner size, in points, and its scale at the last frame.
    size: Option<(egui::Vec2, f32)>,
    /// The window's size, saved in `app.window` once it settles.
    geometry: Tracker,
    /// The SpaceMouse backend (#1276): running unless `input.spacemouse`
    /// is `off`, across projects.
    spacemouse: Option<crate::ui::spacemouse::Devices>,
    /// A device that can't be read was said.
    spacemouse_said: bool,
    /// Opens a link clicked (#1967); the window tests record it.
    pub opener: Box<dyn FnMut(&str)>,
    /// Holds the window's close, and leaving a project for another or for
    /// the start window, while a write is unanswered (#2628).
    closing: ryu_app::closing::Closing,
    /// What waits on `closing`: Close or Open, or with `None` the window.
    leaving: Option<menu::Action>,
}

impl App {
    /// Uses `d` for the SpaceMouse (tests' fake devices).
    pub fn use_devices(&mut self, d: crate::ui::spacemouse::Devices) {
        self.spacemouse = Some(d);
    }

    /// The app on the project in or above `dir`, or the start window with
    /// none. It repaints whenever anything arrives.
    pub fn open(ctx: &egui::Context, dir: Option<&Path>, daemon: &Daemon) -> App {
        crate::ui::fonts::install(ctx);
        // The start window wears the user's style, contrast and scale
        // too; an open project follows the preferences as the daemon
        // announces them.
        style::apply(ctx, user_look(), user_contrast());
        apply_scale(ctx, scale_of(&ryucad::config::user("ui.scale")));
        let ctx = ctx.clone();
        let wake: Wake = Arc::new(move || ctx.request_repaint());
        let spacemouse = (ryucad::config::user("input.spacemouse") != "off")
            .then(|| crate::ui::spacemouse::Devices::start(wake.clone()));
        let mut app = App {
            screen: Screen::Start(Box::default()),
            daemon: daemon.clone(),
            wake,
            titled: None,
            shown: false,
            pick: None,
            choose_folder: None,
            size: None,
            ctrl_click: false,
            geometry: Tracker::new(saved_geometry()),
            spacemouse,
            spacemouse_said: false,
            opener: ryu_app::links::opener("ryucad-app", "RYUCAD_BROWSER"),
            closing: Default::default(),
            leaving: None,
        };
        if let Some(dir) = dir {
            app.go(dir);
        }
        app
    }

    /// Opens the project in or above `dir`: a damaged one to its repairs,
    /// a folder that isn't one to the offer of a new project. A project
    /// already open is left once its writes are answered.
    pub fn go(&mut self, dir: &Path) {
        if self.closing.ask(self.writes(), Instant::now()) {
            self.go_now(dir);
        } else {
            self.leaving = Some(menu::Action::Open(Some(dir.to_owned())));
        }
    }

    /// The writes the open project's window has sent.
    fn writes(&self) -> Option<ryu_app::link::Writes> {
        match &self.screen {
            Screen::Opened(o) => Some(o.ws.link.writes()),
            _ => None,
        }
    }

    /// Holds back a close of the window while a write is unanswered, and
    /// leaves the project or the window once it can be.
    fn leave_when_saved(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        if self.closing.hold(ctx, self.writes(), now) {
            self.leaving = None;
        }
        if !self.closing.frame(ctx, now) {
            return;
        }
        match self.leaving.take() {
            Some(menu::Action::Open(Some(dir))) => self.go_now(&dir),
            Some(menu::Action::Close) => self.close_project(),
            _ => self.closing.close(ctx),
        }
    }

    /// The open project closed, the start window shown.
    fn close_project(&mut self) {
        if let Screen::Opened(o) = &mut self.screen {
            o.save_layout_before_closing();
            o.save_tree_before_closing();
            o.thumbnail_before_closing();
        }
        self.screen = Screen::Start(Box::default());
    }

    fn go_now(&mut self, dir: &Path) {
        // Another project in this window: the open one is left as closing
        // would leave it.
        if let Screen::Opened(o) = &mut self.screen {
            o.save_layout_before_closing();
            o.save_tree_before_closing();
            o.thumbnail_before_closing();
        }
        let failed =
            |app: &mut App, not_a_project: Option<PathBuf>, error: Option<ryucad::error::Error>| {
                let mut start = Start::new();
                start.not_a_project = not_a_project;
                start.error = error;
                app.screen = Screen::Start(Box::new(start));
            };
        match find_project(dir) {
            Ok((root, true)) => {
                let offline = Offline::new(&root, &self.daemon, self.wake.clone());
                self.screen = Screen::Damaged(Box::new((offline, doctor::State::default())));
            }
            Ok((root, false)) => match open_workspace(&root, &self.daemon, self.wake.clone()) {
                Ok(ws) => self.screen = Screen::Opened(Box::new(Opened::new(ws))),
                Err(e) => failed(self, None, Some(e)),
            },
            Err(e) if e.code == Code::ProjectNotFound => {
                let dir = dir
                    .canonicalize()
                    .map_or_else(|_| dir.to_path_buf(), ryucad::doc::project::plain);
                failed(self, Some(dir), None);
            }
            Err(e) => failed(self, None, Some(e)),
        }
    }

    /// Makes `dir` a project (`ryucad init`), then opens it.
    fn create(&mut self, dir: &Path) {
        let made = crate::core::doctor::cli(&self.daemon, dir, &["init".to_owned()]).map(drop);
        self.opened_or_said(dir, made);
    }

    /// Opens the project `made` made in `dir`, or says why it failed on
    /// the start screen, opening nothing.
    fn opened_or_said(&mut self, dir: &Path, made: Result<()>) {
        match made {
            Ok(()) => self.go(dir),
            Err(e) => {
                if !matches!(self.screen, Screen::Start(_)) {
                    self.screen = Screen::Start(Box::default());
                }
                if let Screen::Start(s) = &mut self.screen {
                    s.error = Some(e);
                }
            }
        }
    }

    /// What a folder chosen for `why` is for: opened, made a new project,
    /// or given the sample.
    pub fn picked(&mut self, why: start::Pick, dir: &Path) {
        match why {
            start::Pick::Open => self.go(dir),
            start::Pick::New => {
                let made = crate::core::start::new_project(&self.daemon, dir);
                self.opened_or_said(dir, made);
            }
            start::Pick::Sample => {
                let made = crate::core::start::open_sample(&self.daemon, dir);
                self.opened_or_said(dir, made);
            }
        }
    }

    /// The open project. Panics if there is none: for tests.
    pub fn opened(&self) -> &Opened {
        match &self.screen {
            Screen::Opened(o) => o,
            _ => panic!("no project is open"),
        }
    }

    /// The open project, to change. Panics if there is none: for tests.
    pub fn opened_mut(&mut self) -> &mut Opened {
        match &mut self.screen {
            Screen::Opened(o) => o,
            _ => panic!("no project is open"),
        }
    }

    /// The window's title: what is open (#2403), as the band says it.
    pub fn title(&self) -> String {
        let name = |root: &Path| {
            root.file_name().map_or_else(
                || root.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        match &self.screen {
            Screen::Start(_) => "ryucad".to_owned(),
            Screen::Opened(o) => format!("{} — ryucad", o.whats_open()),
            Screen::Damaged(d) if d.0.openable() => {
                format!("{} (repaired) — ryucad", name(&d.0.root))
            }
            Screen::Damaged(d) => format!("{} (needs repair) — ryucad", name(&d.0.root)),
        }
    }

    /// One frame.
    pub fn frame(&mut self, ui: &mut egui::Ui, gpu: Option<&eframe::egui_wgpu::RenderState>) {
        let ctx = ui.ctx().clone();
        let title = self.title();
        if self.titled.as_ref() != Some(&title) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.titled = Some(title);
        }
        // Folders the desktop asked to open (#1022).
        crate::ui::opened::wake_with(&ctx);
        let start = matches!(self.screen, Screen::Start(_));
        for r in crate::ui::opened::route(start, crate::ui::opened::take()) {
            match r {
                crate::ui::opened::Route::Here(dir) => self.go(&dir),
                crate::ui::opened::Route::Elsewhere(dir) => {
                    crate::ui::opened::elsewhere(&self.daemon.exe, &dir);
                }
            }
        }
        // The SpaceMouse (#1276): started or stopped as its preference
        // says, its events and status handed to the open project.
        if let Screen::Opened(o) = &mut self.screen {
            let on = o.ws.session.settings.text("input.spacemouse", "auto") != "off";
            if on && self.spacemouse.is_none() {
                self.spacemouse = Some(crate::ui::spacemouse::Devices::start(self.wake.clone()));
            } else if !on {
                // Off mid-deflection: the view stops where it is.
                self.spacemouse = None;
                o.device.motion = Default::default();
                o.device.events.clear();
            }
            match &self.spacemouse {
                Some(d) => {
                    o.device.events.extend(d.take());
                    let status = d.status();
                    o.device.status = status.text();
                    if matches!(status, crate::ui::spacemouse::Status::Unreadable { .. })
                        && !self.spacemouse_said
                    {
                        self.spacemouse_said = true;
                        o.device.note = Some(format!("SpaceMouse: {}", status.text()));
                    }
                }
                None => o.device.status = crate::ui::spacemouse::Status::Off.text(),
            }
        }
        let mut go = None;
        match &mut self.screen {
            Screen::Start(s) => match start::show(ui, s) {
                Some(start::Action::Open(dir)) => go = Some(menu::Action::Open(Some(dir))),
                Some(start::Action::Pick(why)) => self.pick = Some(why),
                Some(start::Action::Quit) => go = Some(menu::Action::Quit),
                Some(start::Action::Create(dir)) => {
                    self.create(&dir);
                    return;
                }
                None => {}
            },
            Screen::Opened(o) => go = o.frame(ui, gpu),
            Screen::Damaged(d) => {
                let (offline, state) = &mut **d;
                offline.poll();
                if doctor::damaged(ui, offline, state) {
                    go = Some(menu::Action::Open(Some(offline.root.clone())));
                }
            }
        }
        match go {
            Some(menu::Action::Open(Some(dir))) => self.go(&dir),
            Some(menu::Action::Open(None)) => self.pick = Some(start::Pick::Open),
            Some(menu::Action::Close) => {
                if self.closing.ask(self.writes(), Instant::now()) {
                    self.close_project();
                } else {
                    self.leaving = Some(menu::Action::Close);
                }
            }
            Some(menu::Action::Quit) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            // With no project open, Close closes the window.
            None if !matches!(self.screen, Screen::Opened(_))
                && ctx.input_mut(|i| i.consume_shortcut(&CLOSE)) =>
            {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            None => {}
        }
    }
}

impl Opened {
    /// What is open, as the band says it: `bezel, in shell_concept`, the
    /// part or assembly shown and the project's folder, and a merge in
    /// progress; the folder alone while several parts are shown.
    pub fn whats_open(&self) -> String {
        let root = &self.ws.root;
        let project = root.file_name().map_or_else(
            || root.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        let merge = match &self.ws.branches.merge {
            Some(m) => format!(" ({} in progress)", m.step()),
            None => String::new(),
        };
        match self.ws.model.open_name() {
            Some(one) if one != PROJECTS_MODEL => format!("{one}, in {project}{merge}"),
            _ => format!("{project}{merge}"),
        }
    }

    pub fn new(ws: Workspace) -> Opened {
        let mut o = Opened {
            ws,
            view: View::new(),
            typing: false,
            tiles: egui_tiles::Tree::empty(crate::ui::shell::tree_id()),
            layout_dirty: false,
            kept: Default::default(),
            layout_saved: None,
            tree_dirty: false,
            tree_saved: None,
            device: Default::default(),
            layout_note: None,
            dialogs: menu::Dialogs::default(),
            doctor: doctor::State::default(),
            recent: crate::core::recent::load(),
            compare_with: None,
            browse: None,
            palette: None,
            recent_commands: Vec::new(),
            shortcuts: Default::default(),
            merging: false,
            keymap: crate::core::keys::Keymap::new(Navigation::default(), &serde_json::json!({})),
            keymap_from: (Navigation::default(), serde_json::json!({})),
            thumbnailed: false,
            thumbnail: None,
            focus: Default::default(),
            enter: false,
        };
        o.view.look = user_look();
        o.view.contrast = user_contrast();
        let read = crate::core::layout::read(&ryucad::config::user("ui.layout"));
        o.tiles = crate::ui::shell::tree(&read.root);
        o.layout_note = read.note;
        o.view
            .tree
            .restore(&ryucad::config::local(&o.ws.root, "ui.tree"));
        // Damage that doesn't stop the project opening shows as badges.
        o.ws.diagnose();
        o
    }

    /// One frame: take what arrived, then draw. Returns what the menus ask
    /// of the app.
    pub fn frame(
        &mut self,
        ui: &mut egui::Ui,
        gpu: Option<&eframe::egui_wgpu::RenderState>,
    ) -> Option<menu::Action> {
        let ctx = ui.ctx().clone();
        // Before the menus draw: an Escape that closes one is theirs.
        let popup_open = egui::Popup::is_any_open(&ctx);
        // The tiles this frame draws are noted afresh; a press takes the
        // keyboard to the tile it lands in.
        self.focus.begin();
        if let Some(p) = ctx.input(|i| {
            i.pointer
                .any_pressed()
                .then(|| i.pointer.interact_pos())
                .flatten()
        }) {
            self.focus.clicked(p);
        }
        {
            let _p = crate::core::clock::enter("pump");
            self.ws.pump();
        }
        // `ryucad open` asked for this window.
        if std::mem::take(&mut self.ws.raised) {
            for c in crate::ui::platform::raise(crate::ui::platform::wayland()) {
                ctx.send_viewport_cmd(c);
            }
        }
        self.read_recent();
        self.thumbnail_once_built();
        {
            let _p = crate::core::clock::enter("tick");
            self.ws.tick(Instant::now());
        }
        // Keep frames coming while something is due.
        if self.ws.camera_due() {
            ctx.request_repaint_after(crate::core::workspace::CAMERA_EVERY);
        }
        // Play draws a frame each refresh.
        if self.ws.assembly.motions.playing() {
            ctx.request_repaint();
        }
        // An error leaves the status line on time, mouse or not.
        if let Some(d) = self.ws.error_due(Instant::now()) {
            ctx.request_repaint_after(d);
        }
        // A change's doctor's report is asked once the project goes quiet.
        if let Some(d) = self.ws.doctor_due(Instant::now()) {
            ctx.request_repaint_after(d);
        }
        if let Some(at) = self.ws.retry_at() {
            ctx.request_repaint_after(at.saturating_duration_since(Instant::now()));
        }
        // A bar due to show, a toast due to go; the bar moves while shown.
        if let Some(d) = self.ws.feedback_due(Instant::now()) {
            ctx.request_repaint_after(d);
        }
        if self.ws.progress.shown(Instant::now()).is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.ws.focused = ctx.input(|i| i.focused);
        self.apply_preferences(&ctx);
        self.view.commands = commands::shown(self, &ctx);
        let bars = crate::core::clock::enter("bars");
        let action = menu::bar(ui, self);
        let tools = egui::Panel::top("toolbar")
            .show(ui, |ui| crate::ui::toolbar::bar(ui, self))
            .inner;
        let action = action.or(tools);
        let action = action.or_else(|| commands::keys(self, &ctx, popup_open));
        let switch = egui::Panel::bottom("status")
            .show(ui, |ui| panels::status(ui, &mut self.ws, &self.view))
            .inner;
        // The status line's branch, clicked: the others, as File > Switch
        // branch… lists them (#671).
        let action = if switch {
            action.or_else(|| commands::run(self, &ctx, "project.switch_branch", None))
        } else {
            action
        };
        let p = self.view.palette(ctx.theme() == egui::Theme::Dark);
        if self.ws.lost {
            egui::Panel::top("disconnected")
                .frame(
                    egui::Frame::new()
                        .fill(crate::ui::feedback::disconnected_fill(&p))
                        .stroke(egui::Stroke::new(1.0, style::rgb(p.danger)))
                        .inner_margin(egui::Margin::symmetric(12, 4)),
                )
                .show(ui, |ui| {
                    crate::ui::feedback::disconnected(ui, &mut self.ws, &p)
                });
        }
        if let Some(c) = crate::ui::modes::colour(self.ws.session.mode, &p) {
            egui::Panel::top("mode")
                .frame(
                    egui::Frame::new()
                        .fill(crate::ui::feedback::tint(c, &p))
                        .stroke(egui::Stroke::new(1.0, style::rgb(c)))
                        .inner_margin(egui::Margin::symmetric(12, 4)),
                )
                .show(ui, |ui| crate::ui::modes::bar(ui, &mut self.ws, &p));
        }
        drop(bars);
        // The tiles on the look's own colour: a window clears to it, but
        // not every renderer does (the snapshots' doesn't).
        let fill = ui.visuals().panel_fill;
        egui::CentralPanel::no_frame()
            .frame(egui::Frame::new().fill(fill))
            .show(ui, |ui| {
                let mut tiles = std::mem::replace(
                    &mut self.tiles,
                    egui_tiles::Tree::empty(crate::ui::shell::tree_id()),
                );
                let mut b = crate::ui::shell::Behavior {
                    o: self,
                    gpu,
                    edited: false,
                    dropped: false,
                };
                tiles.ui(&mut b, ui);
                if b.dropped {
                    crate::ui::shell::fair_shares(&mut tiles);
                }
                if b.edited {
                    self.layout_dirty = true;
                }
                self.tiles = tiles;
            });
        // Typed in a section plane's field that has gone.
        self.kept.section.settle(&mut self.ws);
        // The row under a panel's pointer: the viewport may have drawn
        // before the panel said so.
        if self.ws.settle_hover(style::HOVER) {
            ctx.request_repaint();
        }
        // The windows, menus and dialogs over the tiles (#1507).
        let _dialogs = crate::core::clock::enter("dialogs");
        self.view.focused = self.focus.has("viewport");
        self.save_layout(&ctx, false);
        self.save_tree(&ctx, false);
        self.follow_merge();
        crate::ui::feedback::card(&ctx, self);
        crate::ui::feedback::toasts(&ctx, self);
        let view = self.view.rect;
        dialogs::settings(&ctx, &mut self.ws, &mut self.dialogs.settings, view);
        dialogs::preferences(&ctx, &mut self.ws, &mut self.dialogs.preferences, view);
        crate::ui::tiles::releases::release_dialogs(&ctx, &mut self.ws, view);
        crate::ui::tiles::branches::branch_dialogs(&ctx, &mut self.ws, view);
        doctor::dialog(
            &ctx,
            &mut self.ws,
            &mut self.dialogs.doctor,
            &mut self.doctor,
            view,
        );
        if let Some(faces) =
            dialogs::interference(&ctx, &mut self.ws, &mut self.dialogs.interference, view)
        {
            self.view.fit_entities(&mut self.ws, &faces);
        }
        dialogs::measure(&ctx, &mut self.ws, view);
        dialogs::appearance(&ctx, &mut self.ws, view);
        dialogs::mass(&ctx, &mut self.ws, &mut self.dialogs.mass, view);
        if let Some(points) =
            dialogs::clearance(&ctx, &mut self.ws, &mut self.dialogs.clearance, view)
        {
            self.view.fit_points(&mut self.ws, &points);
        }
        crate::ui::help::about(&ctx, &mut self.dialogs.about, view, &self.device.status);
        crate::ui::help::agents(&ctx, &mut self.dialogs.agents, &self.ws.root, view);
        let action = action.or_else(|| crate::ui::palette::show(&ctx, self));
        crate::ui::step::import(&ctx, &mut self.ws, &mut self.browse, view);
        if let Some(faces) = crate::ui::export::dialog(&ctx, &mut self.ws, &mut self.browse, view) {
            self.view.fit_entities(&mut self.ws, &faces);
        }
        crate::ui::bom::export(&ctx, &mut self.ws, &mut self.browse, view);
        crate::ui::deps::picker(&ctx, &mut self.ws, view);
        crate::ui::annotate::compose(&ctx, &mut self.view, &mut self.ws, view);
        crate::ui::mate::window(&ctx, &mut self.ws, view);
        // The Markup bar over the viewport, and its keys: each a command.
        let mut marked = crate::ui::markup::bar(&ctx, &mut self.view, &mut self.ws, view);
        marked.extend(std::mem::take(&mut self.view.markup_pressed));
        let mut action = action;
        for id in marked {
            action = action.or(commands::run(self, &ctx, id, None));
        }
        self.view.marking = self.ws.annotations.markup.is_some();
        if let Some(tile) = self.ws.wants_tile.take() {
            crate::ui::shell::open(&mut self.tiles, tile);
            self.layout_dirty = true;
        }
        // What a context menu chose, with what it was opened on.
        let action = match self.view.ran.take() {
            Some((id, target)) => action.or(commands::run(self, &ctx, id, target.as_deref())),
            None => action,
        };
        let action = action.or(self.spacemouse(&ctx));
        // Closing the dialog ends what it paints (#138).
        if !self.dialogs.interference {
            self.ws.assembly.interference = None;
        }
        if !self.dialogs.mass {
            self.ws.view.mass = None;
        }
        if !self.dialogs.clearance {
            self.ws.assembly.clearance = None;
        }
        self.typing = ctx.text_edit_focused();
        action
    }

    /// Tab into the tile F6 reached, while no widget has the keyboard: its
    /// first control takes it, not the window's first (the menu bar).
    /// Taken from the frame's input before egui moves focus with it.
    fn enter_tile(&mut self, ctx: &egui::Context, events: &mut Vec<egui::Event>) {
        // The viewport keeps Tab's hide meaning.
        if !self.focus.entered
            || self.focus.has("viewport")
            || ctx.memory(|m| m.focused()).is_some()
        {
            return;
        }
        let before = events.len();
        events.retain(|e| {
            !matches!(
                e,
                egui::Event::Key {
                    key: egui::Key::Tab,
                    pressed: true,
                    ..
                }
            )
        });
        if events.len() != before {
            self.focus.entered = false;
            self.enter = true;
        }
    }

    /// The Conflicts tile opens, as the first tab on the right, when a
    /// merge starts, and closes itself when it ends.
    fn follow_merge(&mut self) {
        let merging = self.ws.branches.merge.is_some();
        if merging && !self.merging {
            crate::ui::shell::open_first(&mut self.tiles, "conflicts");
        } else if !merging && self.merging {
            crate::ui::shell::close(&mut self.tiles, "conflicts");
        }
        self.merging = merging;
    }

    /// Saves the tiles to `ui.layout` once they changed, at most once a
    /// second, or at once with `now` (the window closing).
    pub fn save_layout(&mut self, ctx: &egui::Context, now: bool) {
        if !self.layout_dirty {
            return;
        }
        let due = self
            .layout_saved
            .is_none_or(|t| t.elapsed() >= LAYOUT_EVERY);
        if !(due || now) {
            ctx.request_repaint_after(LAYOUT_EVERY);
            return;
        }
        if let Some(n) = crate::ui::shell::node(&self.tiles) {
            self.ws.set_config("ui.layout", n.to_value());
        }
        self.layout_dirty = false;
        self.layout_saved = Some(Instant::now());
    }

    /// A SpaceMouse's events this frame (#1276): a button runs its
    /// command; the cap's motion moves the camera, shaped by the
    /// preferences, at the frame's rate, through `Nav::device`, shared like
    /// any camera move (and pausing following the agents' work).
    fn spacemouse(&mut self, ctx: &egui::Context) -> Option<menu::Action> {
        use crate::core::spacemouse::{self as sm, Event};
        let settings = sm::Settings::read(&|k| self.ws.session.settings.get(k).cloned());
        let mut action = None;
        for e in std::mem::take(&mut self.device.events) {
            match e {
                Event::Motion(m) => self.device.motion = m,
                Event::Button { n, pressed: true } => {
                    if let Some(id) = settings.buttons.get(&n).cloned() {
                        action = action.or(commands::run(self, ctx, &id, None));
                    }
                }
                Event::Button { .. } => {}
            }
        }
        if let Some(n) = self.device.note.take() {
            self.ws.toasts.note(&n, false, Instant::now());
        }
        let m = sm::shape(self.device.motion, &settings);
        if m.is_still() || self.view.nav.locked {
            self.device.at = None;
            return action;
        }
        let now = ctx.input(|i| i.time);
        let dt = self.device.at.map_or(0.0, |t| (now - t).clamp(0.0, 0.1));
        self.device.at = Some(now);
        let target = self.view.nav.camera.target;
        let pivot = match self.view.nav.pivot {
            crate::core::nav::Pivot::Centre => self
                .view
                .bounds(&self.ws)
                .map_or(target, |(lo, hi)| [0, 1, 2].map(|k| (lo[k] + hi[k]) / 2.0)),
            crate::core::nav::Pivot::Cursor => target,
        };
        self.view.nav.device(&sm::step(m, dt), pivot);
        self.view.moved(&mut self.ws);
        ctx.request_repaint();
        action
    }

    /// Saves the tree's hand-set rows to `ui.tree` once they changed, at
    /// most once a second, or at once with `now` (#1271).
    pub fn save_tree(&mut self, ctx: &egui::Context, now: bool) {
        self.tree_dirty |= self.view.tree.take_changed();
        if !self.tree_dirty {
            return;
        }
        let due = self.tree_saved.is_none_or(|t| t.elapsed() >= LAYOUT_EVERY);
        if !(due || now) {
            ctx.request_repaint_after(LAYOUT_EVERY);
            return;
        }
        let v = self.tree_value();
        self.ws.set_config("ui.tree", v);
        self.tree_dirty = false;
        self.tree_saved = Some(Instant::now());
    }

    /// `ui.tree` as the tree is now.
    fn tree_value(&self) -> serde_json::Value {
        let (rows, _) = crate::ui::tiles::tree::rows(&self.ws);
        self.view.tree.saved(&rows)
    }

    /// The tree as it was left, saved before the window closes and waited
    /// for (at most `LAYOUT_CLOSE_WAIT`), as the layout is.
    pub fn save_tree_before_closing(&mut self) {
        self.tree_dirty |= self.view.tree.take_changed();
        if !self.tree_dirty {
            return;
        }
        let v = self.tree_value();
        self.ws.set_config_waiting("ui.tree", v, LAYOUT_CLOSE_WAIT);
        self.tree_dirty = false;
    }

    /// Asks for the project's thumbnail once its first full rebuild is in:
    /// nothing waits on the daemon, and it has parts to draw.
    fn thumbnail_once_built(&mut self) {
        if self.thumbnailed
            || !self.ws.idle()
            || self.ws.lost
            || self.ws.model.parts.is_empty()
            || !self.ws.model.thumbnailed()
        {
            return;
        }
        self.thumbnailed = true;
        self.thumbnail = crate::core::thumbs::make_in_background(self.ws.daemon(), &self.ws.root);
    }

    /// The project's thumbnail as the window leaves it, made again and
    /// waited for (at most `THUMBNAIL_CLOSE_WAIT`), so the start screen
    /// shows what was last open.
    pub fn thumbnail_before_closing(&mut self) {
        if self.ws.model.parts.is_empty() || self.ws.lost || !self.ws.model.thumbnailed() {
            return;
        }
        let until = Instant::now() + THUMBNAIL_CLOSE_WAIT;
        // The first may still be on its way; the last write wins.
        let mut waiting: Vec<_> = self.thumbnail.take().into_iter().collect();
        waiting.extend(crate::core::thumbs::make_in_background(
            self.ws.daemon(),
            &self.ws.root,
        ));
        for t in waiting {
            while !t.is_finished() && Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
    }

    /// The tiles as they were left, saved before the window closes and
    /// waited for (at most `LAYOUT_CLOSE_WAIT`): the process may exit as
    /// soon as this returns, and an unsent request would be lost.
    pub fn save_layout_before_closing(&mut self) {
        if !self.layout_dirty {
            return;
        }
        if let Some(n) = crate::ui::shell::node(&self.tiles) {
            self.ws
                .set_config_waiting("ui.layout", n.to_value(), LAYOUT_CLOSE_WAIT);
        }
        self.layout_dirty = false;
        self.layout_saved = Some(Instant::now());
    }

    /// The recent projects, as the daemon last reported them: it puts
    /// this project first when the window says hello.
    fn read_recent(&mut self) {
        if let Some(v) = self.ws.session.settings.get("app.recent_projects") {
            self.recent = crate::core::recent::parse(v);
        }
    }

    /// The user's preferences, as they stand: the daemon announces every
    /// change, whoever makes it.
    fn apply_preferences(&mut self, ctx: &egui::Context) {
        let theme = match self.ws.session.settings.text("ui.theme", "system") {
            "dark" => egui::ThemePreference::Dark,
            "light" => egui::ThemePreference::Light,
            _ => egui::ThemePreference::System,
        };
        if ctx.options(|o| o.theme_preference) != theme {
            ctx.set_theme(theme);
        }
        let text = |key| {
            self.ws
                .session
                .settings
                .get(key)
                .and_then(serde_json::Value::as_str)
        };
        let look = text("ui.style").map_or(self.view.look, Look::parse);
        let contrast = text("ui.contrast").map_or(self.view.contrast, Contrast::parse);
        if (self.view.look, self.view.contrast) != (look, contrast) {
            style::apply(ctx, look, contrast);
            self.view.look = look;
            self.view.contrast = contrast;
        }
        if let Some(s) = self.ws.session.settings.get("ui.scale") {
            apply_scale(ctx, scale_of(s));
        }
        self.view.nav.style =
            Navigation::parse(self.ws.session.settings.text("ui.navigation", "ryucad"));
        // Turns and glides, unless motion is reduced.
        self.view.nav.animate = self.ws.session.settings.text("ui.motion", "animate") != "reduce";
        // How an orbit turns, about what, and whether drags glide (#1275).
        let s = &self.ws.session.settings;
        self.view.nav.orbit =
            crate::core::nav::Orbit::parse(s.text("ui.orbit", "free"), s.text("ui.orbit_up", "z"));
        self.view.nav.pivot = crate::core::nav::Pivot::parse(s.text("ui.orbit_pivot", "centre"));
        self.view.nav.glides = s
            .get("ui.glide")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        self.view.nav.about = self.ws.orbit_about().map(|a| crate::core::nav::About {
            point: a.point_m,
            axis: a.axis,
        });
        // Which toasts show.
        let notify = self
            .ws
            .session
            .settings
            .get("ui.notify")
            .cloned()
            .unwrap_or_default();
        self.ws.toasts.notify = crate::core::toast::Notify::parse(&notify);
        let keys = self
            .ws
            .session
            .settings
            .get("ui.keys")
            .cloned()
            .unwrap_or_default();
        if self.keymap_from.0 != self.view.nav.style || self.keymap_from.1 != keys {
            self.keymap = crate::core::keys::Keymap::new(self.view.nav.style, &keys);
            self.keymap_from = (self.view.nav.style, keys);
        }
        // The viewport's own keys (Tab and its kin), for `View::take_keys`.
        let mac = commands::mac(ctx);
        self.view.keys = self
            .keymap
            .all()
            .filter(|(id, _)| {
                crate::core::command::get(id)
                    .is_some_and(|c| c.scope == crate::core::command::Scope::Viewport)
            })
            .flat_map(|(id, chords)| chords.iter().map(move |c| (c.shortcut(mac), id)))
            .collect();
        // The Markup bar's, taken while it is open.
        self.view.markup_keys = self
            .keymap
            .all()
            .filter(|(id, _)| {
                crate::core::command::get(id)
                    .is_some_and(|c| c.scope == crate::core::command::Scope::Markup)
            })
            .flat_map(|(id, chords)| chords.iter().map(move |c| (c.shortcut(mac), id)))
            .collect();
        let on = |key| {
            self.ws
                .session
                .settings
                .get(key)
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true)
        };
        self.view.edges = on("display.edges");
        self.view.sketches = on("display.sketches");
        self.view.datums = on("display.datums");
        self.view.threads = on("display.threads");
        self.view.annotations = on("display.annotations");
        self.view.assumptions = on("display.assumptions");
        self.view.cube = on("display.nav_cube");
        self.view.triad = on("display.triad");
        self.view.origin = self
            .ws
            .session
            .settings
            .get("display.origin")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
    }
}

impl App {
    /// Brings the window back onto its monitor when a change of size left
    /// it past it ([`crate::ui::platform::keep_on_screen`]).
    fn keep_on_screen(&mut self, ctx: &egui::Context) {
        let info = ctx.input(|i| i.viewport().clone());
        let (Some(inner), Some(outer), Some(monitor)) =
            (info.inner_rect, info.outer_rect, info.monitor_size)
        else {
            return;
        };
        let full = info.maximized == Some(true) || info.fullscreen == Some(true);
        let now = (inner.size(), info.native_pixels_per_point.unwrap_or(1.0));
        // The first frame has nothing to compare with.
        let resized = self.size.replace(now).is_some_and(|(size, scale)| {
            (size - now.0).length() >= 0.5 || (scale - now.1).abs() > 1e-3
        });
        if full || !resized {
            return;
        }
        // The work area is in pixels; the window's rects are in points.
        let area = crate::ui::platform::work_area().map(|r| r * (1.0 / now.1));
        if let Some((size, pos)) =
            crate::ui::platform::keep_on_screen(resized, inner, outer, monitor, area)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pos));
        }
    }

    /// Saves the window's size once it settles, through the open project's
    /// `config.set` (the start window has no daemon to ask).
    fn keep_geometry(&mut self, ctx: &egui::Context) {
        let Screen::Opened(o) = &mut self.screen else {
            return;
        };
        // The viewport rect is the window's inner size in points at the
        // zoom (`ui.scale`); the window opens at zoom 1.
        let (r, maximized) = ctx.input(|i| (i.viewport_rect(), i.viewport().maximized));
        let size = geometry::window_points([r.width(), r.height()], ctx.zoom_factor());
        if let Some(g) = self
            .geometry
            .observe(size, maximized.unwrap_or(false), Instant::now())
        {
            o.ws.set_config(
                "app.window",
                g.into_value(&ryucad::config::user("app.window")),
            );
        }
        if self.geometry.pending() {
            ctx.request_repaint_after(geometry::SETTLE);
        }
    }
}

impl eframe::App for App {
    /// The tiles as they were left.
    fn on_exit(&mut self) {
        crate::ui::platform::trace("the window is closing");
        crate::ui::exits::closing();
        if let Screen::Opened(o) = &mut self.screen {
            o.save_layout_before_closing();
            o.save_tree_before_closing();
            o.thumbnail_before_closing();
        }
    }

    /// On macOS, Ctrl+click is a right-click; Tab over the viewport is the
    /// view's, not egui's focus key.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if cfg!(target_os = "macos") {
            crate::ui::platform::ctrl_click_as_secondary(&mut raw.events, &mut self.ctrl_click);
        }
        // While it waits to close, the keys are its message's.
        if self.closing.waiting() {
            return;
        }
        if let Screen::Opened(o) = &mut self.screen {
            // A tile F6 reached owns Tab, wherever the pointer is.
            o.enter_tile(ctx, &mut raw.events);
            o.view.take_keys(ctx, &mut raw.events);
        }
    }

    /// Runs for a hidden window too, which `ui` doesn't.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.closing.logic(ctx, self.writes(), Instant::now()) {
            self.leaving = None;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        crate::ui::platform::note_frame();
        // A new window to the front: on Windows it otherwise stays behind
        // whatever was in front when it was started.
        if !std::mem::replace(&mut self.shown, true) {
            crate::ui::platform::note_display(frame);
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        self.keep_on_screen(ui.ctx());
        let gpu = frame.wgpu_render_state().cloned();
        self.closing.shield(ui.ctx());
        self.frame(ui, gpu.as_ref());
        self.leave_when_saved(ui.ctx());
        for url in ryu_app::links::clicked(ui.ctx()) {
            (self.opener)(&url);
        }
        // What the window showed, for the trace's heartbeat (#799).
        let (listed, loaded, meshes, asked) = match &self.screen {
            Screen::Opened(o) => {
                let m = &o.ws.model;
                (m.listed.len(), m.parts.len(), m.meshes.len(), m.asked.len())
            }
            _ => (0, 0, 0, 0),
        };
        crate::ui::exits::frame_ends(listed, loaded, meshes, asked);
        self.keep_geometry(ui.ctx());
        if let Some(why) = self.pick.take() {
            let dir = match &mut self.choose_folder {
                Some(choose) => choose(why),
                None => start::pick_folder(frame, why),
            };
            if let Some(dir) = dir {
                self.picked(why, &dir);
            }
            // What the folder changed is drawn now, not at the next event:
            // a click must find the buttons where it sees them.
            ui.ctx().request_repaint();
        }
        if let Screen::Opened(o) = &mut self.screen
            && let Some(how) = o.browse.take()
        {
            use crate::ui::step::Browse;
            if let Some(path) = crate::ui::step::ask_os(frame, how, &o.ws) {
                let path = path.display().to_string();
                match how {
                    Browse::Open => {
                        if let Some(i) = &mut o.ws.exchange.import {
                            i.path = path;
                        }
                        o.ws.plan_import();
                    }
                    Browse::Save => {
                        if let Some(e) = &mut o.ws.exchange.export {
                            e.path = path;
                        }
                    }
                    Browse::SaveCsv => {
                        if let Some(e) = &mut o.ws.pdm.bom_export {
                            e.path = path;
                        }
                    }
                }
            }
            ui.ctx().request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// #1026: GNOME's Large Text, as gsettings prints it.
    #[test]
    fn the_desktops_text_scale_is_read() {
        assert_eq!(parse_text_scale("1.5\n"), Some(1.5));
        assert_eq!(parse_text_scale("1.0"), Some(1.0));
        assert_eq!(parse_text_scale("No such key"), None);
        assert_eq!(parse_text_scale("-1"), None);
    }

    #[test]
    fn windows_are_numbered_per_user() {
        let list = json!([
            {"kind": "human", "name": "dana (window 1)"},
            {"kind": "agent", "name": "dana (window 2)"},
            {"kind": "human", "name": "kai (window 2)"},
        ]);
        assert_eq!(window_name("dana", &list), "dana (window 2)");
        assert_eq!(window_name("kai", &list), "kai (window 1)");
        assert_eq!(window_name("dana", &json!([])), "dana (window 1)");
    }
}
