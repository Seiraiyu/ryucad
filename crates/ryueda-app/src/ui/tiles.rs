//! ryueda's tiles (design 519, The window) and what each draws.

use crate::core::window::Window;
use crate::ui::board_tile;
use crate::ui::canvas::{self, Kept};
use crate::ui::rows::Heights;
use eframe::egui;
use egui_tiles::TileId;
use ryu_app::layout::{Dir, Home, Node, Spec, tabs};
use ryu_app::shell::Pane;
use std::time::Instant;

const TILES: [(&str, &str); 17] = [
    ("navigator", "Navigator"),
    ("canvas", "Sheet"),
    ("board", "Board"),
    ("properties", "Properties"),
    ("findings", "Findings"),
    ("instructions", "Instructions"),
    ("activity", "Activity"),
    ("changes", "Changes"),
    ("history", "History"),
    ("conflicts", "Conflicts"),
    ("comments", "Comments"),
    ("rules", "Rules"),
    ("stackup", "Stackup"),
    ("documents", "Documents"),
    // Apart from a board's rules: the schematic lint's (ryueda 18.D).
    ("lint_rules", "Lint rules"),
    // The project's libraries, a tab beside the Navigator (ryueda 19.E).
    ("library", "Library"),
    // The board in 3D, its parts' models meshed by ryucad (ryueda 19.F).
    ("board3d", "3D"),
];

fn home(id: &str) -> Home {
    match id {
        "navigator" | "library" => Home::Left,
        "canvas" | "board" | "board3d" | "documents" => Home::Centre,
        "properties" | "conflicts" | "comments" | "rules" | "stackup" => Home::Right,
        _ => Home::Bottom,
    }
}

fn default() -> Node {
    Node::Split(
        Dir::Horizontal,
        vec![
            (tabs(&["navigator"]), 260.0),
            (
                Node::Split(
                    Dir::Vertical,
                    vec![
                        (tabs(&["canvas"]), 600.0),
                        (
                            tabs(&["findings", "instructions", "activity", "changes", "history"]),
                            200.0,
                        ),
                    ],
                ),
                1000.0,
            ),
            (tabs(&["properties"]), 280.0),
        ],
    )
}

pub const SPEC: Spec = Spec {
    tiles: &TILES,
    centre: "canvas",
    home,
    default,
    id: "ryueda tiles",
};

/// What the tiles need besides the window: the canvas's cut outlines,
/// the Board tile's drawing, and the lists' filters.
#[derive(Default)]
pub struct Local {
    pub kept: Kept,
    pub board: board_tile::Kept,
    pub board3d: crate::ui::view3d::Kept,
    pub library: crate::ui::library::Kept,
    pub findings: FindingRows,
    pub component_filter: String,
    pub net_filter: String,
    /// A layout area's pick in its group's Apply.
    pub areas: std::collections::BTreeMap<String, crate::core::merge::Pick>,
}

pub struct Behavior<'a> {
    pub w: &'a mut Window,
    pub local: &'a mut Local,
    pub now: Instant,
    /// A reference to copy, when Copy reference was chosen on a row.
    pub copy: &'a mut Option<String>,
    /// The window's wgpu state, which the Board tile draws with.
    pub gpu: Option<&'a eframe::egui_wgpu::RenderState>,
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn pane_ui(&mut self, ui: &mut egui::Ui, _: TileId, pane: &mut Pane) -> egui_tiles::UiResponse {
        egui::Frame::NONE
            .inner_margin(4.0)
            .show(ui, |ui| match *pane {
                "canvas" => canvas::show(ui, self.w, &mut self.local.kept, self.now),
                "board" => board_tile::show(ui, self.w, self.gpu, &mut self.local.board),
                "board3d" => crate::ui::view3d::show(ui, self.w, self.gpu, &mut self.local.board3d),
                "navigator" => navigator(ui, self.w, self.local),
                "properties" => properties(ui, self.w, self.copy),
                "findings" => findings(ui, self.w, &mut self.local.findings),
                "instructions" => instructions(ui, self.w),
                "activity" => activity(ui, self.w),
                "changes" => changes(ui, self.w),
                "history" => history(ui, self.w, self.copy),
                "conflicts" => conflicts(ui, self.w, self.local, self.copy),
                "comments" => crate::ui::comments::show(ui, self.w),
                "rules" => crate::ui::rules::show(ui, self.w),
                "stackup" => crate::ui::stackup::show(ui, self.w),
                "documents" => crate::ui::documents::show(ui, self.w),
                "lint_rules" => crate::ui::lintrules::show(ui, self.w, self.copy),
                "library" => crate::ui::library::show(
                    ui,
                    self.w,
                    self.gpu,
                    &mut self.local.library,
                    self.copy,
                ),
                _ => {}
            });
        egui_tiles::UiResponse::None
    }

    /// The selection filter's menu (ryueda 19.C) at the right of the tab
    /// bar over the sheet or the board, whichever tab is showing: there,
    /// it takes no room from the canvas.
    fn top_bar_right_ui(
        &mut self,
        tiles: &egui_tiles::Tiles<Pane>,
        ui: &mut egui::Ui,
        _: TileId,
        tabs: &egui_tiles::Tabs,
        _: &mut f32,
    ) {
        let canvas = match tabs.active.and_then(|t| tiles.get(t)) {
            Some(egui_tiles::Tile::Pane(p)) if *p == "canvas" => crate::core::filter::Canvas::Sheet,
            Some(egui_tiles::Tile::Pane(p)) if *p == "board" => crate::core::filter::Canvas::Board,
            _ => return,
        };
        crate::ui::filter::strip(ui, self.w, canvas);
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        SPEC.title(pane).unwrap_or(pane).into()
    }

    /// Every tile has its tab, as ryucad-app's: its name for screen
    /// readers and the window tests, and a handle to move it by.
    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }
}

