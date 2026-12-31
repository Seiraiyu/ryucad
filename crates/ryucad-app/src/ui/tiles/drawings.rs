//! The Drawings tile (design 417, The app): the shown part's drawings, a
//! chosen sheet drawn with egui's painter from `drawing.get --items`
//! (curves cut at the screen's chord, text as Inter), pan, zoom and Fit;
//! a click picks a curve's entity (Copy reference, Show in model) or an
//! annotation (its form, for a dimension); a drag moves a view or an
//! annotation in Direct edit, written once when let go; the findings are
//! listed under the sheet, each with Show. Nothing here adds a view or a
//! dimension: those are an agent's.

use crate::core::drawings::{Camera, Finding, Pick, Tile};
use crate::core::workspace::Workspace;
use crate::ui::form;
use crate::ui::icon::Icon;
use crate::ui::modes::allowed;
use crate::ui::view::View;
use eframe::egui::{self, Color32, Pos2, Rect, Sense};
use ryu_app::panel;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use ryu_app::sheet::paint;

/// The findings' lines, kept while they stay the same.
pub type Lines = Kept<Vec<Finding>>;

/// How far a click reaches, in screen points.
const REACH: f64 = 6.0;

/// The drag under way: what it moves and where it started, in sheet mm.
#[derive(Clone, Debug)]
struct Dragging {
    pick: Pick,
    from: [f64; 2],
}

/// The accent in a shade seen on white paper: a selection's own text
/// colour isn't, in high contrast.
fn on_paper(ui: &egui::Ui) -> Color32 {
    use ryu_app::style::{ON_BACKGROUND, held, palette, rgb};
    held(rgb(palette(ui).accent), Color32::WHITE, ON_BACKGROUND)
}

