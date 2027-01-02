//! The ryueda window (design 519): the tiles round the canvas, the menu
//! bar from the command table, the palette, the People strip, the status
//! line and toasts, over a [`Window`].

use crate::core::command::{COMMANDS, places};
use crate::core::comments::Type;
use crate::core::keys::{Keymap, consume};
use crate::core::link::Daemon;
use crate::core::prefs;
use crate::core::window::Window;
use crate::ui::tiles::{Behavior, Local, SPEC};
use eframe::egui;
use ryu_app::command::{Category, Kind, menu};
use ryu_app::people::Line;
use ryu_app::shell::{self, Pane};
use ryu_app::style::{self, Contrast, Look};
use ryu_doc::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// The part of its split a Rules or Stackup tile's group is given when
/// opened (ryueda 19.D): 480 points of a 1200-point window.
const WIDE_TILE: f32 = 0.4;

pub enum Screen {
    Opened(Box<Window>),
    /// The project couldn't be opened: why.
    Failed(Error),
}

pub struct App {
    pub screen: Screen,
    tree: egui_tiles::Tree<Pane>,
    local: Local,
    keymap: Keymap,
    look: (Look, Contrast),
    palette: Option<String>,
    /// The Compare with… dialog's revision, while it is open.
    compare_with: Option<String>,
    /// Whether the window had the focus at the last frame.
    focused: bool,
    recent: Vec<&'static str>,
    /// What opens a link the frame asked for: the browser, or a test's
    /// record of it (#1967).
    pub opener: Box<dyn FnMut(&str)>,
    /// Holds the window's close while a write is unanswered (#2628).
    closing: ryu_app::closing::Closing,
    /// Whether a merge was in progress at the last frame (`None` before
    /// the first).
    merging: Option<bool>,
    /// The title last set.
    titled: Option<String>,
    /// Which of the Help menu's windows are open: About, the keyboard
    /// shortcuts, and Driving ryueda from an agent (ryueda 19.B).
    pub help: Help,
    /// The adapter the window draws with (`name (backend)`), for About;
    /// empty without one.
    adapter: String,
}

/// The Help menu's windows, open or not.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Help {
    pub about: bool,
    pub shortcuts: bool,
    pub agents: bool,
}

impl App {
    /// The window on the project in or above `dir`.
    pub fn open(ctx: &egui::Context, dir: &Path, daemon: &Daemon) -> App {
        ryu_app::fonts::install(ctx);
        let look = (prefs::look(), prefs::contrast());
        style::apply(ctx, look.0, look.1);
        ctx.set_theme(match prefs::theme() {
            Some(true) => egui::ThemePreference::Dark,
            Some(false) => egui::ThemePreference::Light,
            None => egui::ThemePreference::System,
        });
        let dark = ctx.global_style().visuals.dark_mode;
        let c = ctx.clone();
        let wake = Arc::new(move || c.request_repaint());
        let screen = match ryueda::project::find_root(dir)
            .and_then(|root| Window::open(&root, daemon, &whoami(), wake, dark))
        {
            Ok(w) => Screen::Opened(Box::new(w)),
            Err(e) => Screen::Failed(e),
        };
        let read = SPEC.read(&prefs::get("ui.layout"));
        App {
            screen,
            tree: shell::tree(&SPEC, &read.root),
            local: Local::default(),
            keymap: Keymap::new((), &prefs::get("ui.keys")),
            look,
            palette: None,
            compare_with: None,
            focused: true,
            recent: Vec::new(),
            opener: ryu_app::links::opener("ryueda-app", ryueda::browse::BROWSER),
            closing: Default::default(),
            // Unknown until the first frame, which opens the Conflicts tile
            // or closes one a saved layout kept.
            merging: None,
            titled: None,
            help: Help::default(),
            adapter: String::new(),
        }
    }

