//! The ryuplm window (design 938): the tiles, the menu bar from the
//! command table, the palette (`@` goes to an item), the People strip,
//! the status line and toasts, over a [`Window`].

use crate::core::command::COMMANDS;
use crate::core::keys::{Keymap, consume};
use crate::core::link::{Daemon, find_root};
use crate::core::prefs;
use crate::core::window::Window;
use crate::ui::tiles::{Behavior, Local, SPEC, code_word};
use eframe::egui;
use ryu_app::command::{Category, Kind, menu};
use ryu_app::people::Line;
use ryu_app::shell::{self, Pane};
use ryu_app::style::{self, Contrast, Look};
use ryu_doc::error::Error;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

pub enum Screen {
    Opened(Box<Window>),
    /// The catalogue couldn't be opened: why.
    Failed(Error),
}

pub struct App {
    pub screen: Screen,
    pub tree: egui_tiles::Tree<Pane>,
    pub local: Local,
    keymap: Keymap,
    look: (Look, Contrast),
    palette: Option<String>,
    recent: Vec<&'static str>,
    titled: Option<String>,
    /// Whether About ryuplm is open (ryueda 19.B).
    pub about: bool,
    /// Opens a link clicked (#1967); the window tests record it.
    pub opener: Box<dyn FnMut(&str)>,
    /// Holds the window's close while a write is unanswered (#2628).
    closing: ryu_app::closing::Closing,
}

/// The tile a `view.tile_<id>` toggle opens and closes.
pub fn tile_of(command: &str) -> Option<&'static str> {
    let id = command.strip_prefix("view.tile_")?;
    crate::core::tiles::TILES
        .iter()
        .map(|(t, _)| *t)
        .find(|t| *t == id)
}

impl App {
    /// The window on the catalogue in or above `dir`, as the person at
    /// the keyboard ([`whoami`]).
    pub fn open(ctx: &egui::Context, dir: &Path, daemon: &Daemon) -> App {
        App::open_as(ctx, dir, daemon, &whoami())
    }

