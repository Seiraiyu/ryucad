//! The Documents tile (ryueda 20.F, design 1357 phase 10): a board's
//! fabrication and assembly documents, the chosen sheet painted by
//! ryu-app's sheet painter from `board.document.show --items`, with
//! zoom, pan and Fit; a click picks a view, table, note or dimension and
//! opens its form; a drag moves it, written once when let go; Add note
//! puts a note where the next click lands; the lint's findings are
//! listed with Show and Apply fix; the document exports as PDF, SVG or
//! DXF from the row under the choosers. Every write goes through the
//! window's gate.

use crate::core::documents::Finding;
use crate::core::documents::{self, Camera, FORMATS, Pick, TOLERANCES};
use crate::core::window::Window;
use crate::ui::lists::{Foot, bring};
use eframe::egui::{self, Color32, Pos2, Rect, Sense};
use ryu_app::icon::Icon;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone, Typed};
use ryu_app::panel::{self, Pairs};
use ryu_app::sheet::{on_paper, paint};

/// What the tile keeps between frames.
#[derive(Default)]
pub struct Lines {
    findings: Kept<u64>,
    picked: Option<Finding>,
    foot: Foot,
}

/// How far a click reaches, in screen points.
const REACH: f64 = 6.0;

/// The drag under way: what it moves and where it started, in sheet mm.
#[derive(Clone, Debug)]
struct Dragging {
    key: Pick,
    from: [f64; 2],
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines) {
    let Some(board) = w.documents.board.clone() else {
        panel::empty(
            ui,
            Icon::DRAWING,
            "No board chosen",
            "Press Documents by a board in the Navigator.",
            None,
            |_| {},
        );
        return;
    };
    let error = |ui: &mut egui::Ui, e: &ryu_doc::error::Error| {
        panel::words(ui, &[(Tone::Bad, e.to_string())]);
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
            let line = format!("ryueda board document create {board} fab --kind fabrication");
            panel::empty(
                ui,
                Icon::DRAWING,
                &format!("Board {board} has no documents"),
                "An agent makes them; they are drawn here.",
                Some(&line),
                |_| {},
            );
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
    let accent = on_paper(ui);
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
    let mut fix = None;
    kept.foot.over(ui, "document below", |ui, moved| {
        chosen_ui(ui, w);
        fields_ui(ui, w);
        fix = findings_ui(ui, w, px, &mut kept.findings, &mut kept.picked, moved);
    });
    // What the picked finding says in full, always in view.
    let words = (kept.picked.as_ref()).map(|f| (Tone::Plain, format!("{}: {}", f.code, f.message)));
    kept.foot.show(
        ui,
        words.map(|t| move |ui: &mut egui::Ui| panel::words(ui, &[t])),
    );
    if let Some(ops) = fix {
        w.document_edit(ops, "Apply fix");
    }
}

/// The document and sheet choosers, Fit, Add note and the score.
fn header(ui: &mut egui::Ui, w: &mut Window) {
    let mut choose = None;
    let mut sheet_choice = None;
    let controls = |ui: &mut egui::Ui| {
        let label = ui.label("Document");
        let mut now = w.documents.chosen.clone().unwrap_or_default();
        egui::ComboBox::from_id_salt("document choice")
            .selected_text(now.clone())
            .show_ui(ui, |ui| {
                for e in w.documents.list.iter().flatten() {
                    let text = match &e.error {
                        Some(_) => format!("{} (doesn't read)", e.id),
                        None => format!("{} ({}, {})", e.id, e.name, e.kind),
                    };
                    if ui.selectable_value(&mut now, e.id.clone(), text).clicked() {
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
            let mut now = sh.sheet.clone();
            egui::ComboBox::from_id_salt("document sheet")
                .selected_text(&sh.sheet)
                .show_ui(ui, |ui| {
                    for s in &sh.sheets {
                        if ui.selectable_value(&mut now, s.clone(), s).clicked() {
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
        // Filled while it waits for the click that places the note.
        let adding = w.documents.adding_note;
        if ui
            .add(egui::Button::new("Add note").selected(adding))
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
    };
    panel::section(ui, |ui| ui.horizontal_wrapped(controls));
    if let Some(d) = choose {
        w.choose_document(&d);
    }
    if let Some(s) = sheet_choice {
        w.choose_document_sheet(&s);
    }
}

/// A labelled one-line text field, said as `said`; one `changed` and not
/// applied is marked.
fn text_row(
    ui: &mut egui::Ui,
    pairs: &Pairs,
    (label, said): (&str, &str),
    text: &mut String,
    changed: bool,
) {
    pairs.field(ui, label, changed, |ui| {
        let width = ui.available_width();
        let field = egui::TextEdit::singleline(text).desired_width(width);
        ui.add(field).accessible_name(said)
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
    panel::strip(ui, None, &format!("{kind} {key}"), "");
    let saving = w.documents.saving;
    let mut write = None;
    if let Some(f) = &mut w.documents.note {
        let dirty = f.dirty() && f.editable;
        panel::section(ui, |ui| {
            let field = egui::TextEdit::multiline(&mut f.text)
                .desired_rows(4)
                .desired_width(f32::INFINITY);
            let r = ui
                .add_enabled(f.editable, field)
                .accessible_name("Note text");
            if dirty {
                panel::edge(ui, &r, &Typed::Changed);
            }
            if let Some(hint) = f.hint() {
                ui.weak(hint);
            }
        });
        panel::buttons(ui, |ui| {
            if acts(ui, dirty, saving, ("Apply to note", "Revert note"), || {
                f.text = f.was.clone();
            }) {
                write = Some((f.op(), "Edit note"));
            }
        });
    }
    if let Some(f) = &mut w.documents.dimension {
        let was = f.written();
        panel::section(ui, |ui| {
            let pairs = Pairs::new(ui);
            let same = |label| (label, label);
            let changed = f.text != was.text;
            let names = ("Text", "Dimension text");
            text_row(ui, &pairs, names, &mut f.text, changed);
            let changed = f.tolerance != was.tolerance;
            pairs.field(ui, "Tolerance", changed, |ui| {
                egui::ComboBox::from_id_salt(("dimension tolerance", &f.key))
                    .selected_text(f.tolerance)
                    .show_ui(ui, |ui| {
                        for t in TOLERANCES {
                            ui.selectable_value(&mut f.tolerance, t, t);
                        }
                    })
                    .response
                    .accessible_name("Tolerance")
            });
            let (upper, lower) = (f.upper != was.upper, f.lower != was.lower);
            match f.tolerance {
                "symmetric" => {
                    text_row(ui, &pairs, same("Tolerance value"), &mut f.upper, upper);
                }
                "deviation" => {
                    text_row(ui, &pairs, same("Upper deviation"), &mut f.upper, upper);
                    text_row(ui, &pairs, same("Lower deviation"), &mut f.lower, lower);
                }
                _ => {}
            }
            let changed = f.precision != was.precision;
            text_row(ui, &pairs, same("Precision"), &mut f.precision, changed);
        });
        panel::buttons(ui, |ui| {
            let names = ("Apply to dimension", "Revert dimension");
            let dirty = f.dirty();
            if acts(ui, dirty, saving, names, || f.revert()) {
                write = Some((f.op(), "Edit dimension"));
            }
        });
    }
    match write {
        Some((Ok(ops), title)) => w.document_edit(ops, title),
        Some((Err(e), _)) => panel::words(ui, &[(Tone::Bad, e)]),
        None => {}
    }
}

/// Apply and Revert, both only once something is changed: whether Apply
/// was pressed.
fn acts(
    ui: &mut egui::Ui,
    dirty: bool,
    saving: bool,
    (apply, revert): (&str, &str),
    back: impl FnOnce(),
) -> bool {
    let can = dirty && !saving;
    let pressed = ui
        .add_enabled(can, ryu_app::buttons::main(can, apply))
        .clicked();
    if ui.add_enabled(dirty, egui::Button::new(revert)).clicked() {
        back();
    }
    pressed
}

/// The document's title-block fields, every one the lint asks for among
/// them; put away until asked for.
fn fields_ui(ui: &mut egui::Ui, w: &mut Window) {
    let saving = w.documents.saving;
    let mut write = None;
    let Some(f) = &mut w.documents.fields else {
        return;
    };
    let count = f.rows.len().to_string();
    panel::fold(
        ui,
        "document fields",
        None,
        ("Fields", &count),
        false,
        |ui| {
            panel::section(ui, |ui| {
                let pairs = Pairs::new(ui);
                for k in 0..f.rows.len() {
                    let changed = f.changed(k);
                    let (name, value) = &mut f.rows[k];
                    let said = format!("Field {name}");
                    text_row(ui, &pairs, (name.as_str(), &said), value, changed);
                }
            });
            panel::buttons(ui, |ui| {
                let can = f.dirty() && !saving;
                if ui
                    .add_enabled(can, ryu_app::buttons::main(can, "Apply fields"))
                    .clicked()
                {
                    write = Some(f.op());
                }
            });
        },
    );
    match write {
        Some(Ok(ops)) => w.document_edit(ops, "Edit fields"),
        Some(Err(e)) => panel::words(ui, &[(Tone::Bad, e)]),
        None => {}
    }
}

/// The lint's findings on this document, each with Show and, where the
/// lint has one, Apply fix: the ops of the fix just pressed.
fn findings_ui(
    ui: &mut egui::Ui,
    w: &mut Window,
    px: [f64; 2],
    kept: &mut Kept<u64>,
    picked: &mut Option<Finding>,
    moved: bool,
) -> Option<serde_json::Value> {
    let list = &w.documents.findings;
    panel::strip(ui, None, "Findings", &list.len().to_string());
    let at = (picked.as_ref()).and_then(|f| list.iter().position(|x| x == f));
    if at.is_none() {
        *picked = None;
    }
    if list.is_empty() {
        panel::words(ui, &[(Tone::Weak, "No findings".into())]);
        return None;
    }
    kept.keep(list.stamp(), || {
        (list.iter())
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
    let actions = [
        Action {
            icon: Icon::EYE,
            name: &|_| "Show".into(),
            note: "Frame what it names",
        },
        Action {
            icon: Icon::CHECK,
            name: &|_| "Apply fix".into(),
            note: "",
        },
    ];
    let acts = |k: usize, n: usize| match n {
        0 => Act::Do(Icon::EYE),
        _ => Act::from((!list[k].fixes.is_empty()).then_some(Icon::CHECK)),
    };
    let columns = [
        Column::new("What", Kind::Text),
        Column::new("Message", Kind::Name),
    ];
    let top = ui.cursor().top();
    let seen = Table::new("document findings", &columns)
        .pick(at)
        .actions(&actions)
        .acts(&acts)
        .show(ui, kept);
    if moved && let Some(k) = at {
        bring(ui, top, k);
    }
    if let Some(k) = seen.picked {
        *picked = Some(list[k].clone());
    }
    let (k, which) = seen.action?;
    let f = list[k].clone();
    if which == 1 {
        return f.fixes.into_iter().next();
    }
    if let Some(s) = f
        .sheet
        .as_ref()
        .filter(|s| w.documents.sheet.as_ref().is_some_and(|sh| &sh.sheet != *s))
    {
        w.choose_document_sheet(s);
    } else if let Some(b) = w.documents.finding_box(&f) {
        let size = [b[1][0] - b[0][0], b[1][1] - b[0][1]];
        let mut cam = Camera::fit(size, px);
        cam.centre = [(b[0][0] + b[1][0]) / 2.0, (b[0][1] + b[1][1]) / 2.0];
        w.documents.camera = Some(cam);
        w.documents.choose(f.keys.first().cloned());
    }
    None
}

/// The export row: a format, a file (Browse picks one) and Export.
fn export_ui(ui: &mut egui::Ui, w: &mut Window) {
    let (Some(b), Some(d)) = (w.documents.board.clone(), w.documents.chosen.clone()) else {
        return;
    };
    let controls = |ui: &mut egui::Ui| {
        let l = ui.label("Export as");
        let before = w.documents.export_format;
        egui::ComboBox::from_id_salt("document export format")
            .width(56.0)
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
    };
    panel::section(ui, |ui| ui.horizontal_wrapped(controls));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn finding(k: usize) -> Finding {
        Finding {
            code: "dwg_field_missing".into(),
            severity: "warning".into(),
            message: format!("finding {k}"),
            sheet: None,
            keys: Vec::new(),
            fixes: vec![serde_json::json!([{"op": "set"}])],
            points: 0,
        }
    }

    /// #2610: a document's thousands of findings draw those in view; the
    /// one picked is said in full under them until it is gone.
    #[test]
    fn thousands_of_findings_draw_those_in_view() {
        #[derive(Default)]
        struct Tile {
            kept: Kept<u64>,
            picked: Option<Finding>,
            fix: Option<serde_json::Value>,
        }
        let mut w = Window::for_test_as("me");
        w.documents.findings = (0..5_000).map(finding).collect();
        let mut h = Harness::builder()
            .with_size(egui::vec2(500.0, 240.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, t): &mut (Window, Tile)| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        panel::stack(ui, |ui| {
                            let (kept, picked) = (&mut t.kept, &mut t.picked);
                            let fix = findings_ui(ui, w, [1.0; 2], kept, picked, false);
                            t.fix = fix.or(t.fix.take());
                        });
                    });
                },
                (w, Tile::default()),
            );
        h.run_steps(4);
        let shows = h.query_all_by_label("Show").count();
        assert!((3..60).contains(&shows), "{shows} rows drawn");
        assert_eq!(h.state().1.kept.built, 1, "its lines are kept");
        h.get_by_label("dwg_field_missing, finding 2").click();
        h.run_steps(2);
        assert_eq!(h.state().1.picked, Some(finding(2)));
        assert!(h.state().1.fix.is_none(), "picked, not fixed");
        h.get_all_by_label("Apply fix").next().unwrap().click();
        h.run_steps(2);
        assert!(h.state().1.fix.is_some());
        h.state_mut().0.documents.findings = vec![finding(7)].into();
        h.run_steps(2);
        assert_eq!(h.state().1.picked, None);
    }
}
