//! ryueda's tiles (design 519, The window) and what each draws.

use crate::core::window::Window;
use crate::ui::board_tile;
use crate::ui::canvas::{self, Kept};
use crate::ui::lists;
use eframe::egui;
use egui_tiles::TileId;
use ryu_app::icon::{Icon, glyphs::Glyph};
use ryu_app::layout::{Dir, Home, Node, Spec, tabs};
use ryu_app::panel;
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

/// The icon on a centre tile's tab; the others have none.
fn tab_icon(id: &str) -> Option<Icon> {
    Some(match id {
        "canvas" => Icon::Glyph(Glyph::SchematicSheet),
        "board" => Icon::Glyph(Glyph::Board),
        "board3d" => Icon::Glyph(Glyph::Board3d),
        "documents" => Icon::Glyph(Glyph::Document),
        _ => return None,
    })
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
    pub lists: crate::ui::lists::Lists,
    pub properties: crate::ui::properties::Lines,
    pub component_filter: String,
    pub net_filter: String,
    pub conflicts: crate::ui::conflicts::Items,
    pub comments: crate::ui::comments::Lines,
    pub lint_rules: crate::ui::lintrules::Lines,
    pub rules: crate::ui::rules::Lines,
    pub stackup: crate::ui::stackup::Lines,
    pub documents: crate::ui::documents::Lines,
}

pub struct Behavior<'a> {
    pub w: &'a mut Window,
    pub local: &'a mut Local,
    pub now: Instant,
    /// A reference to copy, when Copy reference was chosen on a row.
    pub copy: &'a mut Option<String>,
    /// The window's wgpu state, which the Board tile draws with.
    pub gpu: Option<&'a eframe::egui_wgpu::RenderState>,
    pub look: (ryu_app::style::Look, ryu_app::style::Contrast),
}

/// A tile on the shared pieces (`ryu_app::panel`): one scroll area down,
/// and strips from edge to edge.
fn scrolled(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink(false)
        .show(ui, |ui| panel::stack(ui, add));
}

