//! The menu bar, built from the command registry (`core::command`): its
//! categories in a fixed order, each listing its commands in registry
//! order with their effective keys. egui draws it in the window on every
//! OS, macOS included.

use crate::core::command::{self, Category, Kind};
use crate::ui::app::Opened;
use crate::ui::commands;
use eframe::egui;
use std::path::PathBuf;

/// The dialogs a menu opens.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dialogs {
    pub settings: bool,
    pub preferences: bool,
    pub doctor: bool,
    pub interference: bool,
    pub mass: bool,
    pub clearance: bool,
    pub about: bool,
    pub agents: bool,
}

/// What a menu asks of the app rather than of the open project.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Open a project: this folder, or one the person picks.
    Open(Option<PathBuf>),
    Close,
    Quit,
}

/// The menus, on the band across the window's top.
pub fn bar(ui: &mut egui::Ui, o: &mut Opened) -> Option<Action> {
    let mut action = None;
    let shown = commands::shown(o, ui.ctx());
    let (look, open) = ((o.view.look, o.view.contrast), o.whats_open());
    ryu_app::band::show(ui, look, "ryucad", &open, |ui| {
        // Room below the bar, not below the menu's cursor: a menu that
        // changed size is drawn a frame where it was, so its cursor moves.
        let room = (ui.ctx().content_rect().bottom() - ui.max_rect().bottom() - 24.0).max(120.0);
        for cat in Category::ALL {
            if command::menu(cat).next().is_none() {
                continue;
            }
            ui.menu_button(cat.title(), |ui| {
                // A menu taller than the window flows into columns: View has
                // more rows than a 1000-point window (#728, #734). Columns,
                // not a ScrollArea, since a ScrollArea round a menu's items
                // and submenus loses their clicks. The one column's size is
                // measured whenever the menu is drawn in one.
                let id = egui::Id::unique(("menu size", cat.title()));
                let list: Vec<_> = command::menu(cat)
                    .filter(|c| command::listed(c.id, &shown.state))
                    .collect();
                // Rows a column holds, from the one column's average row.
                let tall = ui
                    .data(|d| d.get_temp::<egui::Vec2>(id))
                    .filter(|one| one.y > room)
                    .map(|one| {
                        let row = one.y / list.len().max(1) as f32;
                        let per = ((room / row).floor() as usize).saturating_sub(1).max(1);
                        (per, one)
                    });
                match tall {
                    Some((per, one)) => {
                        // The menu's right edge, past its last column: a
                        // submenu opens there, over no column's items,
                        // whose clicks would take its rows (#974).
                        let cols = list.len().div_ceil(per) as f32;
                        let gap = ui.spacing().item_spacing.x;
                        let beside = ui.cursor().left() + cols * one.x + (cols - 1.0) * gap;
                        ui.horizontal_top(|ui| {
                            for chunk in list.chunks(per) {
                                // Justified, as a menu of one column is: a
                                // button spans its column, so a submenu
                                // opens beside the column, not over its
                                // wider items (#974).
                                let justified = egui::Layout::top_down_justified(egui::Align::Min);
                                ui.with_layout(justified, |ui| {
                                    // The one column's width: a separator
                                    // takes all the width it is given.
                                    ui.set_width(one.x);
                                    if let Some(a) = items(ui, o, &shown, chunk, Some(beside)) {
                                        action = Some(a);
                                    }
                                });
                            }
                        });
                    }
                    None => {
                        let top = ui.cursor().top();
                        if let Some(a) = items(ui, o, &shown, &list, None) {
                            action = Some(a);
                        }
                        let r = ui.min_rect();
                        let one = egui::vec2(r.width(), r.bottom() - top);
                        ui.data_mut(|d| d.insert_temp(id, one));
                    }
                }
            });
        }
    });
    action
}

