//! Running the registry's commands (`core::command`) against the window:
//! what each one's [`State`] reads, what [`run`] does, the choices a
//! submenu lists, and the keymap's presses ([`keys`]). The menus, the
//! toolbar, the context menus and the palette all come here, so a
//! command does the same thing however it is reached.

use crate::core::command::{self, Context, State};
use crate::core::keys::{Chord, Keymap};
use crate::ui::app::Opened;
use crate::ui::menu::Action;
use eframe::egui;
use ryucad::live::SelectMode;
use ryucad::view::StandardView;
use serde_json::json;

/// What the commands' availability reads now.
pub fn state(o: &mut Opened) -> State {
    let chosen_import = o.view.chosen.as_ref().is_some_and(|(p, f)| {
        o.ws.model
            .parts
            .get(p)
            .and_then(|p| p.feature(f))
            .is_some_and(|f| f.import.is_some())
    });
    State {
        selected: o.ws.myself().map_or(0, |m| m.selection.len()),
        chosen: o.view.chosen.is_some(),
        chosen_import,
        one_shown: o.ws.model.shown().len() == 1,
        back: o.ws.before().is_some(),
        assembly_shown: o.ws.shown_assembly().is_some(),
        planar_face: o.view.selected_face(&o.ws).is_some(),
        weighable: o.ws.mass_target().is_some(),
        comparing: o
            .ws
            .comparing
            .compare
            .as_ref()
            .map(|c| c.named().to_owned()),
        blink: o.ws.comparing.blink.clone(),
        edges: o.view.edges,
        xray: o.ws.model.xray,
        see_through: !o.view.glass(&o.ws).through.is_empty(),
        sketches: o.view.sketches,
        datums: o.view.datums,
        threads: o.view.threads,
        nav_cube: o.view.cube,
        triad: o.view.triad,
        origin: o.view.origin,
        follow_work: o.ws.follows_work(),
        measuring: o.ws.view.measure.on,
        points_only: o.ws.view.measure.points_only,
        rotating: o.ws.myself().is_some_and(|m| m.orbit_about.is_some()),
        selector: o.view.selector.is_some() || o.view.others.is_some(),
        sectioned: !o.ws.view.sections.planes.is_empty(),
        exploded: o.ws.assembly.explodes.shown.is_some(),
        motion_shown: o.ws.assembly.motions.shown.is_some(),
        filter: o.view.filter,
        scale: f64::from(crate::ui::app::scale_of(
            o.ws.session.settings.get("ui.scale").unwrap_or(&json!(1.0)),
        )),
        mode: o.ws.session.mode,
        annotations: o.view.annotations,
        assumptions: o.view.assumptions,
        open_assumptions: o.ws.annotations.open_assumptions().len(),
        flat: o.ws.model.flat_view.is_some(),
        flattenable: o.ws.flat_candidate(o.view.chosen.as_ref()).is_some(),
        movable: move_target(&o.ws, o.view.chosen.as_ref()),
        moving: o.ws.assembly.mover.is_some(),
        mating: o.ws.assembly.mating.is_some(),
        marking: o.ws.annotations.markup.as_ref().map(|m| m.tool),
    }
}

/// The assembly and instance a reference (an occurrence `<asm>/<path>`,
/// or one of its entities) is on, and whether it can move: `None` for a
/// reference into no shown assembly.
pub fn movable_of(
    ws: &crate::core::workspace::Workspace,
    reference: &str,
) -> Option<Result<(String, String), String>> {
    let asm = ws.shown_assembly()?;
    let rest = reference.strip_prefix(&asm)?.strip_prefix('/')?;
    let instance = rest.split('/').next().filter(|i| !i.is_empty())?;
    Some(ws.model.movable(&(asm.clone(), format!("{instance}/"))))
}

/// What Move acts on: the first selected entity's instance, else the
/// instance chosen in the tree, by its row or a whole-body pick (#753).
pub fn move_target(
    ws: &crate::core::workspace::Workspace,
    chosen: Option<&crate::core::model::BodyKey>,
) -> Option<Result<(String, String), String>> {
    let selected = ws
        .myself()
        .and_then(|m| m.selection.first().cloned())
        .and_then(|r| movable_of(ws, &r));
    if selected.is_some() {
        return selected;
    }
    let (part, feature) = chosen?;
    // A mate's or pattern's row isn't an instance.
    ws.model
        .parts
        .get(part)?
        .feature(feature)?
        .instance
        .as_ref()?;
    movable_of(ws, &format!("{part}/{feature}"))
}