impl Behavior<'_> {
    /// The tiles that keep a margin: the canvases, the Navigator and the
    /// Library.
    fn margined(&mut self, ui: &mut egui::Ui, pane: Pane) {
        match pane {
            "canvas" => canvas::show(ui, self.w, &mut self.local.kept, self.now),
            "board" => board_tile::show(ui, self.w, self.gpu, &mut self.local.board),
            "board3d" => crate::ui::view3d::show(ui, self.w, self.gpu, &mut self.local.board3d),
            "navigator" => navigator(ui, self.w, self.local),
            "library" => {
                let kept = &mut self.local.library;
                crate::ui::library::show(ui, self.w, self.gpu, kept, self.copy);
            }
            _ => {}
        }
    }
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn pane_ui(&mut self, ui: &mut egui::Ui, _: TileId, pane: &mut Pane) -> egui_tiles::UiResponse {
        let (w, l) = (&mut *self.w, &mut self.local.lists);
        match *pane {
            // On the shared pieces: strips run from edge to edge.
            "properties" => {
                let kept = &mut self.local.properties;
                scrolled(ui, "properties", |ui| {
                    crate::ui::properties::show(ui, w, kept, self.copy);
                });
            }
            "conflicts" => {
                let kept = &mut self.local.conflicts;
                scrolled(ui, "conflicts", |ui| {
                    crate::ui::conflicts::show(ui, w, kept, self.copy);
                });
            }
            "comments" => panel::stack(ui, |ui| {
                crate::ui::comments::show(ui, w, &mut self.local.comments);
            }),
            "rules" => panel::stack(ui, |ui| {
                crate::ui::rules::show(ui, w, &mut self.local.rules);
            }),
            "stackup" => panel::stack(ui, |ui| {
                crate::ui::stackup::show(ui, w, &mut self.local.stackup);
            }),
            "documents" => panel::stack(ui, |ui| {
                crate::ui::documents::show(ui, w, &mut self.local.documents);
            }),
            "lint_rules" => panel::stack(ui, |ui| {
                crate::ui::lintrules::show(ui, w, &mut self.local.lint_rules, self.copy);
            }),
            // Its lists scroll over the words of the row picked.
            "findings" => {
                panel::stack(ui, |ui| lists::findings(ui, w, &mut l.findings));
            }
            "changes" => {
                panel::stack(ui, |ui| lists::changes(ui, w, &mut l.changes));
            }
            "instructions" => scrolled(ui, "instructions", |ui| {
                lists::instructions(ui, w, &mut l.instructions);
            }),
            "activity" => scrolled(ui, "activity", |ui| {
                lists::activity(ui, w, &mut l.activity);
            }),
            "history" => scrolled(ui, "history", |ui| lists::history(ui, w, &mut l.history)),
            _ => {
                egui::Frame::NONE
                    .inner_margin(4.0)
                    .show(ui, |ui| self.margined(ui, pane));
            }
        }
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

    fn tab_bar_color(&self, visuals: &egui::Visuals) -> egui::Color32 {
        ryu_app::tabs::bar(visuals)
    }

    fn tab_bar_height(&self, _: &egui::Style) -> f32 {
        ryu_app::tabs::HEIGHT
    }

    fn tab_ui(
        &mut self,
        tiles: &mut egui_tiles::Tiles<Pane>,
        ui: &mut egui::Ui,
        id: egui::Id,
        tile: TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Response {
        let p = self.look.0.colours(ui.visuals().dark_mode, self.look.1);
        let icon = match tiles.get(tile) {
            Some(egui_tiles::Tile::Pane(p)) => tab_icon(p),
            _ => None,
        };
        let extra = ryu_app::tabs::Extra { icon, spoken: None };
        let (r, _) = ryu_app::tabs::tab(self, &p, tiles, ui, id, tile, state, extra);
        self.on_tab_button(tiles, tile, r)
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
                    let row = egui::Button::selectable(false, format!("  {label}")).small();
                    if ui.add(row).clicked() {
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

    /// Design 1835: a panel's strips run from edge to edge, so nothing
    /// round a tile takes any of its width.
    #[test]
    fn every_strip_runs_from_edge_to_edge() {
        use egui_kittest::Harness;
        use egui_kittest::kittest::Queryable;
        use serde_json::json;
        let window = || {
            let mut w = Window::for_test_as("me");
            w.show_board("b");
            let one = json!({"id": "a", "kind": "value", "message": "m", "files": [],
                             "choices": ["ours"], "repairs": []});
            let status = json!({"step": "merge", "conflicts": [one]});
            w.merge = Some(crate::core::merge::Merge::of(status)).into();
            w.props = Some(crate::core::lists::Properties::new("top/r1")).into();
            let rules = include_str!("../../tests/data/lint_rule_list.json");
            w.lint_rules.set(&serde_json::from_str(rules).unwrap());
            w.stackup
                .read(&json!({"board": "board/b", "thickness_nm": 35000,
                "layers": [{"kind": "copper", "layer": "top", "thickness_nm": 35000}]}));
            w
        };
        for pane in [
            "properties",
            "conflicts",
            "comments",
            "rules",
            "stackup",
            "lint_rules",
            "findings",
            "history",
            "activity",
        ] {
            let mut h = Harness::builder()
                .with_size(egui::vec2(360.0, 700.0))
                .with_context_setup(ryu_app::fonts::install)
                .build_ui_state(
                    move |ui, (w, local, across): &mut (Window, Local, egui::Rangef)| {
                        *across = ui.max_rect().x_range();
                        let mut pane: Pane = pane;
                        let mut tiles = Behavior {
                            w,
                            local,
                            now: Instant::now(),
                            copy: &mut None,
                            gpu: None,
                            look: Default::default(),
                        };
                        let id = egui_tiles::TileId::from_u64(1);
                        let _ = egui_tiles::Behavior::pane_ui(&mut tiles, ui, id, &mut pane);
                    },
                    (window(), Local::default(), egui::Rangef::NOTHING),
                );
            h.run_steps(4);
            let across = h.state().2;
            let mut strips = 0;
            for n in h.query_all_by_role(egui::accesskit::Role::Heading) {
                let r = n.rect().x_range();
                assert!(
                    (r.min - across.min).abs() < 0.5 && (r.max - across.max).abs() < 0.5,
                    "{pane}: a strip at {r:?} of {across:?}"
                );
                strips += 1;
            }
            assert!(strips > 0, "{pane} has no strip");
        }
    }
}