    pub fn opened(&self) -> Option<&Window> {
        match &self.screen {
            Screen::Opened(w) => Some(w),
            Screen::Failed(_) => None,
        }
    }

    pub fn opened_mut(&mut self) -> Option<&mut Window> {
        match &mut self.screen {
            Screen::Opened(w) => Some(w),
            Screen::Failed(_) => None,
        }
    }

    fn run(&mut self, ctx: &egui::Context, id: &'static str) {
        ryu_app::palette::ran(&mut self.recent, id);
        match id {
            "help.about" => self.help.about = true,
            "help.shortcuts" => self.help.shortcuts = true,
            "help.agents" => self.help.agents = true,
            _ => {}
        }
        let Some(w) = self.opened_mut() else { return };
        match id {
            "view.fit" => w.camera = None,
            "view.next_sheet" => w.step_sheet(1),
            "view.prev_sheet" => w.step_sheet(-1),
            "view.go_to" => self.palette = Some("@".into()),
            "view.layer_frames" => w.layers[0] = !w.layers[0],
            "view.layer_notes" => w.layers[1] = !w.layers[1],
            "view.layer_intent" => w.layers[2] = !w.layers[2],
            "view.layer_pin_numbers" => w.layers[3] = !w.layers[3],
            "view.follow_shows" => {
                w.follow_shows = !w.follow_shows;
                let _ = prefs::set("ui.follow_shows", w.follow_shows.into());
            }
            "view.flash_changes" => {
                w.flash_on = !w.flash_on;
                w.flash.clear();
                let _ = prefs::set("ui.flash_changes", w.flash_on.into());
            }
            "edit.copy_ref" => {
                if let Some(r) = w.selection.last().or(w.described.as_ref()) {
                    ctx.copy_text(r.clone());
                }
            }
            // Esc under a drag puts the parts back, and only that.
            "edit.clear_selection" if w.dragging() => w.cancel_drag(),
            "edit.clear_selection" => w.pick(None, false),
            "edit.undo" => w.undo(),
            "edit.redo" => w.redo(),
            "tools.palette" => self.palette = Some(String::new()),
            "tools.check" => w.run_check(),
            "view.compare_head" => w.set_compare(Some("HEAD".into())),
            "view.compare_with" => self.compare_with = Some(String::new()),
            "view.compare_stop" => w.set_compare(None),
            "view.blink" => w.flip_key(),
            "view.flip_board" => w.flip_board(),
            "view.single_layer" => w.single_layer(),
            "view.next_layer" => w.step_layer(1),
            "view.previous_layer" => w.step_layer(-1),
            "comment.on_selection" => w.comment_on_selection(Type::Comment),
            "comment.request" => w.comment_on_selection(Type::Request),
            "comment.assume" => w.comment_on_selection(Type::Assumption),
            "comment.area" => w.comment_on_area(),
            "edit.find" => w.find.open(),
            "edit.delete" => w.act_delete(),
            "edit.set_width" => w.asking = Some(crate::core::act::Asking::Width("0.25mm".into())),
            "edit.set_class" => w.asking = Some(crate::core::act::Asking::Class(String::new())),
            "view.comments" => w.open_comments(),
            "view.rules" => w.open_rules(),
            "view.stackup" => w.open_stackup(),
            "view.documents" => w.open_documents(),
            "view.library" => w.open_library(),
            "view.board3d" => w.open_3d(),
            _ => {}
        }
    }

    fn checked(&self, id: &str) -> Option<bool> {
        let w = self.opened()?;
        Some(match id {
            "view.layer_frames" => w.layers[0],
            "view.layer_notes" => w.layers[1],
            "view.layer_intent" => w.layers[2],
            "view.layer_pin_numbers" => w.layers[3],
            "view.follow_shows" => w.follow_shows,
            "view.flash_changes" => w.flash_on,
            _ => return None,
        })
    }

