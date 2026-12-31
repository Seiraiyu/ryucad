//! The Documents tile (ryueda 20.F, design 1357 phase 10): a board's
//! fabrication and assembly documents, the chosen sheet painted by
//! ryu-app's sheet painter from `board.document.show --items`, with
//! zoom, pan and Fit; a click picks a view, table, note or dimension and
//! opens its form; a drag moves it, written once when let go; Add note
//! puts a note where the next click lands; the lint's findings are
//! listed with Show and Apply fix; the document exports as PDF, SVG or
//! DXF from the row under the choosers. Every write goes through the
//! window's gate.

use crate::core::documents::{self, Camera, FORMATS, Pick, TOLERANCES};
use crate::core::window::Window;
use eframe::egui::{self, Color32, Pos2, Rect, Sense};
use ryu_app::sheet::paint;

/// How far a click reaches, in screen points.
const REACH: f64 = 6.0;

/// The drag under way: what it moves and where it started, in sheet mm.
#[derive(Clone, Debug)]
struct Dragging {
    key: Pick,
    from: [f64; 2],
}

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    let Some(board) = w.documents.board.clone() else {
        ui.weak("No board chosen. Press Documents by a board in the Navigator.");
        return;
    };
    let error = |ui: &mut egui::Ui, e: &ryu_doc::error::Error| {
        ui.colored_label(ui.visuals().error_fg_color, e.to_string());
    };
    match &w.documents.list {
        // Not read: refused, or on its way.
        None => {
            match &w.documents.error {
                Some(e) => error(ui, e),
                None => {
                    ui.spinner();
                }
            }
            return;
        }
        Some(l) if l.is_empty() => {
            ui.weak(format!("Board {board} has no documents."));
            ui.monospace(format!(
                "ryueda board document create {board} fab --kind fabrication"
            ));
            return;
        }
        Some(_) => {}
    }
    header(ui, w);
    // Always in sight, not under the findings.
    export_ui(ui, w);
    let Some(sheet) = w.documents.sheet.clone() else {
        match &w.documents.error {
            Some(e) => error(ui, e),
            None => {
                ui.spinner();
            }
        }
        return;
    };
    // A refused lint or list, over the sheet still shown.
    if let Some(e) = &w.documents.error {
        error(ui, e);
    }
    let below = 300.0_f32.min(ui.available_height() * 0.45);
    let size = egui::vec2(
        ui.available_width(),
        (ui.available_height() - below).max(120.0),
    );
    let (rect, r) = ui.allocate_exact_size(size, Sense::click_and_drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Document sheet"));
    let px = [f64::from(rect.width()), f64::from(rect.height())];
    let mut cam = w
        .documents
        .camera
        .unwrap_or_else(|| Camera::fit(sheet.paper, px));
    let to_sheet = |cam: &Camera, p: Pos2| {
        cam.to_sheet(
            [f64::from(p.x - rect.left()), f64::from(p.y - rect.top())],
            px,
        )
    };
    ryu_app::canvas::navigate(ui, &r, rect, &mut cam);
    let id = ui.scope_id().with("document drag");
    let mut dragging: Option<Dragging> = ui.data(|d| d.get_temp(id));
    let reach = REACH / cam.zoom;
    if r.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ui
            .input(|i| i.pointer.press_origin())
            .or_else(|| r.interact_pointer_pos())
    {
        let at = to_sheet(&cam, p);
        dragging = documents::pick(&sheet, at, reach).map(|key| Dragging { key, from: at });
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
    if r.drag_stopped()
        && let Some(d) = dragging.take()
    {
        w.document_drag(&d.key, moved);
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
        let at = to_sheet(&cam, p);
        if w.documents.adding_note {
            w.documents.adding_note = false;
            w.document_add_note(at);
        } else {
            w.documents.choose(documents::pick(&sheet, at, reach));
        }
    }
    if r.double_clicked() {
        cam = Camera::fit(sheet.paper, px);
    }
    w.documents.camera = Some(cam);
    let held = dragging.as_ref().and_then(|d| sheet.frame(&d.key));
    let chosen = w.documents.selected.as_ref().and_then(|k| sheet.frame(k));
    let accent = ui.visuals().selection.stroke.color;
    let painter = ui.painter_at(rect);
    let screen = |p: [f64; 2], off: [f64; 2]| {
        let q = cam.to_screen([p[0] + off[0], p[1] + off[1]], px);
        Pos2::new(rect.left() + q[0] as f32, rect.top() + q[1] as f32)
    };
    painter.rect_filled(rect, 0.0, Color32::from_gray(128));
    painter.rect_filled(
        Rect::from_two_pos(screen([0.0, 0.0], [0.0; 2]), screen(sheet.paper, [0.0; 2])),
        0.0,
        Color32::WHITE,
    );
    let chord = cam.chord();
    for (i, it) in sheet.items.iter().enumerate() {
        let off = if held.is_some_and(|f| f.owns(i)) {
            moved
        } else {
            [0.0, 0.0]
        };
        let picked = chosen.is_some_and(|f| f.owns(i));
        paint(
            &painter,
            it,
            chord,
            cam.zoom,
            &|p| screen(p, off),
            picked.then_some(accent),
        );
    }
    egui::ScrollArea::vertical()
        .id_salt("document below")
        .auto_shrink(false)
        .show(ui, |ui| {
            chosen_ui(ui, w);
            fields_ui(ui, w);
            findings_ui(ui, w, px);
        });
}

/// The document and sheet choosers, Fit, Add note and the score.
fn header(ui: &mut egui::Ui, w: &mut Window) {
    let mut choose = None;
    let mut sheet_choice = None;
    ui.horizontal(|ui| {
        let label = ui.label("Document");
        let now = w.documents.chosen.clone().unwrap_or_default();
        egui::ComboBox::from_id_salt("document choice")
            .selected_text(&now)
            .show_ui(ui, |ui| {
                for e in w.documents.list.iter().flatten() {
                    let text = match &e.error {
                        Some(_) => format!("{} (doesn't read)", e.id),
                        None => format!("{} ({}, {})", e.id, e.name, e.kind),
                    };
                    if ui.selectable_label(e.id == now, text).clicked() {
                        choose = Some(e.id.clone());
                    }
                }
            })
            .response
            .labelled_by(label.id);
        if let Some(sh) = &w.documents.sheet
            && sh.sheets.len() > 1
        {
            let label = ui.label("Sheet");
            egui::ComboBox::from_id_salt("document sheet")
                .selected_text(&sh.sheet)
                .show_ui(ui, |ui| {
                    for s in &sh.sheets {
                        if ui.selectable_label(s == &sh.sheet, s).clicked() {
                            sheet_choice = Some(s.clone());
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        }
        if ui.button("Fit sheet").clicked() {
            w.documents.camera = None;
        }
        let adding = w.documents.adding_note;
        if ui
            .selectable_label(adding, "Add note")
            .on_hover_text("The next click on the sheet places a note")
            .clicked()
        {
            w.documents.adding_note = !adding;
        }
        if let Some(sh) = &w.documents.sheet
            && let Some(score) = w.documents.scores.get(&sh.sheet)
        {
            ui.weak(format!("score {score}"));
        }
        if w.documents.saving {
            ui.spinner();
        }
    });
    if let Some(d) = choose {
        w.choose_document(&d);
    }
    if let Some(s) = sheet_choice {
        w.choose_document_sheet(&s);
    }
}

/// A labelled one-line text field.
fn text_row(ui: &mut egui::Ui, label: &str, text: &mut String) {
    ui.horizontal(|ui| {
        let l = ui.label(label);
        ui.text_edit_singleline(text).labelled_by(l.id);
    });
}

/// What was picked: a note's or a dimension's form, else its key.
fn chosen_ui(ui: &mut egui::Ui, w: &mut Window) {
    let Some(key) = w.documents.selected.clone() else {
        return;
    };
    let kind = w
        .documents
        .sheet
        .as_ref()
        .and_then(|s| s.frame(&key))
        .map(|f| f.kind.clone())
        .unwrap_or_default();
    ui.strong(format!("{kind} {key}"));
    let saving = w.documents.saving;
    let mut write = None;
    if let Some(f) = &mut w.documents.note {
        let l = ui.label("Note text");
        ui.add_enabled(
            f.editable,
            egui::TextEdit::multiline(&mut f.text)
                .desired_rows(4)
                .desired_width(f32::INFINITY),
        )
        .labelled_by(l.id);
        if let Some(hint) = f.hint() {
            ui.weak(hint);
        }
        ui.horizontal(|ui| {
            let dirty = f.dirty() && f.editable;
            if ui
                .add_enabled(dirty && !saving, egui::Button::new("Apply to note"))
                .clicked()
            {
                write = Some((f.op(), "Edit note"));
            }
            if ui
                .add_enabled(dirty, egui::Button::new("Revert note"))
                .clicked()
            {
                f.text = f.was.clone();
            }
        });
    }
    if let Some(f) = &mut w.documents.dimension {
        text_row(ui, "Dimension text", &mut f.text);
        ui.horizontal(|ui| {
            let l = ui.label("Tolerance");
            egui::ComboBox::from_id_salt(("dimension tolerance", &f.key))
                .selected_text(f.tolerance)
                .show_ui(ui, |ui| {
                    for t in TOLERANCES {
                        ui.selectable_value(&mut f.tolerance, t, t);
                    }
                })
                .response
                .labelled_by(l.id);
        });
        match f.tolerance {
            "symmetric" => text_row(ui, "Tolerance value", &mut f.upper),
            "deviation" => {
                text_row(ui, "Upper deviation", &mut f.upper);
                text_row(ui, "Lower deviation", &mut f.lower);
            }
            _ => {}
        }
        text_row(ui, "Precision", &mut f.precision);
        ui.horizontal(|ui| {
            let dirty = f.dirty();
            if ui
                .add_enabled(dirty && !saving, egui::Button::new("Apply to dimension"))
                .clicked()
            {
                write = Some((f.op(), "Edit dimension"));
            }
            if ui
                .add_enabled(dirty, egui::Button::new("Revert dimension"))
                .clicked()
            {
                f.revert();
            }
        });
    }
    match write {
        Some((Ok(ops), title)) => w.document_edit(ops, title),
        Some((Err(e), _)) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        None => {}
    }
}

/// The document's title-block fields, every one the lint asks for among
/// them.
fn fields_ui(ui: &mut egui::Ui, w: &mut Window) {
    let saving = w.documents.saving;
    let mut write = None;
    let Some(f) = &mut w.documents.fields else {
        return;
    };
    egui::CollapsingHeader::new("Fields")
        .id_salt("document fields")
        .show(ui, |ui| {
            for (name, value) in &mut f.rows {
                text_row(ui, &format!("Field {name}"), value);
            }
            if ui
                .add_enabled(f.dirty() && !saving, egui::Button::new("Apply fields"))
                .clicked()
            {
                write = Some(f.op());
            }
        });
    match write {
        Some(Ok(ops)) => w.document_edit(ops, "Edit fields"),
        Some(Err(e)) => {
            ui.colored_label(ui.visuals().error_fg_color, e);
        }
        None => {}
    }
}

/// The lint's findings on this document, each with Show and, where the
/// lint has one, Apply fix.
fn findings_ui(ui: &mut egui::Ui, w: &mut Window, px: [f64; 2]) {
    let list = w.documents.findings.clone();
    if list.is_empty() {
        ui.weak("No findings");
        return;
    }
    ui.label(format!("Findings ({})", list.len()));
    for (i, f) in list.iter().enumerate() {
        ui.horizontal(|ui| {
            let c = match f.severity.as_str() {
                "error" => ui.visuals().error_fg_color,
                _ => ui.visuals().warn_fg_color,
            };
            ui.colored_label(c, &f.code);
            ui.label(&f.message);
            if ui
                .button("Show")
                .on_hover_text("Frame what it names")
                .clicked()
            {
                if let Some(s) = f
                    .sheet
                    .as_ref()
                    .filter(|s| w.documents.sheet.as_ref().is_some_and(|sh| &sh.sheet != *s))
                {
                    w.choose_document_sheet(s);
                } else if let Some(b) = w.documents.finding_box(f) {
                    let size = [b[1][0] - b[0][0], b[1][1] - b[0][1]];
                    let mut cam = Camera::fit(size, px);
                    cam.centre = [(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0];
                    w.documents.camera = Some(cam);
                    w.documents.choose(f.keys.first().cloned());
                }
            }
            if let Some(fix) = f.fixes.first()
                && ui
                    .push_id(("fix", i), |ui| ui.button("Apply fix"))
                    .inner
                    .clicked()
            {
                w.document_edit(fix.clone(), "Apply fix");
            }
        });
    }
}

/// The export row: a format, a file (Browse picks one) and Export.
fn export_ui(ui: &mut egui::Ui, w: &mut Window) {
    let (Some(b), Some(d)) = (w.documents.board.clone(), w.documents.chosen.clone()) else {
        return;
    };
    ui.horizontal(|ui| {
        let l = ui.label("Export as");
        let before = w.documents.export_format;
        egui::ComboBox::from_id_salt("document export format")
            .selected_text(FORMATS[before.min(FORMATS.len() - 1)])
            .show_ui(ui, |ui| {
                for (i, f) in FORMATS.iter().enumerate() {
                    ui.selectable_value(&mut w.documents.export_format, i, *f);
                }
            })
            .response
            .labelled_by(l.id);
        let format = FORMATS[w.documents.export_format.min(FORMATS.len() - 1)];
        if w.documents.export_path.is_empty() || before != w.documents.export_format {
            w.documents.export_path = documents::export_path(&b, &d, format);
        }
        let l = ui.label("File");
        ui.text_edit_singleline(&mut w.documents.export_path)
            .labelled_by(l.id);
        if ui.button("Browse").clicked()
            && let Some(p) = rfd::FileDialog::new()
                .set_directory(&w.root)
                .set_file_name(format!("{b}-{d}.{format}"))
                .add_filter(format, &[format])
                .save_file()
        {
            w.documents.export_path = p.display().to_string();
        }
        if ui.button("Export").clicked() {
            w.document_export();
        }
    });
}