/// One choice of a submenu command.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    /// What [`choose`] takes.
    pub key: String,
    pub label: String,
    /// Chosen now (a selectable label's state).
    pub on: bool,
    pub enabled: bool,
}

fn choice(key: impl Into<String>, label: impl Into<String>, on: bool) -> Choice {
    Choice {
        key: key.into(),
        label: label.into(),
        on,
        enabled: true,
    }
}

/// The choices a [`command::Kind::Choices`] command lists now.
pub fn choices(o: &Opened, id: &str) -> Vec<Choice> {
    match id {
        "view.panels" => crate::core::layout::TILES
            .iter()
            .filter(|(id, _)| *id != "viewport")
            .map(|(id, title)| choice(*id, *title, crate::ui::shell::is_open(&o.tiles, id)))
            .collect(),
        "file.open_recent" => o
            .recent
            .iter()
            .filter(|p| **p != o.ws.root)
            .map(|p| choice(p.display().to_string(), p.display().to_string(), false))
            .collect(),
        "view.named" => {
            o.ws.view
                .views
                .views
                .iter()
                .map(|v| Choice {
                    enabled: v.camera.is_ok(),
                    ..choice(&v.id, &v.id, false)
                })
                .collect()
        }
        "view.quality" => {
            let now = o.ws.session.settings.text("display.quality", "normal");
            ["coarse", "normal", "fine"]
                .iter()
                .map(|q| choice(*q, *q, now == *q))
                .collect()
        }
        "view.show" => {
            let focus = o.ws.model.focus.as_deref();
            let mut out = vec![choice(
                "",
                crate::core::model::WHOLE_PROJECT,
                focus.is_none(),
            )];
            out.extend(o.ws.model.parts.values().map(|p| {
                let label = if p.assembly {
                    format!("{} (assembly)", p.id)
                } else {
                    p.id.clone()
                };
                choice(&p.id, label, focus == Some(p.id.as_str()))
            }));
            out
        }
        "view.recent" => (o.ws.strip().recent.into_iter().enumerate())
            .map(|(i, b)| choice(i.to_string(), b.name, false))
            .collect(),
        "view.orbit_axis" => {
            let now = o.ws.orbit_about().cloned();
            let axis = |d: [f64; 3]| {
                now.as_ref()
                    .is_some_and(|a| a.reference.is_none() && a.axis == Some(d))
            };
            vec![
                choice("free", "Free", now.is_none()),
                choice("x", "X", axis([1.0, 0.0, 0.0])),
                choice("y", "Y", axis([0.0, 1.0, 0.0])),
                choice("z", "Z", axis([0.0, 0.0, 1.0])),
            ]
        }
        _ => Vec::new(),
    }
}

/// Runs a choice of a submenu command.
pub fn choose(o: &mut Opened, id: &str, key: &str) -> Option<Action> {
    match id {
        "file.open_recent" => return Some(Action::Open(Some(key.into()))),
        "view.named" => o.view.restore_view(&mut o.ws, key),
        "view.quality" => {
            if o.ws.session.settings.text("display.quality", "normal") != key {
                o.ws.set_config("display.quality", json!(key));
            }
        }
        "view.show" => {
            o.ws.open_part((!key.is_empty()).then(|| key.to_owned()), None)
        }
        "view.recent" => {
            if let Ok(i) = key.parse() {
                o.ws.open_recent(i);
            }
        }
        // A world axis through the middle of what the view shows.
        "view.orbit_axis" => {
            let axis = match key {
                "x" => Some([1.0, 0.0, 0.0]),
                "y" => Some([0.0, 1.0, 0.0]),
                "z" => Some([0.0, 0.0, 1.0]),
                _ => None,
            };
            let about = axis.and_then(|axis| {
                let (lo, hi) = o.view.bounds(&o.ws)?;
                let at = [0, 1, 2].map(|k| json!(format!("{} m", (lo[k] + hi[k]) / 2.0)));
                Some(ryucad::proto::OrbitArg::Free {
                    at,
                    axis: Some(axis),
                })
            });
            o.ws.rotate_about(about);
        }

        // A check per tile: closes an open one, opens a closed one at its
        // default place.
        "view.panels" => {
            if crate::ui::shell::is_open(&o.tiles, key) {
                crate::ui::shell::close(&mut o.tiles, key);
            } else {
                crate::ui::shell::open(&mut o.tiles, key);
            }
            o.layout_dirty = true;
        }
        _ => {}
    }
    None
}