fn tree_node(ui: &mut egui::Ui, w: &mut Window, n: &crate::core::nav::Node) {
    let id = ui.make_persistent_id(("nav", &n.block, &n.layer));
    egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, true)
        .show_header(ui, |ui| {
            let here =
                w.shown.block.as_deref() == Some(n.block.as_str()) && w.shown.layer == n.layer;
            let diff = w.scene.as_ref().and_then(|s| s.paper.diff);
            let label = match diff.filter(|_| w.nav.block_changed(&n.block)) {
                Some(d) => {
                    let mut job = egui::text::LayoutJob::default();
                    let style = ui.style().clone();
                    egui::RichText::new(&n.label).append_to(
                        &mut job,
                        &style,
                        egui::FontSelection::Default,
                        egui::Align::Center,
                    );
                    egui::RichText::new(" ●").color(d.changed).append_to(
                        &mut job,
                        &style,
                        egui::FontSelection::Default,
                        egui::Align::Center,
                    );
                    egui::WidgetText::from(job)
                }
                None => egui::WidgetText::from(n.label.as_str()),
            };
            if ui.selectable_label(here, label).clicked() {
                w.choose_sheet(n.block.clone(), None, n.layer.clone());
            }
            if let Some(k) = w
                .merge
                .as_ref()
                .and_then(|m| m.blocks().get(&n.block).copied())
            {
                ui.colored_label(ui.visuals().warn_fg_color, format!("● {k}"))
                    .on_hover_text(format!("{k} to settle"));
            }
        })
        .body(|ui| {
            let sheets = w.nav.sheets(&n.block).to_vec();
            let sel_net = w
                .selection
                .last()
                .cloned()
                .filter(|r| w.kind_of(r) == "net");
            let reach = sel_net
                .as_ref()
                .map(|r| w.nav.reach(&n.block, r))
                .unwrap_or_default();
            let marks = w
                .merge
                .as_ref()
                .map(|m| m.sheets(&n.block, &w.nav))
                .unwrap_or_default();
            for (sid, name) in sheets {
                let here = w.shown.block.as_deref() == Some(n.block.as_str())
                    && w.shown.sheet.as_deref() == Some(sid.as_str());
                let mark = if reach.contains(&sid) && !here {
                    format!("{name} ●")
                } else {
                    name.clone()
                };
                let changed = w.nav.changed(&n.block, &sid);
                let diff = w.scene.as_ref().and_then(|s| s.paper.diff);
                let text = match (changed, diff) {
                    (Some(_), Some(d)) => {
                        let mut job = egui::text::LayoutJob::default();
                        let style = ui.style().clone();
                        egui::RichText::new(&mark).append_to(
                            &mut job,
                            &style,
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                        egui::RichText::new(" ●").color(d.changed).append_to(
                            &mut job,
                            &style,
                            egui::FontSelection::Default,
                            egui::Align::Center,
                        );
                        egui::WidgetText::from(job)
                    }
                    _ => egui::WidgetText::from(mark),
                };
                let mut r = match marks.get(&sid) {
                    None => ui.selectable_label(here, text),
                    Some(k) => {
                        ui.horizontal(|ui| {
                            let r = ui.selectable_label(here, text);
                            ui.colored_label(ui.visuals().warn_fg_color, format!("● {k}"))
                                .on_hover_text(format!("{k} to settle on this sheet"));
                            r
                        })
                        .inner
                    }
                };
                if let Some(c) = changed {
                    r = r.on_hover_text(format!(
                        "{} added, {} changed, {} moved, {} removed",
                        c.added, c.changed, c.moved, c.removed
                    ));
                }
                if r.clicked() {
                    w.choose_sheet(n.block.clone(), Some(sid.clone()), n.layer.clone());
                }
                for r in w.nav.regions(&n.block, &sid).to_vec() {
                    let label = r
                        .rsplit_once("region:")
                        .map_or(r.as_str(), |(_, x)| x)
                        .to_owned();
                    if ui.small_button(format!("  {label}")).clicked() {
                        w.go_to(&r);
                    }
                }
            }
            let diff = w.scene.as_ref().and_then(|s| s.paper.diff);
            for (sid, name) in w.nav.removed(&n.block).to_vec() {
                let text = egui::RichText::new(&name).strikethrough();
                let text = match diff {
                    Some(d) => text.color(d.removed),
                    None => text,
                };
                if ui
                    .selectable_label(false, text)
                    .on_hover_text("Only the compared revision has this sheet: shown as it drew it")
                    .clicked()
                {
                    w.show_removed(n.block.clone(), sid.clone());
                }
            }
            if let Some(r) = &sel_net
                && reach.len() > 1
            {
                ui.weak(format!("{r} reaches {} sheets", reach.len()));
            }
            for c in &n.children {
                tree_node(ui, w, c);
            }
        });
}