    fn keys(&mut self, ctx: &egui::Context) {
        let mac = cfg!(target_os = "macos");
        let typing = ctx.text_edit_focused();
        let mut fired = Vec::new();
        for c in COMMANDS {
            if typing && !c.in_text {
                continue;
            }
            for chord in self.keymap.chords(c.id) {
                if ctx.input_mut(|i| consume(i, &chord.shortcut(mac))) {
                    fired.push(c.id);
                }
            }
        }
        for id in fired {
            // Escape closes an open box first, the selection kept.
            if id == "edit.clear_selection" && self.close_box() {
                continue;
            }
            self.run(ctx, id);
        }
    }

    /// Closes the box in front: the palette, Compare with or Find.
    /// Whether one was open.
    fn close_box(&mut self) -> bool {
        if self.palette.take().is_some() || self.compare_with.take().is_some() {
            return true;
        }
        match self.opened_mut() {
            Some(w) if w.find.is_open() => {
                w.find.close();
                true
            }
            _ => false,
        }
    }

    fn menus(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let (look, open) = (self.look, self.open_name());
        ryu_app::band::show(ui, look, "ryueda", &open, |ui| {
            for cat in Category::ALL {
                let items: Vec<_> = menu(COMMANDS, cat).collect();
                if items.is_empty() {
                    continue;
                }
                ui.menu_button(cat.title(), |ui| {
                    for c in items {
                        if c.id == "view.theme" {
                            ui.menu_button("Theme", |ui| {
                                for (label, pref) in
                                    [("System", "system"), ("Light", "light"), ("Dark", "dark")]
                                {
                                    if ui.button(label).clicked() {
                                        let _ = prefs::set("ui.theme", pref.into());
                                        ui.ctx().set_theme(match pref {
                                            "dark" => egui::ThemePreference::Dark,
                                            "light" => egui::ThemePreference::Light,
                                            _ => egui::ThemePreference::System,
                                        });
                                    }
                                }
                            });
                            continue;
                        }
                        let keys = self
                            .keymap
                            .chords(c.id)
                            .first()
                            .map(|k| k.text())
                            .unwrap_or_default();
                        let clicked = match (c.kind, self.checked(c.id)) {
                            (Kind::Toggle, Some(on)) => ui
                                .add(egui::Button::new(c.title).selected(on).shortcut_text(keys))
                                .clicked(),
                            _ => ui
                                .add(egui::Button::new(c.title).shortcut_text(keys))
                                .clicked(),
                        };
                        if clicked {
                            chosen = Some(c.id);
                        }
                    }
                });
            }
        });
        if let Some(id) = chosen {
            self.run(ui.ctx(), id);
        }
    }