/// Runs `id`: from a menu, the toolbar or a key with no `target`, from a
/// context menu with the reference of what was right-clicked. A command
/// that can't run now does nothing. Returns what it asks of the app.
pub fn run(o: &mut Opened, ctx: &egui::Context, id: &str, target: Option<&str>) -> Option<Action> {
    let s = state(o);
    if command::mode_allows(id, &s).is_err()
        || (command::enabled(id, &s).is_err() && target.is_none())
    {
        return None;
    }
    if let Some(v) = id.strip_prefix("view.").and_then(StandardView::named) {
        o.view.standard(&mut o.ws, v);
        return None;
    }
    let toggle = |o: &mut Opened, key: &str, on: bool| o.ws.set_config(key, json!(!on));
    // The viewport's keys, from the palette too.
    if o.view.nav.key(id) {
        o.view.moved(&mut o.ws);
        return None;
    }
    match id {
        "file.open" => return Some(Action::Open(None)),
        "file.import_step" => o.ws.exchange.import = Some(crate::core::step::Import::new()),
        "file.update_import" => {
            let file = o.view.chosen.as_ref().and_then(|(p, f)| {
                Some(
                    o.ws.model
                        .parts
                        .get(p)?
                        .feature(f)?
                        .import
                        .as_ref()?
                        .file
                        .clone(),
                )
            });
            if let Some(f) = file {
                o.ws.exchange.import = Some(crate::core::step::Import::update(&f));
            }
        }
        "file.export" => {
            if let [one] = o.ws.model.shown().as_slice() {
                let one = one.to_string();
                o.ws.open_export(&one);
            }
        }
        "file.close" => return Some(Action::Close),
        "file.quit" => return Some(Action::Quit),
        "edit.undo" => o.ws.undo(None),
        "edit.redo" => o.ws.redo(None),
        "edit.copy_reference" => {
            let text = match target {
                Some(t) => t.to_owned(),
                None => {
                    o.ws.myself()
                        .map(|m| m.selection.join("\n"))
                        .unwrap_or_default()
                }
            };
            ctx.copy_text(text);
        }
        // An import's row: `<part>/<feature>`, the feature founding the
        // solid, as `<part>/<solid>` is.
        "import.to_solid" | "import.to_reference" => {
            if let Some((part, feature)) = target.and_then(|t| t.split_once('/')) {
                o.ws.convert_import(part, feature, id == "import.to_reference");
            }
        }
        "edit.select" => {
            if let Some(t) = target {
                o.ws.select(vec![t.to_owned()], SelectMode::Replace);
            }
        }
        // Everything along the ray where the menu was opened.
        "edit.select_other" => o.view.select_other(&o.ws),
        // The faces of the hole a face is in, or of every hole its
        // feature makes, patterns' and mirrors' too.
        "edit.select_hole" => {
            if let Some(t) = target
                && let Some(h) = crate::core::threads::hole(&o.ws.model, t)
            {
                let faces = h.faces.clone();
                o.ws.select(faces, SelectMode::Replace);
            }
        }
        "edit.select_siblings" => {
            if let Some(t) = target {
                let faces = crate::core::threads::siblings(&o.ws.model, t);
                if !faces.is_empty() {
                    o.ws.select(faces, SelectMode::Replace);
                }
            }
        }
        "select.faces" => o.view.filter.faces = !o.view.filter.faces,
        "select.edges" => o.view.filter.edges = !o.view.filter.edges,
        "select.vertices" => o.view.filter.vertices = !o.view.filter.vertices,
        "select.bodies" => o.view.filter.bodies = !o.view.filter.bodies,
        "select.sketches" => o.view.filter.sketches = !o.view.filter.sketches,
        "select.datums" => o.view.filter.datums = !o.view.filter.datums,
        // Esc closes Select other's list or the view selector first, then
        // leaves the Measure tool, then clears the selection and the
        // tree's choice with it.
        "edit.clear_selection" => {
            // The Markup bar: the mark under way goes, then the tool.
            if let Some(m) = o.ws.annotations.markup.as_mut() {
                if !m.escape() {
                    o.ws.cancel_markup();
                }
            } else if o
                .ws
                .assembly
                .mover
                .as_ref()
                .is_some_and(|m| m.grip.is_some())
            {
                o.ws.clear_move();
            } else if o.ws.assembly.mover.is_some() {
                o.ws.cancel_move();
            } else if o.ws.assembly.mating.is_some() {
                o.ws.close_mate();
            } else if o.view.others.is_some() {
                o.view.others = None;
            } else if o.view.selector.is_some() {
                o.view.selector = None;
            } else if o.ws.view.measure.on {
                // The picks first, then the tool.
                if o.ws.view.measure.escape() {
                    o.ws.measure_hide();
                } else {
                    o.ws.measure_off();
                }
            } else if o.ws.myself().is_some_and(|m| m.orbit_about.is_some()) {
                // A rotation centre or axis goes before the selection.
                o.ws.rotate_about(None);
            } else {
                if o.ws.myself().is_some_and(|m| !m.selection.is_empty()) {
                    o.ws.select(Vec::new(), SelectMode::Replace);
                }
                o.view.unchoose(&mut o.ws);
            }
        }
        "edit.preferences" => {
            o.dialogs.preferences = true;
            o.ws.read_cache();
        }
        // A right-clicked face, else the selected one.
        "view.normal_to" => match target {
            Some(face) => o.ws.look_normal_to(face),
            None => o.view.normal_to(&mut o.ws),
        },
        // At the pointer over the viewport, else its middle; again closes it.
        "view.selector" => {
            let at = ctx.input(|i| i.pointer.latest_pos());
            let at = at.filter(|p| o.view.rect.contains(*p));
            o.view.toggle_selector(at.unwrap_or(o.view.rect.center()));
        }
        "view.fit" => o.view.fit(&mut o.ws, None),
        "view.fit_selection" => {
            let selection =
                o.ws.myself()
                    .map(|m| m.selection.clone())
                    .unwrap_or_default();
            o.view.fit_entities(&mut o.ws, &selection);
        }
        "view.xray" => o.ws.set_xray(!o.ws.model.xray),
        "view.edges" => toggle(o, "display.edges", o.view.edges),
        "view.sketches" => toggle(o, "display.sketches", o.view.sketches),
        "view.datums" => toggle(o, "display.datums", o.view.datums),
        "view.threads" => toggle(o, "display.threads", o.view.threads),
        // A sheet metal solid laid flat where its fixed flange lies, or
        // folded again.
        "view.flat" => {
            let solid = match o.ws.model.flat_view {
                Some(_) => None,
                None => o.ws.flat_candidate(o.view.chosen.as_ref()),
            };
            o.ws.show_flat_view(solid);
        }
        "view.nav_cube" => toggle(o, "display.nav_cube", o.view.cube),
        "view.triad" => toggle(o, "display.triad", o.view.triad),
        "view.origin" => toggle(o, "display.origin", o.view.origin),
        "view.follow_work" => {
            let on = o.ws.follows_work();
            toggle(o, "view.follow_work", on);
        }
        // A row's bodies: an occurrence's, a feature's solid (or what an
        // instance or a sketch frames), else every solid of a part.
        "view.fit_row" => {
            if let Some(t) = target {
                let m = &o.ws.model;
                let mut bodies = m.occurrence_bodies(t);
                if bodies.is_empty() {
                    bodies = match t.split_once('/') {
                        Some((p, f)) => m.framed(&(p.to_owned(), f.to_owned())),
                        None => m.parts.get(t).map_or(Vec::new(), |p| {
                            p.solids
                                .iter()
                                .flat_map(|s| m.framed(&(p.id.clone(), s.id.clone())))
                                .collect()
                        }),
                    };
                }
                o.view.fit_all(&mut o.ws, &bodies);
            }
        }
        // The part a part's row is, or an instance's row places.
        "view.show_row" => {
            let way = o.view.way.take();
            if let Some(t) = target
                && let Some(part) = o.ws.model.part_of_row(t)
            {
                let came = way.or_else(|| o.ws.way_of_row(t));
                o.ws.open_part(Some(part), came);
            }
        }
        "view.go_back" => o.ws.go_back(),
        "view.whole_project" => {
            o.ws.open_part(None, None);
        }
        // The whole tree, or a row (by its id) and what is under it.
        "tree.expand_all" | "tree.collapse_all" | "tree.expand_below" | "tree.collapse_below" => {
            let of = target.filter(|_| command::below(id));
            if command::below(id) && of.is_none() {
                return None;
            }
            let (rows, whole) = crate::ui::tiles::tree::rows(&o.ws);
            if id.starts_with("tree.expand") {
                let left = o.view.tree.expand(&rows, of, whole);
                o.view.tree_note = (left > 0).then(|| {
                    format!(
                        "{left} part{} not loaded {} left closed: open {} to load {}",
                        if left == 1 { "" } else { "s" },
                        if left == 1 { "was" } else { "were" },
                        if left == 1 { "its row" } else { "their rows" },
                        if left == 1 { "it" } else { "them" },
                    )
                });
            } else {
                o.view.tree.collapse(&rows, of);
                o.view.tree_note = None;
            }
        }
        "view.close_tile" => {
            if let Some(t) = target {
                crate::ui::shell::close(&mut o.tiles, t);
                o.layout_dirty = true;
            }
        }
        "view.hide_picked" => {
            if let Some(t) = target {
                o.ws.set_visibility(vec![t.to_owned()], Vec::new(), Vec::new(), false);
            }
        }
        "view.isolate" => {
            if let Some(t) = target {
                o.ws.set_visibility(Vec::new(), Vec::new(), vec![t.to_owned()], false);
            }
        }
        "view.see_through" | "view.make_solid" => {
            if let Some(t) = target {
                o.ws.set_see_through(t, id == "view.make_solid");
            }
        }
        "view.all_solid" => o.ws.make_all_solid(),
        "view.show_all" => {
            o.ws.set_visibility(Vec::new(), Vec::new(), Vec::new(), true)
        }
        "view.compare_head" => o.ws.set_compare(Some("HEAD".to_owned())),
        "view.compare_with" => o.compare_with = Some(String::new()),
        "view.compare_stop" => o.ws.set_compare(None),
        "view.compare_swap" => o.ws.swap_compare(),
        "view.compare_only_rev" => o.ws.compare_only(crate::core::compare::Front::Rev),
        "view.compare_only_working" => o.ws.compare_only(crate::core::compare::Front::Working),
        "measure.points" => {
            o.ws.view.measure.points_only = !o.ws.view.measure.points_only;
        }
        "measure.tool" => {
            if o.ws.view.measure.on {
                o.ws.measure_off();
            } else {
                o.ws.view.measure.set(true);
            }
        }
        "measure.mass" => {
            if let Some(of) = o.ws.mass_target() {
                o.ws.weigh(&of);
                o.dialogs.mass = true;
            }
        }
        "appearance.edit" => o.ws.open_appearance(),
        "deps.show" => {
            crate::ui::shell::open(&mut o.tiles, "deps");
            o.layout_dirty = true;
        }
        "deps.place" => o.ws.open_picker(),
        "params.equations" => {
            crate::ui::shell::open(&mut o.tiles, "equations");
            o.layout_dirty = true;
        }
        "mode.view" => o.ws.set_mode(crate::core::modes::Mode::View),
        "mode.annotate" => o.ws.set_mode(crate::core::modes::Mode::Annotate),
        "mode.edit" => o.ws.set_mode(crate::core::modes::Mode::Edit),
        "annotations.show" => {
            crate::ui::shell::open(&mut o.tiles, "annotations");
            o.layout_dirty = true;
        }
        "view.annotations" => toggle(o, "display.annotations", o.view.annotations),
        "annotations.assumptions" => {
            crate::ui::shell::open(&mut o.tiles, "assumptions");
            o.layout_dirty = true;
        }
        "measures.show" => {
            crate::ui::shell::open(&mut o.tiles, "measures");
            o.layout_dirty = true;
        }
        "view.assumptions" => toggle(o, "display.assumptions", o.view.assumptions),
        // Walk the open marks, oldest first, each shown in turn.
        "assumption.next" | "assumption.previous" => {
            let step = if id == "assumption.next" { 1 } else { -1 };
            if let Some(mark) = o.ws.annotations.walk(step) {
                o.view.show_assumption(&mut o.ws, &mark);
            }
        }
        "annotation.add" | "annotation.here" => o.view.compose(&mut o.ws, id, target),
        "edit.move" if o.ws.assembly.mover.is_some() && target.is_none() => o.ws.cancel_move(),
        // On the shown assembly, from what was right-clicked: an instance's
        // row, or an occurrence's entity (the first pick, too).
        // Markup (design 423): the bar opens on the shown model, locking
        // the camera where it is; again, it closes and its marks go.
        "annotation.markup" if o.ws.annotations.markup.is_some() => o.ws.cancel_markup(),
        "annotation.markup" => {
            o.view.settle(&mut o.ws);
            let camera = o.view.nav.camera.clone();
            if let Err(why) = o.ws.open_markup(camera) {
                o.ws.assembly.drag_note = Some(why);
            }
        }
        "markup.undo" => {
            if let Some(m) = o.ws.annotations.markup.as_mut() {
                m.undo();
            }
        }
        "markup.post" => o.ws.post_markup(),
        id if id.starts_with("markup.") => {
            if let (Some(m), Some(t)) = (
                o.ws.annotations.markup.as_mut(),
                crate::core::markup::Tool::of_command(id),
            ) {
                m.choose(t);
            }
        }
        "edit.mate" => {
            if let Some(asm) = o.ws.shown_assembly() {
                let rest = target.and_then(|t| t.strip_prefix(&asm)?.strip_prefix('/'));
                let instance = rest
                    .and_then(|r| r.split('/').next())
                    .filter(|i| !i.is_empty());
                o.ws.open_mate(&asm, instance);
                if let Some(t) = target.filter(|t| t.split('/').count() > 3) {
                    o.ws.mate_pick(t).ok();
                }
            }
        }
        "edit.move" => {
            let movable = match target {
                Some(t) => movable_of(&o.ws, t),
                None => state(o).movable,
            };
            match movable {
                Some(Ok((part, instance))) => {
                    if let Err(why) = o.ws.start_move(&part, &instance) {
                        o.ws.assembly.drag_note = Some(why);
                    }
                }
                Some(Err(why)) => o.ws.assembly.drag_note = Some(why),
                None => {}
            }
        }
        "measure.clearance" => {
            o.ws.check_clearance();
            o.dialogs.clearance = true;
        }
        // The tiles open where they live; the planes show their handles.
        "section.edit" => {
            o.ws.view.sections.handles = true;
            crate::ui::shell::open(&mut o.tiles, "section");
            o.layout_dirty = true;
        }
        "section.clear" => o.ws.set_sections(Vec::new()),
        "explode.edit" => {
            crate::ui::shell::open(&mut o.tiles, "explode");
            o.layout_dirty = true;
        }
        "explode.collapse" => o.ws.show_explode(None, None, true),
        "motion.edit" => {
            crate::ui::shell::open(&mut o.tiles, "motion");
            o.layout_dirty = true;
        }
        "motion.stop" => o.ws.show_motion(None, None, None, true),
        "drawing.show" => {
            o.ws.show_drawings(None);
            crate::ui::shell::open(&mut o.tiles, "drawings");
            o.layout_dirty = true;
        }
        "tools.interference" => {
            o.ws.check_interference();
            o.dialogs.interference = true;
        }
        "view.scale_up" | "view.scale_down" => {
            let now = state(o).scale;
            let next = command::scale_step(now, id == "view.scale_up");
            o.ws.set_config("ui.scale", json!(next));
        }
        "view.scale_reset" => o.ws.set_config("ui.scale", json!(1.0)),
        "view.next_tile" | "view.previous_tile" => {
            if o.focus.step(id == "view.previous_tile").is_some() {
                // The keyboard leaves whatever widget had it.
                ctx.memory_mut(|m| {
                    if let Some(w) = m.focused() {
                        m.surrender_focus(w);
                    }
                });
            }
        }
        "view.reset_layout" => {
            o.tiles = crate::ui::shell::tree(&crate::core::layout::default());
            o.ws.set_config("ui.layout", json!({}));
            o.layout_dirty = false;
        }
        // Mod+K again closes it.
        "palette.open" => {
            o.palette = match o.palette {
                Some(_) => None,
                None => Some(crate::ui::palette::Palette::default()),
            };
        }
        "project.switch_branch" => {
            o.ws.load_branches();
            o.palette = Some(crate::ui::palette::Palette::with_query(
                crate::core::palette::BRANCHES,
            ));
        }
        "project.settings" => o.dialogs.settings = true,
        "project.doctor" => {
            o.dialogs.doctor = true;
            o.ws.diagnose();
        }
        "help.shortcuts" => crate::ui::shell::open(&mut o.tiles, "shortcuts"),
        // The tree's search takes the keyboard, the tree opened if closed.
        "tree.find" => {
            if !crate::ui::shell::is_open(&o.tiles, "tree") {
                crate::ui::shell::open(&mut o.tiles, "tree");
                o.layout_dirty = true;
            }
            o.view.tree_find = true;
        }
        // Find in tree (#1272): the deepest instance the entity is in,
        // selected so tree and viewport agree, its row sought in the tree
        // (opened, scrolled to, given the keyboard); a part's own entity
        // goes to the feature that made it.
        "tree.reveal_pick" => {
            if let Some(t) = target {
                let path = match o.ws.model.occurrence_path(t) {
                    Some((asm, path)) => {
                        let occ = format!("{asm}/{path}");
                        o.ws.select(vec![occ.clone()], SelectMode::Replace);
                        occ
                    }
                    None => t.split('/').take(2).collect::<Vec<_>>().join("/"),
                };
                o.view.tree_seek = Some((path, ctx.input(|i| i.time)));
                if !crate::ui::shell::is_open(&o.tiles, "tree") {
                    crate::ui::shell::open(&mut o.tiles, "tree");
                    o.layout_dirty = true;
                }
            }
        }
        // Rotate about (#1275): the entity right-clicked.
        "view.rotate_about" => {
            if let Some(t) = target {
                o.ws.rotate_about(Some(ryucad::proto::OrbitArg::Entity(t.to_owned())));
            }
        }
        "help.agents" => o.dialogs.agents = true,
        "help.about" => o.dialogs.about = true,
        _ => {}
    }
    None
}