fn navigator(ui: &mut egui::Ui, w: &mut Window, local: &mut Local) {
    let designs: Vec<String> = w.nav.design_ids().map(str::to_owned).collect();
    egui::ScrollArea::vertical()
        .id_salt("navigator")
        .show(ui, |ui| {
            for d in &designs {
                let tree = w.nav.tree(d);
                tree_node(ui, w, &tree);
                boards(ui, w, d);
            }
            // Boards of a design the list doesn't name (one that doesn't
            // read).
            let others: Vec<String> = w
                .nav
                .boards
                .iter()
                .map(|(_, _, d)| d.clone())
                .filter(|d| !designs.contains(d))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect();
            for d in &others {
                boards(ui, w, d);
            }
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut local.component_filter)
                    .id(egui::Id::unique("navigator components"))
                    .hint_text("Components"),
            )
            .on_hover_text("Find a component by designator, value or MPN");
            let design = w
                .shown
                .design
                .clone()
                .or_else(|| designs.first().cloned())
                .unwrap_or_default();
            if let Some(why) = w.nav.refused(&design) {
                ui.add(egui::Label::new(
                    egui::RichText::new(format!("The design doesn't flatten: {why}")).weak(),
                ));
            }
            let mut go = None;
            let components = w.nav.components(&design, &local.component_filter);
            rows(ui, "components", &components, |ui, row| {
                let text = format!("{}  {}  {}", row.refdes, row.value, row.mpn);
                let on = w.selection.contains(&row.reference);
                let r = ui.selectable_label(on, text);
                if r.clicked() {
                    go = Some(row.reference.clone());
                }
                r
            });
            ui.separator();
            ui.add(
                egui::TextEdit::singleline(&mut local.net_filter)
                    .id(egui::Id::unique("navigator nets"))
                    .hint_text("Nets"),
            );
            let block = w.shown.block.clone().unwrap_or_default();
            let nets = w.nav.nets(&block, &local.net_filter);
            rows(ui, "nets", &nets, |ui, row| {
                let on = w.selection.contains(&row.reference);
                let r = ui.selectable_label(on, &row.name);
                if r.clicked() {
                    go = Some(row.reference.clone());
                }
                r
            });
            if let Some(r) = go {
                w.go_to(&r);
            }
        });
}

/// One-line rows of a scroll area, laid out only where they show: the
/// others take the height the last laid-out row took (kept in the
/// context's memory; all are laid out until one has been), so the scroll
/// is as long as before. A design's thousands of components laid out
/// every frame cost the scale board's frame 6 ms (ryueda 14.A's bar).
fn rows<T>(
    ui: &mut egui::Ui,
    salt: &str,
    items: &[T],
    mut row: impl FnMut(&mut egui::Ui, &T) -> egui::Response,
) {
    let id = ui.make_persistent_id(("rows", salt));
    let known: Option<f32> = ui.data(|d| d.get_temp(id));
    let gap = ui.spacing().item_spacing.y;
    let skip = |ui: &mut egui::Ui, n: &mut usize, h: f32| {
        if *n > 0 {
            ui.allocate_space(egui::vec2(0.0, *n as f32 * (h + gap) - gap));
            *n = 0;
        }
    };
    let mut skipped = 0;
    let mut height = None;
    for it in items {
        if let Some(h) = known {
            let at = ui.cursor().min + egui::vec2(0.0, skipped as f32 * (h + gap));
            let rect = egui::Rect::from_min_size(at, egui::vec2(ui.available_width().max(1.0), h));
            if !ui.is_rect_visible(rect) {
                skipped += 1;
                continue;
            }
            skip(ui, &mut skipped, h);
        }
        height = Some(row(ui, it).rect.height());
    }
    if let Some(h) = known {
        skip(ui, &mut skipped, h);
    }
    if let Some(h) = height.filter(|h| known != Some(*h)) {
        ui.data_mut(|d| d.insert_temp(id, h));
    }
}

