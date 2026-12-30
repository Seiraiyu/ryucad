//! The window's tiles (design 199, Tiles and layout): an egui_tiles tree
//! of panes by tile id (`core::layout::TILES`), dragged between tab bars
//! and split by their edges as egui_tiles allows. Every tile but the
//! viewport can be closed; View > Panels opens a closed one at its
//! default place. The tree is the `ui.layout` preference (`core::layout`),
//! read when the window opens and saved at most once a second.

use crate::core::layout::{self, Node};
use crate::ui::app::Opened;
use eframe::egui;
use egui_tiles::{Tile, TileId, Tiles, Tree};

pub use ryu_app::shell::{Pane, fair_shares, find, is_open, node};

/// The tiles' egui id: one per window, so their state (tab scrolling,
/// drags) survives the tree being made again.
pub fn tree_id() -> egui::Id {
    ryu_app::shell::tree_id(&layout::SPEC)
}

/// The tree of a saved layout.
pub fn tree(root: &Node) -> Tree<Pane> {
    ryu_app::shell::tree(&layout::SPEC, root)
}

/// Shows `id`: opens it at its default place if it is closed (in the tab
/// group holding another tile of that place, else beside the viewport),
/// and makes it the active tab.
pub fn open(tree: &mut Tree<Pane>, id: &str) {
    ryu_app::shell::open(&layout::SPEC, tree, id)
}

/// Opens `id` as [`open`] does, as the first tab of its group.
pub fn open_first(tree: &mut Tree<Pane>, id: &str) {
    ryu_app::shell::open_first(&layout::SPEC, tree, id)
}

/// Closes `id` if it is open (never the viewport).
pub fn close(tree: &mut Tree<Pane>, id: &str) {
    ryu_app::shell::close(&layout::SPEC, tree, id)
}