/// Whether this OS's Mod is Cmd.
pub fn mac(ctx: &egui::Context) -> bool {
    ctx.os() == egui::os::OperatingSystem::Mac
}

/// What the window's commands look like this frame, for the menus drawn
/// where only the workspace and the view are at hand (the tree's and the
/// viewport's context menus): their availability and their keys' text.
#[derive(Clone, Debug, Default)]
pub struct Shown {
    pub state: State,
    pub keys: std::collections::HashMap<&'static str, String>,
}

/// This frame's [`Shown`].
pub fn shown(o: &mut Opened, ctx: &egui::Context) -> Shown {
    let keys = command::COMMANDS
        .iter()
        .filter_map(|c| Some((c.id, keys_text(ctx, &o.keymap, c.id)?)))
        .collect();
    Shown {
        state: state(o),
        keys,
    }
}

/// The keys `id` has, as this OS writes them (`Ctrl+Shift+Z`, `⇧⌘Z`).
pub fn keys_text(ctx: &egui::Context, keymap: &Keymap, id: &str) -> Option<String> {
    let mac = mac(ctx);
    let mut texts: Vec<String> = Vec::new();
    for c in keymap.chords(id) {
        let t = ctx.format_shortcut(&c.shortcut(mac));
        if !texts.contains(&t) {
            texts.push(t);
        }
    }
    (!texts.is_empty()).then(|| texts.join(", "))
}

