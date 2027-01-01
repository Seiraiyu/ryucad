//! What each tile draws (`core::layout::TILES`): the panels that were
//! fixed round the viewport, now one module each.

pub mod activity;
pub mod annotations;
pub mod assumptions;
pub mod branches;
pub mod changes;
pub mod conflicts;
pub mod deps;
pub mod drawings;
pub mod equations;
pub mod explode;
pub mod history;
pub mod measures;
pub mod motion;
pub mod parameters;
pub mod part;
pub mod properties;
pub mod releases;
pub mod section;
pub mod tree;

use crate::ui::app::Opened;
use crate::ui::icon::Icon;
use crate::ui::panels;
use eframe::egui;

/// The lines the tiles' tables keep between frames.
#[derive(Debug, Default)]
pub struct Kept {
    pub explode: explode::Steps,
    pub section: section::Planes,
    pub motion: motion::Lines,
    pub measures: measures::Lines,
    pub properties: properties::Lines,
    pub parameters: parameters::Lines,
    pub equations: equations::Lines,
    pub part: part::Lines,
    pub changes: changes::Lines,
    pub annotations: annotations::Lines,
    pub assumptions: assumptions::Lines,
    pub bom: crate::ui::bom::Lines,
    pub deps: deps::Lines,
    pub releases: releases::Lines,
    pub history: history::Lines,
    pub branches: branches::Lines,
    pub drawings: drawings::Lines,
    pub shortcuts: crate::ui::shortcuts::Lines,
    pub path: crate::ui::path::Kept,
}

/// Draws tile `id`'s contents.
pub fn show(
    ui: &mut egui::Ui,
    o: &mut Opened,
    gpu: Option<&eframe::egui_wgpu::RenderState>,
    id: &str,
) {
    // A short tile still fills its room.
    ui.set_min_size(ui.available_size());
    // With the daemon lost nothing in a tile can be pressed; the viewport
    // keeps its wash and its camera.
    if o.ws.lost && id != "viewport" {
        ui.disable();
    }
    let part = o.ws.model.followed_part(o.view.chosen.as_ref());
    let scroll = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
        egui::ScrollArea::vertical()
            .id_salt(("tile", ui.scope_id()))
            .auto_shrink(false)
            .show(ui, |ui| add(ui));
    };
    // Tiles whose rows are wider than a narrow tile: they scroll across
    // too, rather than cut their controls off (#426).
    // On the shared pieces: a strip runs across the tile, and what a
    // section holds fits it.
    let panel = |ui: &mut egui::Ui, add: &mut dyn FnMut(&mut egui::Ui)| {
        scroll(ui, &mut |ui| ryu_app::panel::stack(ui, &mut *add));
    };
    match id {
        "viewport" => {
            // What is open, and the way back (#2403).
            // Nothing between it and what is under it; that keeps its own
            // spacing.
            let spacing = ui.spacing().item_spacing;
            ryu_app::panel::stack(ui, |ui| {
                crate::ui::path::strip(ui, &mut o.ws, &o.view.commands, &mut o.kept.path);
            });
            ui.spacing_mut().item_spacing = spacing;
            // The compare bar stays above the viewport, inside its tile.
            // Not over a draft: the mode bar says what is drawn.
            if o.compare_with.is_some()
                || o.ws
                    .comparing
                    .compare
                    .as_ref()
                    .is_some_and(|c| c.to.is_none() || c.swapped.is_some())
            {
                panels::compare_bar(ui, &mut o.ws, &mut o.compare_with);
                ui.separator();
            }
            o.view.show(ui, &mut o.ws, gpu);
            let p = o.view.palette(ui.ctx().theme() == egui::Theme::Dark);
            crate::ui::modes::frame(ui, &o.ws, o.view.rect, &p);
        }
        "tree" => tree::tree(ui, &mut o.ws, &mut o.view),
        "properties" => panel(ui, &mut |ui| {
            properties::properties(ui, &mut o.ws, &mut o.kept.properties)
        }),
        "parameters" => panel(ui, &mut |ui| {
            parameters::parameters(ui, &mut o.ws, &o.view, &mut o.kept.parameters)
        }),
        "part" => panel(ui, &mut |ui| {
            part::part(ui, &mut o.ws, &o.view, &mut o.kept.part)
        }),
        "conflicts" => panel(ui, &mut |ui| conflicts::merge(ui, &mut o.ws, &mut o.view)),
        "changes" if o.ws.comparing.compare.is_none() => scroll(ui, &mut |ui| {
            ryu_app::panel::empty(
                ui,
                Icon::GIT_DIFF,
                "Not comparing",
                "View > Compare with HEAD shows what changed since the last commit.",
                Some("ryucad compare HEAD"),
                |_| {},
            );
        }),
        "changes" => panel(ui, &mut |ui| {
            changes::changes(ui, &o.ws, &o.view, &mut o.kept.changes)
        }),
        "activity" => activity::activity(ui, o),
        "history" => panel(ui, &mut |ui| {
            history::history(ui, &mut o.ws, &mut o.kept.history)
        }),
        "releases" => {
            o.ws.open_releases();
            panel(ui, &mut |ui| {
                releases::releases(ui, &mut o.ws, part.as_deref(), &mut o.kept.releases)
            });
        }
        "branches" => panel(ui, &mut |ui| {
            branches::branches(ui, &mut o.ws, &mut o.kept.branches)
        }),
        "bom" => {
            o.ws.open_bom();
            panel(ui, &mut |ui| {
                crate::ui::bom::tab(ui, &mut o.ws, &mut o.view, &mut o.kept.bom)
            });
        }
        "deps" => panel(ui, &mut |ui| deps::deps(ui, &mut o.ws, &mut o.kept.deps)),
        "shortcuts" => ryu_app::panel::stack(ui, |ui| crate::ui::shortcuts::show(ui, o)),
        "section" => panel(ui, &mut |ui| {
            section::section(ui, &mut o.ws, &mut o.view, &mut o.kept.section)
        }),
        "explode" => panel(ui, &mut |ui| {
            explode::explode(ui, &mut o.ws, &mut o.kept.explode)
        }),
        "motion" => panel(ui, &mut |ui| {
            motion::motion(ui, &mut o.ws, &mut o.view, &mut o.kept.motion)
        }),
        "equations" => panel(ui, &mut |ui| {
            equations::equations(ui, &mut o.ws, &mut o.kept.equations)
        }),
        "drawings" => ryu_app::panel::stack(ui, |ui| {
            drawings::drawings(ui, &mut o.ws, &mut o.view, &mut o.kept.drawings)
        }),
        "annotations" => panel(ui, &mut |ui| {
            annotations::annotations(ui, &mut o.ws, &mut o.view, &mut o.kept.annotations)
        }),
        "measures" => panel(ui, &mut |ui| {
            measures::measures(ui, &mut o.ws, &mut o.kept.measures)
        }),
        "assumptions" => panel(ui, &mut |ui| {
            assumptions::assumptions(ui, &mut o.ws, &mut o.view, &mut o.kept.assumptions)
        }),
        _ => {}
    }
}

/// `s` with a capital, as a heading is written.
pub(crate) fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// A feature's icon, as the tree draws it; none for one the model hasn't.
pub(crate) fn feature_icon(
    ws: &crate::core::workspace::Workspace,
    part: &str,
    id: &str,
) -> Option<Icon> {
    let f = ws.part(part)?.feature(id)?;
    let icon = crate::core::tree::type_icon(f.ty.as_deref()?, f.operation.as_deref(), None);
    crate::ui::toolbar::icon_of(icon)
}