pub fn drawings(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View, kept: &mut Lines) {
    ws.show_drawings(None);
    let Some(part) = ws.drawings.part.clone() else {
        panel::empty(
            ui,
            Icon::DRAWING,
            "No part shown",
            "Show a part (View > Show) to see its drawings.",
            None,
            |_| {},
        );
        return;
    };
    let list = ws.drawings.list.clone();
    let Some(list) = list else {
        ui.spinner();
        return;
    };
    if list.entries.is_empty() {
        let line = format!("ryucad drawing create {part} main --views standard");
        panel::empty(
            ui,
            Icon::DRAWING,
            &format!("{part} has no drawings"),
            "An agent makes them; they are drawn here.",
            Some(&line),
            |_| {},
        );
        return;
    }
    header(ui, ws, &list);
    let Some(sheet) = ws.drawings.sheet.clone() else {
        if let Some(e) = &ws.drawings.error {
            form::error(ui, e);
        } else {
            ui.spinner();
        }
        return;
    };
    // The sheet takes what the findings and the chosen thing's lines
    // leave.
    let below = 260.0_f32.min(ui.available_height() * 0.45);
    let size = egui::vec2(
        ui.available_width(),
        (ui.available_height() - below).max(120.0),
    );
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Drawing sheet"));
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let mut cam = ws
        .drawings
        .camera
        .unwrap_or_else(|| Camera::fit(sheet.paper, px));
    let to_sheet = |cam: &Camera, p: Pos2| {
        cam.to_sheet(
            [f64::from(p.x - rect.left()), f64::from(p.y - rect.top())],
            px,
        )
    };
    // Zoom at the pointer, pan with the middle or right button.
    ryu_app::canvas::navigate(ui, &r, rect, &mut cam);
    // A left drag moves what it starts on, in Direct edit; on nothing it
    // pans.
    let id = ui.scope_id().with("drawing drag");
    let mut dragging: Option<Dragging> = ui.data(|d| d.get_temp(id));
    let reach = REACH / cam.zoom;
    // From where the button went down: egui starts a drag only once the
    // pointer has moved past its threshold.
    if r.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ui
            .input(|i| i.pointer.press_origin())
            .or_else(|| r.interact_pointer_pos())
    {
        let at = to_sheet(&cam, p);
        dragging =
            crate::core::drawings::pick(&sheet, at, reach).map(|pick| Dragging { pick, from: at });
    }
    let mut moved = [0.0, 0.0];
    if let Some(d) = &dragging
        && let Some(p) = ui.input(|i| i.pointer.interact_pos())
    {
        let at = to_sheet(&cam, p);
        moved = [at[0] - d.from[0], at[1] - d.from[1]];
    } else if r.dragged_by(egui::PointerButton::Primary) {
        let d = r.drag_delta();
        cam.pan([f64::from(d.x), f64::from(d.y)]);
    }
    let gate = ws.control("drawing.edit");
    if r.drag_stopped()
        && let Some(d) = dragging.take()
    {
        match gate {
            crate::core::modes::Gate::Refuse(why) => ws.drawings.note = Some(why.to_owned()),
            _ => ws.drag_drawing(&d.pick, moved),
        }
        moved = [0.0, 0.0];
    }
    ui.data_mut(|m| {
        if let Some(d) = &dragging {
            m.insert_temp(id, d.clone());
        } else {
            m.remove::<Dragging>(id);
        }
    });
    if r.clicked()
        && let Some(p) = r.interact_pointer_pos()
    {
        let pick = crate::core::drawings::pick(&sheet, to_sheet(&cam, p), reach);
        ws.drawings.choose(pick);
    }
    if r.double_clicked() {
        cam = Camera::fit(sheet.paper, px);
    }
    ws.drawings.camera = Some(cam);
    // What moves with the drag, and what is chosen.
    let held = dragging.as_ref().and_then(|d| items_of(&sheet, &d.pick));
    let chosen = ws.drawings.selected.as_ref().and_then(|p| match p {
        Pick::Entity { entity, view } => Some(
            sheet
                .view(view)
                .map(|v| v.items.clone())
                .into_iter()
                .flatten()
                .filter(|i| sheet.entities.get(i) == Some(entity))
                .collect::<Vec<usize>>(),
        ),
        p => items_of(&sheet, p).map(|r| r.collect()),
    });
    let accent = on_paper(ui);
    let painter = ui.painter_at(rect);
    let screen = |p: [f64; 2], off: [f64; 2]| {
        let q = cam.to_screen([p[0] + off[0], p[1] + off[1]], px);
        Pos2::new(rect.left() + q[0] as f32, rect.top() + q[1] as f32)
    };
    // The paper, on the viewport's grey.
    painter.rect_filled(rect, 0.0, Color32::from_gray(128));
    painter.rect_filled(
        Rect::from_two_pos(screen([0.0, 0.0], [0.0; 2]), screen(sheet.paper, [0.0; 2])),
        0.0,
        Color32::WHITE,
    );
    let chord = cam.chord();
    for (i, it) in sheet.items.iter().enumerate() {
        let off = if held.as_ref().is_some_and(|h| h.contains(&i)) {
            moved
        } else {
            [0.0, 0.0]
        };
        let picked = chosen.as_ref().is_some_and(|c| c.contains(&i));
        paint(
            &painter,
            it,
            chord,
            cam.zoom,
            &|p| screen(p, off),
            picked.then_some(accent),
        );
    }
    if let Some(n) = &ws.drawings.note {
        form::words(ui, &[(Tone::Warning, n.clone())]);
    }
    if let Some(e) = &ws.drawings.error {
        form::error(ui, e);
    }
    egui::ScrollArea::vertical()
        .id_salt("drawing below")
        .auto_shrink(false)
        .show(ui, |ui| {
            chosen_ui(ui, ws, view);
            findings_ui(ui, &mut ws.drawings, px, kept);
        });
}