/// The window's keys this frame: each command's chords, the most
/// modified first (so Mod+Shift+Z is redo before Mod+Z is undo). A text
/// field keeps its keys but for commands that fire in text; Esc is a
/// menu's or popup's while one is open (`popup_open`: whether one was
/// when the frame began, since the menus have closed it by now). The
/// viewport's commands are the view's (`View::take_keys`).
pub fn keys(o: &mut Opened, ctx: &egui::Context, popup_open: bool) -> Option<Action> {
    // A chord being pressed for the Shortcuts tile is its, not a command.
    if o.shortcuts.capturing.is_some() {
        return None;
    }
    let mac = mac(ctx);
    // The tree's rows keep the keyboard for unmodified keys only (arrows,
    // Enter, Space, letters); a text field, or any other widget, for all.
    let focused = ctx.memory(|m| m.focused());
    let rows = focused.is_some() && focused == o.view.tree_focus;
    let typing = o.typing || (focused.is_some() && !rows);
    let popup = popup_open || egui::Popup::is_any_open(ctx);
    let mut binds: Vec<(&'static str, Chord)> = o
        .keymap
        .all()
        .flat_map(|(id, chords)| chords.iter().map(move |c| (id, *c)))
        .filter(|(id, _)| command::get(id).is_some_and(|c| c.scope == command::Scope::Window))
        .collect();
    let weight = |c: &Chord| {
        [c.command, c.ctrl, c.alt, c.shift]
            .iter()
            .filter(|m| **m)
            .count()
    };
    binds.sort_by_key(|(_, c)| std::cmp::Reverse(weight(c)));
    for (id, chord) in binds {
        let c = command::get(id).expect("bound commands are registered");
        let plain = weight(&chord) == 0;
        if ((typing || (rows && plain)) && !c.in_text) || (chord.key == egui::Key::Escape && popup)
        {
            continue;
        }
        // The palette has the keyboard while it is open (egui lets go of
        // a field's focus on Esc before anyone sees the key): only its own
        // keys, which close it.
        if o.palette.is_some() && id != "palette.open" {
            continue;
        }
        // A key whose command can't run now is left for someone else.
        if command::enabled(id, &state(o)).is_err() {
            continue;
        }
        let s = chord.shortcut(mac);
        if ctx.input_mut(|i| crate::core::keymap::consume(i, &s))
            && let Some(a) = run(o, ctx, id, None)
        {
            return Some(a);
        }
    }
    None
}

/// A context menu's entries for `what` (`target`, the reference
/// right-clicked; `import`, for an import's rows, whether it is a
/// reference): returns the command chosen, for the window to run with it
/// once the frame is drawn.
pub fn context_menu(
    ui: &mut egui::Ui,
    shown: &Shown,
    what: Context,
    target: Option<&str>,
    import: Option<bool>,
) -> Option<(&'static str, Option<String>)> {
    context_menu_where(ui, shown, what, target, import, |_| true)
}

/// [`context_menu`] listing only the commands `offer` keeps: a tree row
/// with nothing under it offers no Expand below.
pub fn context_menu_where(
    ui: &mut egui::Ui,
    shown: &Shown,
    what: Context,
    target: Option<&str>,
    import: Option<bool>,
    offer: impl Fn(&str) -> bool,
) -> Option<(&'static str, Option<String>)> {
    let mut chosen = None;
    for c in command::context(what).filter(|c| {
        command::offered(c.id, import) && command::listed(c.id, &shown.state) && offer(c.id)
    }) {
        let mut b = egui::Button::new(c.title);
        if let Some(k) = shown.keys.get(c.id) {
            b = b.shortcut_text(k.as_str());
        }
        let enabled = match target {
            Some(t) => {
                command::mode_allows(c.id, &shown.state).and_then(|()| command::enabled_on(c.id, t))
            }
            None => command::enabled(c.id, &shown.state),
        };
        let r = ui.add_enabled(enabled.is_ok(), b);
        let r = match enabled {
            Err(why) => r.on_disabled_hover_text(why),
            Ok(()) => r,
        };
        if r.clicked() {
            chosen = Some((c.id, target.map(str::to_owned)));
            ui.close();
        }
    }
    chosen
}