/// The boards of `design`, under it: a click shows one in the Board
/// tile.
fn boards(ui: &mut egui::Ui, w: &mut Window, design: &str) {
    let rows: Vec<(String, String)> = w
        .nav
        .boards_of(design)
        .map(|(id, name)| (id.to_owned(), name.to_owned()))
        .collect();
    for (id, name) in rows {
        let here = w.board.as_ref().is_some_and(|b| b.id == id);
        ui.indent(("board", &id), |ui| {
            ui.horizontal_wrapped(|ui| {
                if ui
                    .selectable_label(here, format!("Board: {name}"))
                    .clicked()
                {
                    w.show_board(&id);
                }
                if ui
                    .small_button("Documents")
                    .on_hover_text(format!("{name}'s fabrication and assembly documents"))
                    .clicked()
                {
                    w.show_documents(&id);
                }
            });
        });
    }
}

fn properties(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    let Some(p) = w.props.clone() else {
        ui.weak("Nothing selected. Click a part, pin, net or region.");
        return;
    };
    // The reference wraps, and its button sits under it, so neither is
    // cut off in a narrow tile.
    // A name people read heads it, its reference under it (#1218).
    match &p.title {
        Some(t) => {
            ui.add(egui::Label::new(egui::RichText::new(t).strong()).wrap());
            ui.add(
                egui::Label::new(egui::RichText::new(&p.reference).monospace().small().weak())
                    .wrap(),
            );
        }
        None => {
            ui.add(egui::Label::new(egui::RichText::new(&p.reference).monospace()).wrap());
        }
    }
    if ui.button("Copy reference").clicked() {
        *copy = Some(p.reference.clone());
    }
    egui::Grid::new("properties").striped(true).show(ui, |ui| {
        for (k, v) in &p.rows {
            ui.label(k);
            ui.label(v);
            ui.end_row();
        }
    });
    // A component's datasheets (ryueda 19.E): the maker's first, opened
    // in the browser.
    for (title, url) in &p.links {
        ui.hyperlink_to(title, url);
    }
    if !p.pins.is_empty() {
        ui.separator();
        for (pin, net) in &p.pins {
            ui.label(if net.is_empty() {
                pin.clone()
            } else {
                format!("{pin} → {net}")
            });
        }
    }
    // A harness's members (plan 18.C): selecting one lights every line
    // and connector carrying it, and its net.
    if !p.members.is_empty() {
        ui.separator();
        ui.strong("Members");
        let mut go = None;
        for (name, r) in &p.members {
            if ui.selectable_label(w.selection.contains(r), name).clicked() {
                go = Some(r.clone());
            }
        }
        if let Some(r) = go {
            w.pick(Some(r), false);
        }
    }
    if !p.naming.is_empty() {
        ui.separator();
        ui.strong("Instructions naming it");
        for t in &p.naming {
            ui.label(t);
        }
    }
    // Open assumptions and comments on it (ryueda 19.A).
    let assumed = w.comments.assumed(&p.reference);
    let commented = w.comments.on_reference(&p.reference);
    if !assumed.is_empty() || !commented.is_empty() {
        ui.separator();
        for (text, confirm, field) in &assumed {
            let what = field.as_deref().map_or(String::new(), |f| format!("{f}: "));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("? {what}{text} (unconfirmed)"))
                        .color(crate::ui::comments::AMBER),
                )
                .wrap(),
            )
            .on_hover_text(format!("Would be confirmed by: {confirm}"));
        }
        for (n, text) in &commented {
            ui.add(egui::Label::new(format!("#{n} {text}")).wrap());
        }
    }
    if let Some(c) = &w.changes {
        let lines = c.lines_of(&p.reference);
        if !lines.is_empty() {
            ui.separator();
            ui.strong(format!("Changes since {}", c.rev));
            for l in &lines {
                ui.label(l);
            }
        }
    }
}

fn changes(ui: &mut egui::Ui, w: &mut Window) {
    let Some(c) = w.changes.clone() else {
        ui.weak("Not comparing. An agent shows you its work with:");
        ui.horizontal(|ui| {
            ui.monospace("ryueda compare HEAD");
            if ui.small_button("Copy").clicked() {
                ui.ctx().copy_text("ryueda compare HEAD".into());
            }
        });
        return;
    };
    if !c.loaded() {
        ui.spinner();
    }
    egui::ScrollArea::vertical()
        .id_salt("changes")
        .show(ui, |ui| {
            // The blocks', then each board's (plan 14.B).
            let boards = c
                .boards
                .iter()
                .map(|(b, rows)| (format!("Board {b}"), rows));
            for (block, rows) in c.blocks.iter().map(|(b, r)| (b.clone(), r)).chain(boards) {
                let block = &block;
                ui.strong(block);
                for (i, r) in rows.iter().enumerate() {
                    ui.push_id((block, i), |ui| {
                        ui.horizontal(|ui| {
                            let s = crate::core::changes::Changes::show(r);
                            let ok = s != crate::core::changes::Show::Nowhere;
                            if ui
                                .add_enabled(ok, egui::Button::new("Show").small())
                                .clicked()
                            {
                                w.show_change(&s);
                            }
                            ui.strong(&r.verb);
                            ui.monospace(&r.reference);
                            if let Some(n) = &r.name {
                                ui.label(n);
                            }
                        });
                        for l in &r.lines {
                            ui.label(format!("    {l}"));
                        }
                    });
                }
            }
            if !c.electrical.is_empty() {
                ui.separator();
                ui.strong("Electrical");
                for (i, e) in c.electrical.iter().enumerate() {
                    ui.push_id(("electrical", i), |ui| {
                        ui.horizontal(|ui| {
                            let b = ui.add_enabled(
                                e.reference.is_some(),
                                egui::Button::new("Show").small(),
                            );
                            if b.clicked()
                                && let Some(r) = &e.reference
                            {
                                w.go_to(r);
                            }
                            ui.label(&e.text);
                        });
                    });
                }
            }
        });
}