/// A category's items, or one column of them. A separator comes before each run of another
/// kind of command: the File menu's import and close groups, the View
/// menu's toggles and compares.
fn items(
    ui: &mut egui::Ui,
    o: &mut Opened,
    shown: &commands::Shown,
    list: &[&'static command::Command],
    beside: Option<f32>,
) -> Option<Action> {
    let mut action = None;
    let mut group = None;
    for c in list {
        let g = group_of(c.id);
        if group.is_some_and(|was| was != g) {
            ui.separator();
        }
        group = Some(g);
        let enabled = command::enabled(c.id, &shown.state);
        match c.kind {
            Kind::Choices => {
                submenu(ui, c.title, beside, |ui| {
                    let list = commands::choices(o, c.id);
                    if list.is_empty() {
                        ui.weak("None yet");
                    }
                    // Down to the window's bottom, then scrolled: a project
                    // may have more parts than the screen has rows (#209).
                    // At least `room` tall when it scrolls: a popup's first
                    // frame is egui's default area size (400 pt), and the
                    // list would otherwise keep that height, cut off (#1370).
                    let room =
                        (ui.ctx().content_rect().bottom() - ui.cursor().top() - 16.0).max(120.0);
                    egui::ScrollArea::vertical()
                        .id_salt(c.id)
                        .max_height(room)
                        .min_scrolled_height(room)
                        .show(ui, |ui| {
                            for ch in list {
                                let b = egui::Button::selectable(ch.on, &ch.label);
                                if ui.add_enabled(ch.enabled, b).clicked() {
                                    action = commands::choose(o, c.id, &ch.key);
                                    ui.close();
                                }
                            }
                        });
                });
            }
            Kind::Toggle | Kind::Action => {
                let on = command::checked(c.id, &shown.state);
                let mut b = match on {
                    Some(on) => egui::Button::selectable(on, c.title),
                    None => egui::Button::new(c.title),
                };
                if let Some(k) = shown.keys.get(c.id) {
                    b = b.shortcut_text(k.as_str());
                }
                let r = ui.add_enabled(enabled.is_ok(), b);
                let r = match enabled {
                    Err(why) => r.on_disabled_hover_text(why),
                    Ok(()) => r,
                };
                if r.clicked() {
                    action = commands::run(o, ui.ctx(), c.id, None);
                    ui.close();
                }
            }
        }
    }
    action
}

/// A submenu's button `title`, its submenu drawn by `content`: beside the
/// button, or with `beside`, beside that x (a menu in columns, #974). Only
/// where it opens moves; the button is hovered and clicked as ever.
fn submenu(
    ui: &mut egui::Ui,
    title: &str,
    beside: Option<f32>,
    content: impl FnOnce(&mut egui::Ui),
) {
    let Some(x) = beside else {
        ui.menu_button(title, content);
        return;
    };
    let my_id = ui.next_auto_id();
    let open = egui::containers::menu::MenuState::from_ui(ui, |state, _| {
        state.open_item == Some(egui::containers::menu::SubMenu::id_from_widget_id(my_id))
    });
    let inactive = ui.style().visuals.widgets.inactive;
    if open {
        ui.style_mut().visuals.widgets.inactive = ui.style().visuals.widgets.open;
    }
    let button = egui::Button::new(title)
        .right_text(egui::containers::menu::SubMenuButton::arrow_atom(None));
    let response = ui.add(button);
    ui.style_mut().visuals.widgets.inactive = inactive;
    let mut anchor = response.clone();
    anchor.interact_rect.max.x = anchor.interact_rect.max.x.max(x);
    egui::containers::menu::SubMenu::new().show(ui, &anchor, content);
}

/// Which separated group of its menu a command is in.
fn group_of(id: &str) -> u8 {
    match id {
        "file.import_step" | "file.update_import" | "file.export" => 1,
        "file.close" | "file.quit" => 2,
        "edit.preferences" => 1,
        "view.fit" | "view.fit_selection" | "view.quality" | "view.edges" | "view.xray"
        | "view.sketches" | "view.datums" | "view.threads" | "view.nav_cube" | "view.triad"
        | "view.origin" | "view.show" | "view.go_back" | "view.recent" | "view.whole_project"
        | "view.orbit_axis" | "view.show_all" | "view.all_solid" => 1,
        "view.compare_head"
        | "view.compare_with"
        | "view.compare_stop"
        | "view.compare_swap"
        | "view.compare_only_rev"
        | "view.compare_only_working" => 2,
        "view.panels" | "view.reset_layout" => 3,
        "measure.clearance" | "tools.interference" => 1,
        "palette.open" => 2,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::group_of;

    /// The blink sits with the compares, no separator between them (#670).
    #[test]
    fn the_blink_groups_with_the_compares() {
        for id in [
            "view.compare_swap",
            "view.compare_only_rev",
            "view.compare_only_working",
        ] {
            assert_eq!(group_of(id), group_of("view.compare_stop"), "{id}");
        }
    }
}