    fn palette(&mut self, ctx: &egui::Context) {
        let Some(mut q) = self.palette.take() else {
            return;
        };
        let mut open = true;
        let mut chosen: Option<Result<&'static str, String>> = None;
        egui::Window::new("Command palette")
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut q)
                        .hint_text("A command, or @ a designator, net or block"),
                );
                r.request_focus();
                if let Some(at) = q.strip_prefix('@') {
                    if let Some(w) = self.opened() {
                        let design = w.shown.design.clone().unwrap_or_default();
                        let block = w.shown.block.clone().unwrap_or_default();
                        for p in places(&w.nav, &design, &block, at).into_iter().take(12) {
                            if ui.button(&p.title).clicked() {
                                chosen = Some(Err(p.reference));
                            }
                        }
                    }
                } else {
                    for c in ryu_app::palette::commands(COMMANDS, &q, &self.recent)
                        .into_iter()
                        .take(12)
                    {
                        if ui.button(c.title).clicked() {
                            chosen = Some(Ok(c.id));
                        }
                    }
                }
            });
        match chosen {
            Some(Ok(id)) => self.run(ctx, id),
            Some(Err(r)) => {
                if let Some(w) = self.opened_mut() {
                    w.go_to(&r);
                }
            }
            None if open && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) => {
                self.palette = Some(q)
            }
            None => {}
        }
    }

    /// Compare with…: a revision typed, checked by the daemon (a refusal
    /// toasts).
    fn compare_with(&mut self, ctx: &egui::Context) {
        let Some(mut rev) = self.compare_with.take() else {
            return;
        };
        let mut open = true;
        let mut go = false;
        egui::Window::new("Compare with")
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut rev)
                        .hint_text("A revision: HEAD, main, a commit"),
                );
                r.request_focus();
                go = ui.button("Compare").clicked()
                    || (r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
            });
        if go && !rev.trim().is_empty() {
            if let Some(w) = self.opened_mut() {
                w.set_compare(Some(rev.trim().to_owned()));
            }
        } else if open && !ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.compare_with = Some(rev);
        }
    }

    fn people(&mut self, ui: &mut egui::Ui) {
        let Some(w) = self.opened_mut() else { return };
        let me = w.me().to_owned();
        let lines: Vec<Line> = w
            .people
            .all
            .values()
            .map(|p| Line {
                id: p.id.clone(),
                name: p.name.clone(),
                agent: p.kind == ryu_session::live::Kind::Agent,
                you: p.id == me,
                mark: None,
                status: p.status.as_ref().map(|(t, _)| t.clone()),
                busy: None,
                followable: ryu_app::people::View::followable(&p.view),
            })
            .collect();
        if let Some(f) = ryu_app::people::strip(ui, &lines, w.following.as_deref()) {
            w.follow(f);
        }
    }

    fn status(&mut self, ui: &mut egui::Ui) {
        let look = self.look;
        let Some(w) = self.opened() else { return };
        ui.horizontal(|ui| {
            if let Some(sc) = &w.scene {
                ui.label(format!(
                    "{} · {} ({}/{})",
                    sc.block,
                    sc.name,
                    sc.sheets
                        .iter()
                        .position(|(s, _)| *s == sc.sheet)
                        .map_or(0, |i| i + 1),
                    sc.sheets.len()
                ));
                if let Some(layer) = &sc.layer {
                    ui.weak(format!("layer {layer}"));
                }
            }
            // The shown board's lint score (ryueda 16.H).
            if let Some(l) = w
                .board
                .as_ref()
                .and_then(|b| b.scene.as_ref())
                .and_then(|s| s.lint.as_ref())
            {
                let c = if l.score >= crate::core::board::Lint::GOOD {
                    ui.visuals().text_color()
                } else {
                    ui.visuals().warn_fg_color
                };
                let mut said =
                    "The board's lint score of 100: the Findings tile lists why".to_string();
                for what in &l.leaves_out {
                    said.push_str("\nNot counted here: ");
                    said.push_str(what);
                }
                ui.colored_label(c, format!("lint {}", l.score))
                    .on_hover_text(said);
            }
            if let Some(m) = w.merge.as_ref() {
                let c = if m.clean() {
                    ui.visuals().text_color()
                } else {
                    ui.visuals().warn_fg_color
                };
                ui.colored_label(c, m.summary());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // The daemon's own version (it showed the app's).
                let version = w.daemon_version().ryueda.clone();
                ryu_app::status::connection(ui, w.lost, &version);
                ryu_app::status::look(ui, look.0, look.1);
            });
        });
    }

    fn toasts(&mut self, ctx: &egui::Context) {
        use ryu_app::toast::Action;
        let Some(w) = self.opened_mut() else { return };
        let shown = w.toasts.shown().to_vec();
        let mut act: Option<Action> = None;
        egui::Area::new(egui::Id::unique("toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -36.0))
            .show(ctx, |ui| {
                for t in &shown {
                    egui::Frame::popup(ui.style()).show(ui, |ui| {
                        ui.horizontal(|ui| {
                            if let Some(who) = &t.who {
                                ui.strong(who);
                            }
                            ui.label(&t.text);
                            for a in &t.actions {
                                // Undo goes once what it names is undone
                                // (#2154).
                                if matches!(a, Action::Undo(e) if !w.can_undo_any(e)) {
                                    continue;
                                }
                                if ui.small_button(a.title()).clicked() {
                                    act = Some(a.clone());
                                    if matches!(a, Action::Undo(_)) {
                                        w.toasts.close(t.id);
                                    }
                                }
                            }
                            if ryu_app::icon::button(
                                ui,
                                ryu_app::icon::Icon::X,
                                12.0,
                                "Close",
                                "Close",
                                false,
                                Ok(()),
                            )
                            .clicked()
                            {
                                w.toasts.close(t.id);
                            }
                        });
                        if let Some(d) = &t.detail {
                            ui.weak(d);
                        }
                    });
                }
            });
        match act {
            Some(Action::Show(refs)) => {
                if let Some(r) = refs.first() {
                    w.go_to(r);
                }
            }
            Some(Action::Undo(entries)) => w.undo_entries(&entries),
            Some(Action::Annotation(id)) => w.show_comment(&id),
            _ => {}
        }
    }

    /// What is open, as the band says it and the title begins: the
    /// folder's name, and a merge in progress; empty when nothing is.
    pub fn open_name(&self) -> String {
        match &self.screen {
            Screen::Opened(w) => {
                let name = w.root.file_name().map_or_else(
                    || w.root.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                match w.merge.as_ref() {
                    Some(m) => format!("{name} ({} in progress)", m.step()),
                    None => name,
                }
            }
            Screen::Failed(_) => String::new(),
        }
    }

    /// The window's title: what is open, and the app.
    pub fn title(&self) -> String {
        match self.open_name() {
            n if n.is_empty() => "ryueda".to_owned(),
            n => format!("{n} — ryueda"),
        }
    }

    /// The Conflicts tile opens, as the first tab on the right, when a
    /// merge starts, and closes itself when it ends (ryucad's rule).
    fn follow_merge(&mut self) {
        let merging = self.opened().is_some_and(|w| w.merge.is_some());
        if merging && self.merging != Some(true) {
            shell::open_first(&SPEC, &mut self.tree, "conflicts");
        } else if !merging && self.merging != Some(false) {
            shell::close(&SPEC, &mut self.tree, "conflicts");
        }
        self.merging = Some(merging);
    }

    /// The Board tile opens when a board was opened (the navigator, a
    /// show), as `follow_merge` opens Conflicts.
    fn follow_board(&mut self) {
        if self.opened_mut().is_some_and(|w| w.take_open_sheet()) {
            shell::open(&SPEC, &mut self.tree, "canvas");
        }
        if self.opened_mut().is_some_and(|w| w.take_open_board()) {
            shell::open(&SPEC, &mut self.tree, "board");
        }
    }

    /// The Comments tile opens when a comment is begun or chosen (ryueda
    /// 19.A).
    fn follow_documents(&mut self) {
        if self.opened_mut().is_some_and(|w| w.take_open_documents()) {
            shell::open(&SPEC, &mut self.tree, "documents");
        }
    }

    /// The 3D tile opens beside the board when asked for (ryueda 19.F).
    fn follow_3d(&mut self) {
        if self.opened_mut().is_some_and(|w| w.take_open_3d()) {
            shell::open(&SPEC, &mut self.tree, "board3d");
        }
    }

    /// The Library tile opens beside the Navigator when asked for (ryueda
    /// 19.E).
    fn follow_library(&mut self) {
        if self.opened_mut().is_some_and(|w| w.take_open_library()) {
            shell::open(&SPEC, &mut self.tree, "library");
            shell::widen(&mut self.tree, "library", WIDE_TILE);
        }
    }

    fn follow_comments(&mut self) {
        if self.opened_mut().is_some_and(|w| w.take_open_comments()) {
            shell::open(&SPEC, &mut self.tree, "comments");
        }
    }

    /// The Rules and Stackup tiles open when asked for (ryueda 19.D),
    /// their group widened to [`WIDE_TILE`] of the window: beside the
    /// default layout's Properties they'd have about 220 points, and
    /// their pages sit right of a side column.
    fn follow_rules_and_stackup(&mut self) {
        for (id, asked) in [
            (
                "rules",
                self.opened_mut().is_some_and(|w| w.take_open_rules()),
            ),
            (
                "lint_rules",
                self.opened_mut().is_some_and(|w| w.take_open_lint_rules()),
            ),
            (
                "stackup",
                self.opened_mut().is_some_and(|w| w.take_open_stackup()),
            ),
        ] {
            if asked {
                shell::open(&SPEC, &mut self.tree, id);
                shell::widen(&mut self.tree, id, WIDE_TILE);
            }
        }
    }

    /// One frame: what eframe's `ui` and the tests' harness call. `gpu`
    /// is the window's wgpu state, which the Board tile draws with
    /// (`None` with none: `--smoke`).
    pub fn frame(&mut self, ui: &mut egui::Ui, gpu: Option<&eframe::egui_wgpu::RenderState>) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        let dark = ctx.global_style().visuals.dark_mode;
        // Focus regained: a compare's revision may have moved meanwhile.
        let focused = ctx.input(|i| i.focused);
        let regained = focused && !self.focused;
        self.focused = focused;
        // The Board tile is the centre's active tab when it shows and the
        // Sheet doesn't: the view sent is then the board's.
        let active = self.tree.active_tiles();
        let shows = |id| shell::find(&self.tree, id).is_some_and(|t| active.contains(&t));
        let board_active = shows("board") && !shows("canvas");
        let tiles: Vec<_> = ["rules", "stackup", "library"]
            .into_iter()
            .filter(|id| shows(id))
            .collect();
        if let Some(w) = self.opened_mut() {
            w.board_active(board_active);
            if regained {
                w.focused();
            }
            w.pump();
            for id in tiles {
                w.tile_shown(id);
            }
            w.set_dark(dark);
            if let Some(after) = w.tick(now) {
                ctx.request_repaint_after(after);
            }
        }
        self.follow_merge();
        self.follow_board();
        self.follow_comments();
        self.follow_rules_and_stackup();
        self.follow_3d();
        self.follow_documents();
        self.follow_library();
        let title = self.title();
        if self.titled.as_ref() != Some(&title) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.titled = Some(title);
        }
        self.keys(&ctx);
        self.menus(ui);
        egui::Panel::top("people").show(ui, |ui| self.people(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        let mut central: Option<egui::Rect> = None;
        egui::CentralPanel::default().show(ui, |ui| match &mut self.screen {
            Screen::Failed(e) => {
                ui.heading("ryueda can't open this project");
                ui.label(format!(
                    "{} ({})",
                    e.message,
                    crate::ui::canvas::code_word(e.code)
                ));
            }
            Screen::Opened(w) => {
                central = Some(ui.max_rect());
                let mut copy = None;
                let mut b = Behavior {
                    w,
                    look: self.look,
                    local: &mut self.local,
                    now,
                    copy: &mut copy,
                    gpu,
                };
                self.tree.ui(&mut b, ui);
                b.local.lint_rules.settle(b.w);
                if let Some(r) = copy {
                    ctx.copy_text(r);
                }
            }
        });
        if let (Screen::Opened(w), Some(c)) = (&mut self.screen, central) {
            crate::ui::find::show(&ctx, w, c);
            crate::ui::act::show(&ctx, w);
        }
        self.palette(&ctx);
        self.compare_with(&ctx);
        self.toasts(&ctx);
        if let Some(g) = gpu
            && self.adapter.is_empty()
        {
            let i = g.adapter.get_info();
            self.adapter = format!("{} ({:?})", i.name, i.backend);
        }
        self.help_windows(&ctx);
    }

    /// The Help menu's windows (ryueda 19.B, #1578).
    fn help_windows(&mut self, ctx: &egui::Context) {
        use crate::core::help;
        let at = ctx.content_rect().center_top() + egui::vec2(0.0, 48.0);
        let app = ryueda::proto::VersionInfo::current();
        if self.help.about {
            let (daemon, root) = match self.opened() {
                Some(w) => (w.daemon_version().clone(), w.root.clone()),
                None => (app.clone(), std::path::PathBuf::from("none")),
            };
            let lines = help::about_lines(&app, &daemon, &root, &self.adapter);
            let links = help::links(&app.ryueda);
            ryu_app::about::show(
                ctx,
                &mut self.help.about,
                at,
                &ryu_app::about::About {
                    title: "About ryueda",
                    blurb: "Electronics CAD for agents to drive, and people to watch, point at and judge.",
                    lines: &lines,
                    links: &links,
                    note: Some(
                        "Its text faces, Inter and JetBrains Mono, are under the SIL Open Font \
                         License 1.1, and its icons, Phosphor, under MIT: their texts are in the \
                         release archive's licenses folder.",
                    ),
                },
            );
        }
        if self.help.shortcuts {
            let rows = help::shortcuts(&self.keymap);
            egui::Window::new("Keyboard shortcuts")
                .open(&mut self.help.shortcuts)
                .collapsible(false)
                .pivot(egui::Align2::CENTER_TOP)
                .default_pos(at)
                .show(ctx, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(480.0)
                        .show(ui, |ui| {
                            egui::Grid::new("shortcuts").num_columns(3).show(ui, |ui| {
                                for (menu, title, keys) in &rows {
                                    ui.weak(menu);
                                    ui.label(title);
                                    ui.monospace(keys);
                                    ui.end_row();
                                }
                            });
                        });
                    ui.weak("Change them in the preferences file's ui.keys.");
                });
        }
        if self.help.agents {
            let root = self
                .opened()
                .map_or_else(|| std::path::PathBuf::from("."), |w| w.root.clone());
            let lines = help::agent_lines(&root);
            egui::Window::new("Driving ryueda from an agent")
                .open(&mut self.help.agents)
                .collapsible(false)
                .resizable(false)
                .pivot(egui::Align2::CENTER_TOP)
                .default_pos(at)
                .show(ctx, |ui| {
                    ui.label(help::AGENTS);
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.monospace(&lines);
                    });
                    if ui.button("Copy").clicked() {
                        ui.ctx().copy_text(lines.clone());
                    }
                    ui.weak("This window shows what agents do as they do it.");
                });
        }
    }

    /// Keeps the layout for the next window.
    pub fn save_prefs(&self) {
        if let Some(n) = shell::node(&self.tree) {
            let _ = prefs::set("ui.layout", n.to_value());
        }
    }
}

impl eframe::App for App {
    /// Runs for a hidden window too, which `ui` doesn't.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let writes = self.opened().map(|w| w.writes());
        self.closing.logic(ctx, writes, Instant::now());
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let gpu = frame.wgpu_render_state().cloned();
        self.closing.shield(ui.ctx());
        self.frame(ui, gpu.as_ref());
        let writes = self.opened().map(|w| w.writes());
        self.closing.window(ui.ctx(), writes, Instant::now());
        // Links open here, not in egui-winit: its `links` feature would
        // add a crate (#1967).
        for url in ryu_app::links::clicked(ui.ctx()) {
            (self.opener)(&url);
        }
    }

    fn on_exit(&mut self) {
        self.save_prefs();
    }
}

/// The person at the keyboard, by their login name.
pub fn whoami() -> String {
    ["USER", "USERNAME", "LOGNAME"]
        .iter()
        .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "person".to_owned())
}