/// A commit's time as `YYYY-MM-DD` (UTC), from seconds since the Unix
/// epoch, in integers.
fn date(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

fn history(ui: &mut egui::Ui, w: &mut Window, copy: &mut Option<String>) {
    let Some(h) = w.history.clone() else {
        ui.spinner();
        return;
    };
    if h.not_a_repo() {
        ui.weak(
            "This project's history is Git's: make its folder a repository, and commits show here.",
        );
        ui.horizontal(|ui| {
            ui.monospace("git init");
            if ui.small_button("Copy").clicked() {
                *copy = Some("git init".into());
            }
        });
        return;
    }
    if let Some(e) = &h.error {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!("Can't read the history: {e}"),
        );
        return;
    }
    let compared = w.blink.of.clone();
    let mut pick: Option<Option<String>> = None;
    egui::ScrollArea::vertical()
        .id_salt("history")
        .show(ui, |ui| {
            if h.uncommitted > 0 {
                ui.label(format!("{} uncommitted change(s)", h.uncommitted));
            }
            egui::Grid::new("history")
                .num_columns(5)
                .striped(true)
                .show(ui, |ui| {
                    for c in &h.commits {
                        ui.monospace(&c.short);
                        ui.label(&c.author);
                        ui.weak(date(c.time));
                        ui.label(&c.subject);
                        let on = compared.as_deref() == Some(c.id.as_str());
                        if ui
                            .selectable_label(on, "Compare")
                            .on_hover_text("Compare the working files with this commit")
                            .clicked()
                        {
                            pick = Some((!on).then(|| c.id.clone()));
                        }
                        ui.end_row();
                    }
                });
        });
    if let Some(rev) = pick {
        w.set_compare(rev);
    }
}

fn show_button(ui: &mut egui::Ui, w: &mut Window, refs: &[String], label: &str) {
    // Always drawn, so a list's Show buttons line up with its rows; with
    // nothing to show, disabled.
    let b = ui.add_enabled(!refs.is_empty(), egui::Button::new("Show").small());
    let b = if refs.is_empty() {
        b.on_disabled_hover_text("nothing to show")
    } else {
        b.on_hover_text(label)
    };
    if b.clicked() {
        w.go_to(&refs[0]);
        w.selection = refs.to_vec();
    }
}

/// What the Findings tile keeps between frames: its rows' heights.
#[derive(Default)]
pub struct FindingRows {
    board: Heights,
    sheet: Heights,
}

fn findings(ui: &mut egui::Ui, w: &mut Window, kept: &mut FindingRows) {
    ui.horizontal(|ui| {
        let running = w.checked == Some(false);
        if ui
            .add_enabled(
                !running,
                egui::Button::new(if running { "Checking…" } else { "Run check" }),
            )
            .clicked()
        {
            w.run_check();
        }
        if let Some(s) = w.scene.as_ref().and_then(|s| s.score) {
            ui.weak(format!("Sheet score {s}"));
        }
    });
    let board = w
        .board
        .as_ref()
        .and_then(|b| b.scene.as_ref())
        .map(crate::core::lists::board_group);
    // Only the rows in sight are laid out: a board can have thousands, and
    // laying out all of them took every frame's time (#2594).
    egui::ScrollArea::vertical()
        .id_salt("findings")
        .show(ui, |ui| {
            if let Some((title, n)) = board {
                ui.push_id("board", |ui| {
                    ui.strong(title);
                    if n == 0 {
                        ui.weak("No findings");
                    }
                    kept.board.show(ui, n, |ui, i| board_finding(ui, w, i));
                });
                ui.separator();
            }
            let n = w.findings.len();
            kept.sheet.show(ui, n, |ui, i| sheet_finding(ui, w, i));
        });
}

/// The `i`th row of the shown board's findings.
fn board_finding(ui: &mut egui::Ui, w: &mut Window, i: usize) {
    let row = (w.board.as_ref())
        .and_then(|b| b.scene.as_ref())
        .and_then(|b| crate::core::lists::board_row(b, i));
    let Some((head, f)) = row else {
        return;
    };
    ui.push_id(i, |ui| {
        ui.horizontal(|ui| {
            let b = ui.add(egui::Button::new("Show").small());
            if b.on_hover_text(&f.code).clicked() {
                w.show_board_finding(&f);
            }
            // The rule that judged it (ryueda 19.D).
            if f.rule.is_some()
                && ui
                    .add(egui::Button::new("Rule").small())
                    .on_hover_text("Open the rule that judged it")
                    .clicked()
            {
                w.show_rule_of(&f);
            }
            ui.strong(head);
            ui.label(&f.message);
        });
    });
}