/// What the tiles draw with: the window and the GPU.
pub struct Behavior<'a> {
    pub o: &'a mut Opened,
    pub gpu: Option<&'a eframe::egui_wgpu::RenderState>,
    /// A tab was closed or moved, or a split resized: the layout is saved.
    pub edited: bool,
    /// A tile was dropped: its new split's shares are made fair
    /// ([`fair_shares`]).
    pub dropped: bool,
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn pane_ui(&mut self, ui: &mut egui::Ui, _: TileId, pane: &mut Pane) -> egui_tiles::UiResponse {
        let rect = ui.max_rect();
        self.o.focus.drew(pane, rect);
        let has = self.o.focus.has(pane);
        // Tab into the tile F6 reached: its first control takes it.
        if has && std::mem::take(&mut self.o.enter) {
            ui.memory_mut(|m| m.move_focus(egui::FocusDirection::Next));
        }
        // The keyboard moved while this tile drew (Tab, or a click, gave
        // one of its widgets the keyboard): the tile has it.
        let before = ui.memory(|m| m.focused());
        {
            let _p = crate::core::clock::enter(pane);
            crate::ui::tiles::show(ui, self.o, self.gpu, pane);
        }
        let after = ui.memory(|m| m.focused());
        if after.is_some() && after != before {
            self.o.focus.follow(pane);
        }
        // The keyboard's ring, on the tile's frame, only when the keyboard
        // brought it there.
        if has && self.o.focus.ring {
            let p = self.o.view.palette(ui.visuals().dark_mode);
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                0.0,
                egui::Stroke::new(2.0, crate::ui::style::rgb(p.focus)),
                egui::StrokeKind::Inside,
            );
        }
        egui_tiles::UiResponse::None
    }

    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        // The viewport's tab names what it shows (#2403).
        if *pane == "viewport"
            && let Some(open) = self.o.ws.model.open_name()
        {
            return open.into();
        }
        layout::title(pane).unwrap_or(pane).into()
    }

    fn tab_bar_color(&self, visuals: &egui::Visuals) -> egui::Color32 {
        ryu_app::tabs::bar(visuals)
    }

    /// [`ryu_app::tabs`]'s tab. The viewport's, named after what it shows,
    /// says it is the viewport to a screen reader and on hovering (#2403).
    fn tab_ui(
        &mut self,
        tiles: &mut Tiles<Pane>,
        ui: &mut egui::Ui,
        id: egui::Id,
        tile_id: TileId,
        state: &egui_tiles::TabState,
    ) -> egui::Response {
        let p = self.o.view.palette(ui.visuals().dark_mode);
        let title = self.tab_title_for_tile(tiles, tile_id).text().to_owned();
        let spoken = match tiles.get(tile_id) {
            Some(Tile::Pane(p)) if *p == "viewport" && layout::title(p) != Some(&title) => {
                Some(format!("Viewport: {title}"))
            }
            _ => None,
        };
        let icon = match tiles.get(tile_id) {
            Some(Tile::Pane(p)) if *p == "viewport" => self.o.ws.model.open_icon(),
            _ => None,
        };
        let extra = ryu_app::tabs::Extra {
            spoken: spoken.as_deref(),
            icon: icon.and_then(crate::ui::toolbar::icon_of),
        };
        let (r, closed) = ryu_app::tabs::tab(self, &p, tiles, ui, id, tile_id, state, extra);
        // egui_tiles says nothing of a close (no `on_edit`): the layout is
        // saved all the same (#409).
        self.edited |= closed;
        self.on_tab_button(tiles, tile_id, r)
    }

    fn is_tab_closable(&self, tiles: &Tiles<Pane>, tile: TileId) -> bool {
        !matches!(tiles.get(tile), Some(Tile::Pane(p)) if *p == "viewport")
    }

    fn simplification_options(&self) -> egui_tiles::SimplificationOptions {
        egui_tiles::SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }

    /// A tab's context menu: Close (not the viewport's) and Reset
    /// layout, run once the frame is drawn.
    fn on_tab_button(
        &mut self,
        tiles: &mut Tiles<Pane>,
        tile: TileId,
        response: egui::Response,
    ) -> egui::Response {
        if let Some(Tile::Pane(p)) = tiles.get(tile) {
            let pane = *p;
            let shown = &self.o.view.commands;
            let mut ran = None;
            response.context_menu(|ui| {
                ran = crate::ui::commands::context_menu(
                    ui,
                    shown,
                    crate::core::command::Context::Tab,
                    Some(pane),
                    None,
                );
            });
            if ran.is_some() {
                self.o.view.ran = ran;
            }
        }
        response
    }

    fn tab_bar_height(&self, _: &egui::Style) -> f32 {
        ryu_app::tabs::HEIGHT
    }

    fn gap_width(&self, _: &egui::Style) -> f32 {
        1.0
    }

    /// Any change (a tab chosen, moved or closed, a split resized) is
    /// saved.
    fn on_edit(&mut self, action: egui_tiles::EditAction) {
        self.edited = true;
        if matches!(action, egui_tiles::EditAction::TileDropped) {
            self.dropped = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::layout::Dir;

    #[test]
    fn a_layout_becomes_a_tree_and_back() {
        let d = layout::default();
        let t = tree(&d);
        assert_eq!(node(&t), Some(d));
    }

    /// A tile dropped into a split whose shares are pixel-like (1040 and
    /// 280) is given egui_tiles' share of 1: one pixel. It gets its
    /// siblings' mean instead, after a drop and when a layout saved so is
    /// read (#531).
    #[test]
    fn a_tile_dropped_into_a_split_gets_a_usable_share() {
        let tabs = |t: &str| (Node::Tabs(vec![Node::Tile(t.into())], 0), 0.0);
        let mut kids = vec![
            tabs("viewport"),
            (Node::Tile("activity".into()), 1.0),
            tabs("properties"),
        ];
        kids[0].1 = 1040.0;
        kids[2].1 = 280.0;
        let t = tree(&Node::Split(Dir::Horizontal, kids));
        let Some(Node::Split(_, kids)) = node(&t) else {
            panic!()
        };
        let shares: Vec<f32> = kids.iter().map(|k| k.1).collect();
        assert_eq!(shares, [1040.0, 660.0, 280.0]);
        // Shares a person dragged stay as they are.
        let mut t = tree(&layout::default());
        let before = node(&t);
        fair_shares(&mut t);
        assert_eq!(node(&t), before);
    }

    #[test]
    fn opening_a_closed_tile_puts_it_at_its_place() {
        let mut t = tree(&layout::default());
        close(&mut t, "history");
        assert!(!is_open(&t, "history"));
        open(&mut t, "history");
        // Back in the bottom tabs, beside the activity, and showing.
        let n = node(&t).unwrap();
        let bottom = match &n {
            Node::Split(_, c) => match &c[1].0 {
                Node::Split(_, c) => c[1].0.clone(),
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        };
        match bottom {
            Node::Tabs(kids, active) => {
                assert!(kids.contains(&Node::Tile("history".into())));
                assert_eq!(kids[active], Node::Tile("history".into()));
            }
            other => panic!("{other:?}"),
        }
        // Conflicts opens first among the right tabs.
        open_first(&mut t, "conflicts");
        match node(&t).unwrap() {
            Node::Split(_, c) => match &c[1].0 {
                Node::Split(_, c) => match &c[0].0 {
                    Node::Split(_, c) => match &c[1].0 {
                        Node::Tabs(kids, active) => {
                            assert_eq!(kids[0], Node::Tile("conflicts".into()));
                            assert_eq!(*active, 0);
                        }
                        other => panic!("{other:?}"),
                    },
                    other => panic!("{other:?}"),
                },
                other => panic!("{other:?}"),
            },
            other => panic!("{other:?}"),
        }
        // Shortcuts opens beside the viewport; the viewport never closes.
        open(&mut t, "shortcuts");
        close(&mut t, "viewport");
        assert!(is_open(&t, "viewport"));
        assert!(is_open(&t, "shortcuts"));
    }

    #[test]
    fn a_tile_whose_place_is_gone_gets_a_group_of_its_own() {
        let mut t = tree(&Node::Tabs(vec![Node::Tile("viewport".into())], 0));
        open(&mut t, "tree");
        open(&mut t, "activity");
        let n = node(&t).unwrap();
        assert_eq!(n.tiles(), ["tree", "viewport", "activity"]);
    }
}