/// The drawing and sheet choosers, Fit, and the sheet's score.
fn header(ui: &mut egui::Ui, ws: &mut Workspace, list: &crate::core::drawings::List) {
    let chosen = ws.drawings.first_choice();
    let mut choose = None;
    let entry = |d: &str| list.entries.iter().find(|e| e.drawing == d);
    let title = |e: &crate::core::drawings::Entry| match &e.error {
        Some(_) => format!("{} (doesn't read)", e.drawing),
        None => format!("{} ({})", e.drawing, e.name),
    };
    let controls = |ui: &mut egui::Ui| {
        let label = ui.label("Drawing");
        let mut now = chosen.as_ref().map_or(String::new(), |(d, _)| d.clone());
        egui::ComboBox::from_id_salt("drawing choice")
            .selected_text(entry(&now).map_or(now.clone(), title))
            .show_ui(ui, |ui| {
                for e in &list.entries {
                    let r = ui.selectable_value(&mut now, e.drawing.clone(), title(e));
                    if r.clicked()
                        && let Some((k, _)) = e.sheets.first()
                    {
                        choose = Some((e.drawing.clone(), k.clone()));
                    }
                }
            })
            .response
            .labelled_by(label.id);
        if let Some((d, k)) = &chosen
            && let Some(e) = entry(d)
        {
            let label = ui.label("Sheet");
            let mut now = k.clone();
            egui::ComboBox::from_id_salt("drawing sheet")
                .selected_text(k)
                .show_ui(ui, |ui| {
                    for (s, name) in &e.sheets {
                        let text = format!("{s} ({name})");
                        if ui.selectable_value(&mut now, s.clone(), text).clicked() {
                            choose = Some((d.clone(), s.clone()));
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        }
        if ui.button("Fit sheet").clicked() {
            ws.drawings.camera = None;
        }
        if let Some(s) = &ws.drawings.sheet
            && let Some(score) = s.score
        {
            ui.weak(format!("score {score}"));
        }
        if ws.drawings.loading || ws.drawings.writing() {
            ui.spinner();
        }
    };
    panel::section(ui, |ui| ui.horizontal_wrapped(controls));
    if let Some((d, k)) = choose {
        ws.choose_drawing(&d, &k);
    }
}

/// The items a pick moves or paints: a view's or an annotation's.
fn items_of(sheet: &crate::core::drawings::Sheet, pick: &Pick) -> Option<std::ops::Range<usize>> {
    match pick {
        Pick::View(v) | Pick::Entity { view: v, .. } => sheet.view(v).map(|v| v.items.clone()),
        Pick::Annotation(a) => sheet.note(a).map(|n| n.items.clone()),
    }
}

/// What was clicked: an entity with Copy reference and Show in model, an
/// annotation with its text, or a dimension's form (plain text where the
/// mode doesn't let this window write).
fn chosen_ui(ui: &mut egui::Ui, ws: &mut Workspace, view: &mut View) {
    let Some(pick) = ws.drawings.selected.clone() else {
        return;
    };
    match &pick {
        Pick::Entity { entity, view: v } => {
            panel::strip(ui, None, entity, &format!("in {v}"));
            panel::buttons(ui, |ui| {
                if ui.button("Copy reference").clicked() {
                    ui.ctx().copy_text(entity.clone());
                }
                if ui.button("Show in model").clicked() {
                    ws.select(vec![entity.clone()], ryucad::live::SelectMode::Replace);
                    view.fit_entities(ws, std::slice::from_ref(entity));
                    // #867: the viewport comes forward; Drawings opens in
                    // its tab group, so the fit was out of sight.
                    ws.wants_tile = Some("viewport");
                }
            });
        }
        Pick::View(v) => {
            let of = ws.drawings.sheet.as_ref().and_then(|s| s.view(v));
            let kind = of.map_or(String::new(), |w| w.kind.clone());
            panel::strip(ui, None, &format!("View {v}"), &kind);
        }
        Pick::Annotation(a) => {
            let note = ws.drawings.sheet.as_ref().and_then(|s| s.note(a)).cloned();
            if let Some(n) = &note {
                let title = format!("{} {}", n.kind, n.annotation);
                panel::strip(ui, None, &title, &n.text);
                let wrong: Vec<_> = n.error.iter().map(|e| (Tone::Bad, e.clone())).collect();
                form::words(ui, &wrong);
            }
            dimension(ui, ws);
        }
    }
}

/// The chosen dimension's form.
fn dimension(ui: &mut egui::Ui, ws: &mut Workspace) {
    let gate = ws.control("drawing.edit");
    let edit = allowed(&gate);
    let saving = ws.drawings.writing();
    let Some(f) = &mut ws.drawings.form else {
        return;
    };
    let keys = form::pairs(ui, ("dimension form", &f.annotation), edit, |rows| {
        rows.text("Text", &mut f.text);
        rows.choice("Tolerance", &mut f.tolerance);
        let kind = match edit {
            true => &f.tolerance.chosen,
            false => &f.tolerance.read,
        };
        if !["none", "basic", "reference"].contains(&kind.as_str()) {
            rows.text("Tolerance value", &mut f.value);
        }
        rows.text("Precision", &mut f.precision);
    });
    let dirty = f.dirty();
    let names = ("Apply to dimension", "Revert dimension");
    let foot = form::acts(ui, dirty, saving, names, "Enter in a field", &gate);
    if foot.revert || keys.revert {
        f.revert();
    } else if (foot.apply || (keys.apply && dirty)) && edit {
        ws.save_drawing_dimension();
    }
}

/// The sheet's findings: a row picked is written in full below, and its
/// eye chooses and frames the view or annotation it names.
fn findings_ui(ui: &mut egui::Ui, t: &mut Tile, px: [f64; 2], kept: &mut Lines) {
    let Some(sheet) = &t.sheet else {
        return;
    };
    let all = &sheet.findings;
    panel::strip(ui, None, "Findings", &all.len().to_string());
    if all.is_empty() {
        form::words(
            ui,
            &[(Tone::Weak, "Nothing to see to on this sheet".into())],
        );
        return;
    }
    kept.keep(all.clone(), || {
        (all.iter())
            .map(|f| {
                let tone = match f.severity.as_str() {
                    "error" => Tone::Bad,
                    _ => Tone::Warning,
                };
                let mut l = Line::new([Cell::from(&*f.code), Cell::from(&*f.message)]);
                l.mark = Some((tone, f.severity.clone()));
                l
            })
            .collect()
    });
    let chosen = (t.finding.as_ref()).and_then(|f| all.iter().position(|x| x == f));
    let shown = |k: usize| chosen == Some(k) && t.selected.is_some() && t.selected == all[k].pick();
    let name = |k: usize| {
        let on = if shown(k) { "Stop showing" } else { "Show" };
        let at = all[k].annotation.as_ref().or(all[k].view.as_ref());
        format!("{on} {}", at.map_or("", |a| a.as_str()))
    };
    let actions = [Action {
        icon: Icon::EYE,
        name: &name,
        note: "What this finding is about, on the sheet",
    }];
    let acts = |k: usize, _: usize| match all[k].pick() {
        None => Act::No,
        Some(_) if shown(k) => Act::On(Icon::EYE),
        Some(_) => Act::Do(Icon::EYE),
    };
    let columns = [
        Column::new("What", Kind::Text),
        Column::new("Message", Kind::Name),
    ];
    let seen = Table::new("drawing findings", &columns)
        .pick(chosen)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    if let Some(f) = chosen.map(|k| &all[k]) {
        form::words(ui, &[(Tone::Plain, format!("{}: {}", f.code, f.message))]);
    }
    if let Some(k) = seen.picked {
        t.finding = Some(all[k].clone());
    }
    if let Some((k, _)) = seen.action {
        if shown(k) {
            t.choose(None);
            return;
        }
        let f = all[k].clone();
        let pick = f.pick();
        let at = (pick.as_ref()).and_then(|p| sheet.bounds_of(items_of(sheet, p)?));
        if let Some(b) = at {
            let size = [b[1][0] - b[0][0] + 20.0, b[1][1] - b[0][1] + 20.0];
            let mut cam = Camera::fit(size, px);
            cam.centre = [(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0];
            t.camera = Some(cam);
        }
        t.finding = Some(f);
        t.choose(pick);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::drawings::Sheet;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    #[test]
    fn a_findings_eye_chooses_what_it_names_and_a_row_is_read_in_full() {
        let finding = |code: &str, view: Option<&str>| Finding {
            code: code.into(),
            severity: "warning".into(),
            message: format!("{code} says what is wrong"),
            view: view.map(str::to_owned),
            ..Finding::default()
        };
        let sheet = Sheet {
            findings: vec![finding("dwg_a", Some("v1")), finding("dwg_b", None)],
            ..Sheet::default()
        };
        let t = Tile {
            sheet: Some(sheet),
            ..Tile::default()
        };
        let mut h = Harness::builder()
            .with_size([420.0, 260.0])
            .with_context_setup(crate::ui::fonts::install)
            .build_ui_state(
                |ui, (t, kept): &mut (Tile, Lines)| findings_ui(ui, t, [400.0, 300.0], kept),
                (t, Lines::default()),
            );
        h.run();
        h.get_by_label("Findings, 2");
        // Only the one that names something has an eye.
        assert_eq!(h.query_all_by_label_contains("Show ").count(), 1);
        h.get_by_label("Show v1").click();
        h.run();
        assert_eq!(h.state().0.selected, Some(Pick::View("v1".into())));
        h.get_by_label("dwg_a: dwg_a says what is wrong");
        h.get_by_label("Stop showing v1").click();
        h.run();
        assert_eq!(h.state().0.selected, None);
        // The other is read by its row.
        h.get_by_label_contains("dwg_b, ").click();
        h.run();
        h.get_by_label("dwg_b: dwg_b says what is wrong");
        assert_eq!(h.state().0.selected, None);
    }

    /// What is chosen is drawn on white paper in every look, high contrast
    /// ones included.
    #[test]
    fn what_is_chosen_is_seen_on_the_paper_in_every_look() {
        use ryu_app::style::{Contrast, Look, apply, contrast};
        for look in [Look::Drafting, Look::Graphite, Look::Studio] {
            for high in [Contrast::Normal, Contrast::High] {
                for theme in [egui::Theme::Light, egui::Theme::Dark] {
                    let ctx = egui::Context::default();
                    apply(&ctx, look, high);
                    ctx.set_theme(theme);
                    let mut seen = 0.0;
                    let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                        seen = contrast(on_paper(ui), Color32::WHITE);
                    });
                    out.textures_delta.clear();
                    assert!(seen >= 3.0, "{look:?} {high:?} {theme:?}: {seen}");
                }
            }
        }
    }
}