/// The `i`th row of the sheet's lint, ERC and check.
fn sheet_finding(ui: &mut egui::Ui, w: &mut Window, i: usize) {
    let Some(f) = w.findings.get(i) else {
        return;
    };
    ui.push_id(i, |ui| {
        ui.horizontal(|ui| {
            let refs: Vec<String> = f.refs.iter().map(|r| w.nav.local(r)).collect();
            show_button(ui, w, &refs, &f.code);
            ui.strong(format!("{} {}", f.severity, f.code));
            ui.label(&f.message);
            if let Some(rule) = &f.rule {
                ui.weak(egui::RichText::new(rule).monospace())
                    .on_hover_text("A user rule's: the Lint rules tile lists it");
            }
        });
        if !f.what.is_empty() {
            ui.collapsing("What, why, fix", |ui| {
                ui.label(&f.what);
                ui.label(&f.why);
                ui.monospace(&f.fix);
            });
        }
    });
}

fn instructions(ui: &mut egui::Ui, w: &mut Window) {
    let list = w.instructions.clone();
    egui::ScrollArea::vertical()
        .id_salt("instructions")
        .show(ui, |ui| {
            for i in &list {
                ui.horizontal(|ui| {
                    show_button(ui, w, &i.refs, &i.text);
                    ui.monospace(&i.text);
                    ui.strong(i.state_text());
                    if let Some(why) = &i.why {
                        ui.weak(why);
                    }
                });
            }
        });
}

fn activity(ui: &mut egui::Ui, w: &mut Window) {
    ui.horizontal(|ui| {
        if ui.button("Undo").clicked() {
            w.undo();
        }
        if ui.button("Redo").clicked() {
            w.redo();
        }
    });
    let list = w.activity.clone();
    egui::ScrollArea::vertical()
        .id_salt("activity")
        .show(ui, |ui| {
            for e in &list {
                ui.label(format!("{}  {}", e.seq, e.text));
            }
        });
}

fn conflicts(ui: &mut egui::Ui, w: &mut Window, local: &mut Local, copy: &mut Option<String>) {
    use crate::core::merge::{Batch, Pick, Row, groups, rows};
    let Some(m) = w.merge.clone() else {
        ui.weak("No merge in progress.");
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.strong(format!("{} in progress", m.step()));
        ui.label(m.summary());
        if w.resolve_busy() {
            ui.spinner();
        }
    });
    if let Some(e) = &m.error {
        ui.colored_label(
            ui.visuals().error_fg_color,
            format!(
                "Can't tell what is left: {} ({})",
                e.message,
                canvas::code_word(e.code)
            ),
        );
    }
    if w.unloaded {
        ui.weak("ryueda.json holds this merge's record, so the project doesn't open: settle it here (written, not logged, as the CLI does), and the sheet opens.");
    }
    if let Some(e) = w.last_resolve().cloned()
        && ui
            .button(format!("Undo: {}", e.text))
            .on_hover_text("Undo the last resolve, as Activity's Undo does")
            .clicked()
    {
        w.undo();
    }
    let busy = w.resolve_busy();
    let (singles, groups) = groups(rows(&m.status));
    let mut send: Option<Batch> = None;
    let mut show: Option<(Row, Option<&'static str>)> = None;
    egui::ScrollArea::vertical()
        .id_salt("conflicts")
        .show(ui, |ui| {
            for g in &groups {
                ui.push_id(("areas", &g.block), |ui| {
                    ui.group(|ui| {
                        ui.strong(format!(
                            "layout_conflict in {}: {} areas, settled together",
                            g.block,
                            g.areas.len()
                        ));
                        if ui
                            .add_enabled(
                                !busy,
                                egui::Button::new("Relay out every area (recommended)"),
                            )
                            .clicked()
                        {
                            send = Some(Batch::relayout_all(g));
                        }
                        for a in &g.areas {
                            ui.push_id(&a.id, |ui| {
                                ui.label(&a.message);
                                ui.horizontal_wrapped(|ui| {
                                    let pick = local.areas.entry(a.id.clone()).or_default();
                                    ui.radio_value(pick, Pick::Relayout, "Relay out");
                                    ui.radio_value(pick, Pick::Ours, "Ours");
                                    ui.radio_value(pick, Pick::Theirs, "Theirs");
                                    shows(ui, a, &mut show);
                                });
                                if let Some(e) = m.refused_for(&a.id) {
                                    refused(ui, e);
                                }
                            });
                        }
                        if ui.add_enabled(!busy, egui::Button::new("Apply")).clicked() {
                            send = Some(Batch::areas(g, &local.areas));
                        }
                    });
                });
            }
            for r in &singles {
                conflict_row(ui, r, &m, busy, &mut show, &mut send, copy);
            }
            finish(ui, &m, copy);
        });
    if let Some(b) = send {
        w.resolve(b);
    }
    match show {
        Some((r, None)) => w.show_conflict(&r),
        Some((r, Some(side))) => w.show_side(&r, side),
        None => {}
    }
}