    /// [`App::open`] as the human `name`: the snapshots pin it, so no
    /// login name is drawn into them.
    pub fn open_as(ctx: &egui::Context, dir: &Path, daemon: &Daemon, name: &str) -> App {
        ryu_app::fonts::install(ctx);
        let look = (prefs::look(), prefs::contrast());
        style::apply(ctx, look.0, look.1);
        ctx.set_theme(match prefs::theme() {
            Some(true) => egui::ThemePreference::Dark,
            Some(false) => egui::ThemePreference::Light,
            None => egui::ThemePreference::System,
        });
        let c = ctx.clone();
        let wake = Arc::new(move || c.request_repaint());
        let screen = match find_root(dir).and_then(|root| Window::open(&root, daemon, name, wake)) {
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
            recent: Vec::new(),
            titled: None,
            about: false,
            opener: ryu_app::links::opener("ryuplm-app", "RYUPLM_BROWSER"),
            closing: Default::default(),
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
        if let Some(t) = tile_of(id) {
            if shell::is_open(&self.tree, t) {
                shell::close(&SPEC, &mut self.tree, t);
            } else {
                shell::open(&SPEC, &mut self.tree, t);
            }
            return;
        }
        match id {
            "view.find" => {
                shell::open(&SPEC, &mut self.tree, "items");
                self.local.focus_search = true;
                return;
            }
            "view.go_to" => {
                self.palette = Some("@".into());
                return;
            }
            "tools.palette" => {
                self.palette = Some(String::new());
                return;
            }
            "view.show_in_bom" => shell::open(&SPEC, &mut self.tree, "bom"),
            "view.where_used" => shell::open(&SPEC, &mut self.tree, "where_used"),
            "tools.check" => shell::open(&SPEC, &mut self.tree, "findings"),
            "help.about" => {
                self.about = true;
                return;
            }
            _ => {}
        }
        let Some(w) = self.opened_mut() else { return };
        match id {
            "view.follow_shows" => {
                w.follow_shows = !w.follow_shows;
                let _ = prefs::set("ui.follow_shows", w.follow_shows.into());
            }
            "view.flash_changes" => {
                w.flash_on = !w.flash_on;
                w.flash.clear();
                let _ = prefs::set("ui.flash_changes", w.flash_on.into());
            }
            "view.show_in_bom" | "view.where_used" => {
                let item = w
                    .selection
                    .last()
                    .and_then(|r| r.strip_prefix("item/"))
                    .map(|r| r.split('/').next().unwrap_or(r).to_owned());
                if item.is_some() {
                    w.open_item(item);
                }
            }
            "edit.copy_ref" => {
                if let Some(r) = w.selection.last() {
                    ctx.copy_text(r.clone());
                }
            }
            "edit.copy_number" => {
                if let Some(c) = &w.card.value {
                    ctx.copy_text(c.number.clone());
                }
            }
            "edit.clear_selection" => w.pick(None, false),
            "edit.undo" => w.undo(),
            "edit.redo" => w.redo(),
            "tools.check" => w.run_check(),
            _ => {}
        }
    }

    fn checked(&self, id: &str) -> Option<bool> {
        if let Some(t) = tile_of(id) {
            return Some(shell::is_open(&self.tree, t));
        }
        let w = self.opened()?;
        Some(match id {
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
            self.run(ctx, id);
        }
    }

    fn menus(&mut self, ui: &mut egui::Ui) {
        let mut chosen = None;
        let (look, open) = (self.look, self.open_name());
        ryu_app::band::show(ui, look, "ryuplm", &open, |ui| {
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
                            .map(|k| k.label(cfg!(target_os = "macos")))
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
        let mut chosen: Option<std::result::Result<&'static str, String>> = None;
        egui::Window::new("Command palette")
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let r = ui.add(
                    egui::TextEdit::singleline(&mut q)
                        .hint_text("A command, or @ an item's number or name"),
                );
                r.request_focus();
                if let Some(at) = q.strip_prefix('@') {
                    if let Some(w) = self.opened_mut() {
                        w.search_places(at.trim());
                        for p in w.places.clone() {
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
            match w.rows.total {
                Some(n) => ui.label(crate::core::rows::items_text(n)),
                None => ui.label("Reading the catalogue…"),
            };
            if let Some(c) = &w.card.value {
                ui.weak(format!("{} open", c.number));
            }
            if w.lost {
                ui.colored_label(ui.visuals().warn_fg_color, ryu_app::toast::LOST);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let version = ryuplm::proto::VersionInfo::current().ryuplm;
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
                                // (#2162).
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
            _ => {}
        }
    }

    /// What is open, as the band says it and the title begins: the
    /// folder's name; empty when nothing is.
    pub fn open_name(&self) -> String {
        match &self.screen {
            Screen::Opened(w) => w.root.file_name().map_or_else(
                || w.root.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            Screen::Failed(_) => String::new(),
        }
    }

    /// The window's title: what is open, and the app.
    pub fn title(&self) -> String {
        match self.open_name() {
            n if n.is_empty() => "ryuplm".to_owned(),
            n => format!("{n} — ryuplm"),
        }
    }

    /// One frame: what eframe's `ui` and the tests' harness call.
    pub fn frame(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        if let Some(w) = self.opened_mut() {
            w.pump();
            if let Some(after) = w.tick(now) {
                ctx.request_repaint_after(after);
            }
        }
        let tab = self
            .opened_mut()
            .and_then(|w| w.open_tab.take())
            .or_else(|| self.local.open_tab.take().map(str::to_owned));
        if let Some(t) = tab {
            shell::open(&SPEC, &mut self.tree, &t);
        }
        // An ECO was opened: its tile comes forward, beside Item.
        if self
            .opened_mut()
            .is_some_and(|w| std::mem::take(&mut w.eco_front))
        {
            shell::open(&SPEC, &mut self.tree, "eco");
        }
        let title = self.title();
        if self.titled.as_ref() != Some(&title) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.titled = Some(title);
        }
        self.keys(&ctx);
        self.menus(ui);
        egui::Panel::top("people").show(ui, |ui| self.people(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        egui::CentralPanel::default().show(ui, |ui| match &mut self.screen {
            Screen::Failed(e) => {
                ui.heading("ryuplm can't open this catalogue");
                ui.label(format!("{} ({})", e.message, code_word(e.code)));
            }
            Screen::Opened(w) => {
                let mut copy = None;
                let mut b = Behavior {
                    w,
                    look: self.look,
                    local: &mut self.local,
                    now,
                    copy: &mut copy,
                };
                self.tree.ui(&mut b, ui);
                w.drawn();
                if let Some(r) = copy {
                    ctx.copy_text(r);
                }
            }
        });
        self.palette(&ctx);
        self.toasts(&ctx);
        self.about_window(&ctx);
    }

    /// About ryuplm (ryueda 19.B, #1578): `ryu_app::about`'s window.
    fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about {
            return;
        }
        let app = ryuplm::proto::VersionInfo::current();
        let (daemon, root) = match self.opened() {
            Some(w) => (w.daemon_version().clone(), w.root.clone()),
            None => (app.clone(), std::path::PathBuf::from("none")),
        };
        let lines = crate::core::help::about_lines(&app, &daemon, &root);
        let links = crate::core::help::links(&app.ryuplm);
        ryu_app::about::show(
            ctx,
            &mut self.about,
            ctx.content_rect().center_top() + egui::vec2(0.0, 48.0),
            &ryu_app::about::About {
                title: "About ryuplm",
                blurb: "Product lifecycle management beside PDM, for agents to drive and people to watch and judge.",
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

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.closing.shield(ui.ctx());
        self.frame(ui);
        let writes = self.opened().map(|w| w.writes());
        self.closing.window(ui.ctx(), writes, Instant::now());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tile_toggle_names_a_tile() {
        for c in COMMANDS.iter().filter(|c| c.id.starts_with("view.tile_")) {
            assert!(
                tile_of(c.id).is_some_and(|t| SPEC.title(t).is_some()),
                "{}",
                c.id
            );
        }
        assert_eq!(tile_of("view.tile_where_used"), Some("where_used"));
        assert_eq!(tile_of("view.find"), None);
    }
}