fn refused(ui: &mut egui::Ui, e: &ryu_doc::error::Error) {
    ui.colored_label(
        ui.visuals().error_fg_color,
        format!("Refused ({}): {}", canvas::code_word(e.code), e.message),
    );
}

/// Show, and Show ours and Show theirs for an item in a block or on a board.
fn shows(
    ui: &mut egui::Ui,
    r: &crate::core::merge::Row,
    show: &mut Option<(crate::core::merge::Row, Option<&'static str>)>,
) {
    if ui
        .add_enabled(r.showable(), egui::Button::new("Show").small())
        .clicked()
    {
        *show = Some((r.clone(), None));
    }
    if r.block.is_some() || r.board.is_some() {
        for (label, side) in [("Show ours", "ours"), ("Show theirs", "theirs")] {
            if ui
                .small_button(label)
                .on_hover_text("The sheet or board as that side's commit draws it, read only")
                .clicked()
            {
                *show = Some((r.clone(), Some(side)));
            }
        }
    }
}

fn conflict_row(
    ui: &mut egui::Ui,
    r: &crate::core::merge::Row,
    m: &crate::core::merge::Merge,
    busy: bool,
    show: &mut Option<(crate::core::merge::Row, Option<&'static str>)>,
    send: &mut Option<crate::core::merge::Batch>,
    copy: &mut Option<String>,
) {
    ui.push_id(&r.id, |ui| {
        ui.group(|ui| {
            ui.strong(&r.title);
            ui.label(&r.message);
            ui.weak(format!("cause: {} · {}", r.cause, r.files.join(", ")));
            if !r.refs.is_empty() {
                ui.weak(format!("concerns {}", r.refs.join(", ")));
            }
            for (side, short, full) in &r.values {
                ui.label(format!("{side}: {short}")).on_hover_text(full);
            }
            ui.horizontal_wrapped(|ui| shows(ui, r, show));
            for a in &r.actions {
                ui.horizontal_wrapped(|ui| {
                    let text = if a.recommended {
                        format!("{} (recommended)", a.label)
                    } else {
                        a.label.clone()
                    };
                    if ui.add_enabled(!busy, egui::Button::new(text)).clicked() {
                        *send = Some(crate::core::merge::Batch::one(r, a));
                    }
                    if let Some(first) = a.plan.first() {
                        ui.weak(first);
                    }
                });
                for l in a.plan.iter().skip(1) {
                    ui.weak(format!("    {l}"));
                }
            }
            if let Some(t) = &r.typed {
                // The command on a wrapped line of its own: a long token
                // after the lead in a wrapped row is laid out left of the
                // tile (#1104).
                ui.horizontal(|ui| {
                    ui.weak("A value of your own:");
                    if ui.small_button("Copy").clicked() {
                        *copy = Some(t.clone());
                    }
                });
                ui.add(egui::Label::new(egui::RichText::new(t).monospace()).wrap());
            }
            if let Some(h) = &r.hint {
                ui.weak(h);
            }
            if let Some(e) = m.refused_for(&r.id) {
                refused(ui, e);
            }
        });
    });
}

/// What waits for `git add`, what failed already, the warnings, and the
/// commands that finish the merge.
fn finish(ui: &mut egui::Ui, m: &crate::core::merge::Merge, copy: &mut Option<String>) {
    let line = |v: &serde_json::Value| {
        v["message"]
            .as_str()
            .map_or_else(|| v.to_string(), str::to_owned)
    };
    let settled = m.settled();
    if !settled.is_empty() {
        ui.separator();
        ui.strong("Waiting for git add");
        for f in &settled {
            ui.monospace(*f);
        }
    }
    let untracked = m.untracked();
    if !untracked.is_empty() {
        ui.strong("New files Git doesn't hold");
        for f in &untracked {
            ui.monospace(*f);
        }
    }
    // Grouped by code (ryueda 22.A): one line a code.
    let failing = m.status["already_failing"]["by_code"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if !failing.is_empty() {
        ui.strong("Failing on a side already");
        for g in &failing {
            ui.label(g["line"].as_str().unwrap_or_default());
        }
    }
    let warned = m.status["warnings"].as_array().cloned().unwrap_or_default();
    if !warned.is_empty() {
        ui.strong("Warnings");
        for x in &warned {
            ui.label(line(x));
        }
    }
    ui.separator();
    ui.weak("ryueda never stages or commits. Once everything is settled, in the project folder:");
    let mut add: Vec<&str> = settled;
    add.extend(untracked);
    if !add.is_empty() {
        // As a typed value's command: its own wrapped line (#1104).
        let c = format!("git add {}", add.join(" "));
        ui.horizontal(|ui| {
            ui.weak("Stage them:");
            if ui.small_button("Copy").clicked() {
                *copy = Some(c.clone());
            }
        });
        ui.add(egui::Label::new(egui::RichText::new(&c).monospace()).wrap());
    }
    let c = "git commit";
    ui.horizontal_wrapped(|ui| {
        ui.monospace(c);
        if ui.small_button("Copy").clicked() {
            *copy = Some(c.to_owned());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Documents tile (ryueda 20.F) opens beside the sheet.
    #[test]
    fn documents_is_a_tile_beside_the_sheet() {
        assert_eq!(SPEC.title("documents"), Some("Documents"));
        assert_eq!(home("documents"), Home::Centre);
    }

    /// The 3D tile (ryueda 19.F) opens beside the board.
    #[test]
    fn board3d_is_a_tile_beside_the_board() {
        assert_eq!(SPEC.title("board3d"), Some("3D"));
        assert_eq!(home("board3d"), Home::Centre);
    }

    #[test]
    fn the_default_layout_has_every_tile_once_round_its_canvas() {
        let d = (SPEC.default)();
        let mut tiles = d.tiles();
        assert_eq!(tiles[0], "navigator");
        tiles.sort();
        assert_eq!(
            tiles,
            [
                "activity",
                "canvas",
                "changes",
                "findings",
                "history",
                "instructions",
                "navigator",
                "properties"
            ]
        );
        assert_eq!(SPEC.read(&d.to_value()).root, d);
        assert_eq!(SPEC.centre, "canvas");
        assert_eq!((SPEC.home)("findings"), Home::Bottom);
        // The Board tile opens beside the sheet when a board is opened.
        assert_eq!((SPEC.home)("board"), Home::Centre);
        assert_eq!(SPEC.title("board"), Some("Board"));
    }

    /// The Navigator at the widths small windows give it: a board's row and
    /// the searches' hints are read whole (#2820).
    #[test]
    fn a_narrow_navigator_cuts_nothing_off() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        for name in ["buck", "power-and-motor-control"] {
            for width in [155.0, 230.0] {
                let mut w = Window::for_test_as("me");
                let board = ("b".to_owned(), name.to_owned(), "d".to_owned());
                w.nav.boards = vec![board];
                let mut h = Harness::builder()
                    .with_size(egui::vec2(width, 700.0))
                    .with_context_setup(ryu_app::fonts::install)
                    .build_ui_state(
                        |ui, (w, local, right): &mut (Window, Local, f32)| {
                            *right = ui.max_rect().right();
                            navigator(ui, w, local);
                        },
                        (w, Local::default(), 0.0),
                    );
                h.run_steps(4);
                let right = h.state().2;
                let button = h.get_by_label("Documents").rect();
                assert!(button.right() <= right, "{name}, {width}: {button:?}");
                let mut hints = 0;
                for s in &h.output().shapes {
                    let egui::Shape::Text(t) = &s.shape else {
                        continue;
                    };
                    let (text, at) = (t.galley.text(), t.visual_bounding_rect());
                    // A search box's own text, empty.
                    if text.is_empty() {
                        continue;
                    }
                    assert!(!t.galley.elided, "{name}, {width}: {text}");
                    assert!(at.right() <= right, "{name}, {width}: {text} at {at:?}");
                    hints += usize::from(text.starts_with("Components") || text == "Nets");
                }
                assert_eq!(hints, 2, "{name}, {width}");
            }
        }
    }

    /// #2594: laying out every finding took each frame's time once a board
    /// had thousands. Counted, not timed, so any machine can check it.
    #[test]
    fn a_board_s_thousands_of_findings_lay_out_only_those_in_sight() {
        let finding = |i: usize| crate::core::board::Finding {
            id: format!("f{i}"),
            code: "drc_clearance".into(),
            severity: "error".into(),
            message: format!("finding {i}"),
            refs: vec!["b:R1/1".into()],
            at: None,
            waived: false,
            rule: None,
        };
        let mut w = Window::for_test_as("me");
        w.show_board("b");
        w.board.as_mut().unwrap().scene = Some(crate::core::board::Board {
            id: "b".into(),
            findings: (0..5_000).map(finding).collect(),
            ..Default::default()
        });
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let mut kept = FindingRows::default();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600.0, 240.0),
                )),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| findings(ui, &mut w, &mut kept));
            out.textures_delta.clear();
            let nodes = out.platform_output.accesskit_update.unwrap().nodes;
            let shows = nodes
                .iter()
                .filter(|(_, n)| n.label() == Some("Show"))
                .count();
            assert!((5..60).contains(&shows), "{shows} rows laid out");
        }
    }

    #[test]
    fn a_commit_s_date_is_its_utc_day() {
        assert_eq!(date(0), "1970-01-01");
        assert_eq!(date(1_767_225_600), "2026-01-01");
        assert_eq!(date(951_782_400), "2000-02-29");
    }
}
