//! The Part tile: the part's PDM properties and release state, its sheet
//! metal and its bends, and where it is used.

use crate::core::model::BodyKey;
use crate::core::props::{Control, Prop};
use crate::core::where_used::{Use, WhereUsed};
use crate::core::workspace::Workspace;
use crate::ui::form::{self, Banner, Rows};
use crate::ui::icon::Icon;
use crate::ui::modes::allowed;
use crate::ui::tiles::properties::told;
use crate::ui::view::View;
use eframe::egui;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Seen, Table, Tone};
use ryu_app::panel::{self, Pairs};

/// The tile's tables, kept between frames.
#[derive(Debug, Default)]
pub struct Lines {
    bends: Kept<(BodyKey, String, &'static str)>,
    /// Used in, Used in releases, Other projects, Organization.
    uses: [Kept<u64>; 4],
}

/// The part the tile shows: the chosen feature's part, else the one
/// shown, else the first (#741).
pub fn part(ui: &mut egui::Ui, ws: &mut Workspace, view: &View, kept: &mut Lines) {
    let part = ws.model.followed_part(view.chosen.as_ref());
    properties(ui, ws, part.as_deref());
    if let Some(p) = &part {
        sheet(ui, ws, view, p, &mut kept.bends);
    }
    where_used(ui, ws, part.as_deref(), &mut kept.uses);
}

/// The part's release state and every property, each with a control for
/// its type, marked required (`*`) or revising, its faults under it.
/// Apply sends `props.set` against the revision they were read at. With
/// PDM not set up, Set up PDM (`pdm.init`) gives the project its ID.
/// What the window's mode refuses isn't drawn.
fn properties(ui: &mut egui::Ui, ws: &mut Workspace, part: Option<&str>) {
    ws.show_props(part);
    let state = part.and_then(|p| {
        let b = ws.pdm.states.badge(p)?;
        Some(match ws.pdm.releases.approved_by(p) {
            Some(a) => format!("{b}, {a}"),
            None => b,
        })
    });
    if let Some(p) = &ws.pdm.props {
        let state = state.as_deref().unwrap_or_default();
        panel::strip(ui, Some(Icon::PART), &p.part, state);
    }
    if ws.pdm.pdm_config.is_some() && !ws.pdm_ready() {
        let init = ws.control("pdm.init");
        let pressed = panel::section(ui, |ui| {
            ui.weak("PDM isn't set up: the project has no ID for release records yet.");
            allowed(&init) && crate::ui::modes::button(ui, ws, "pdm.init", "Set up PDM").clicked()
        });
        if pressed {
            ws.pdm_init();
        }
    }
    let gate = ws.control("props.set");
    let edit = allowed(&gate);
    let Some(p) = &mut ws.pdm.props else {
        return;
    };
    let mut card = None;
    if edit {
        let what = format!("{}'s properties", p.part);
        let (asked, show) = told(ui, &what, &p.changed, p.error.as_ref());
        match asked {
            Some(Banner::Reload) => p.changed.clear(),
            Some(Banner::KeepMine) => p.keep_mine(),
            None => {}
        }
        card = p.error.clone().filter(|_| show);
    }
    let keys = form::pairs(ui, "properties", edit, |rows| {
        for prop in &mut p.props {
            property(rows, prop, edit);
        }
    });
    if !p.file.is_empty() {
        panel::strip(ui, None, "From the STEP file", &p.file.len().to_string());
        panel::section(ui, |ui| {
            let pairs = Pairs::new(ui);
            for f in &p.file {
                pairs.text(ui, &f.name, &f.value).on_hover_text(&f.source);
            }
            ui.weak("Read from the imported file. Declare a property in ryupdm.json to keep one with the part.");
        });
    }
    let (dirty, saving) = (p.dirty(), p.saving);
    let names = ("Apply properties", "Revert properties");
    let foot = form::acts(ui, dirty, saving, names, "Enter in a field", &gate);
    if (foot.revert || keys.revert) && dirty {
        for prop in &mut p.props {
            prop.field.text.clone_from(&prop.field.read);
            prop.field.error = None;
        }
        p.error = None;
    }
    if (foot.apply || keys.apply) && dirty && !saving {
        ws.save_props();
    }
    if let Some(e) = card {
        ws.open_card(e);
    }
}

/// One property: its control by its type, or what the file says where
/// nothing can be typed, and under it what is known of it.
fn property(rows: &mut Rows<'_>, prop: &mut Prop, edit: bool) {
    let star = if prop.required { " *" } else { "" };
    let label = format!("{}{star}", prop.field.name);
    let f = &mut prop.field;
    let dirty = f.dirty();
    let was = match f.read.as_str() {
        "" => "was not set".to_owned(),
        read => format!("was {read}"),
    };
    let hover = |r: egui::Response| {
        if dirty {
            r.on_hover_text(was);
        }
    };
    match &prop.control {
        _ if !edit => {
            let shown = match (&prop.control, f.read.as_str()) {
                (_, "") => "(not set)",
                (Control::Boolean, "true") => "yes",
                (Control::Boolean, "false") => "no",
                (_, read) => read,
            };
            rows.read_only(&label, shown, !f.read.is_empty(), None);
        }
        Control::Text { multiline: true } => rows.custom_dirty(&label, dirty, |ui, name| {
            let text = egui::TextEdit::multiline(&mut f.text).desired_rows(2);
            let text = text.desired_width(f32::INFINITY);
            hover(ui.add(text).labelled_by(name));
        }),
        Control::Boolean => rows.custom_dirty(&label, dirty, |ui, name| {
            let mut on = f.text == "true";
            let r = ui.checkbox(&mut on, "").labelled_by(name);
            if r.changed() {
                f.text = on.to_string();
            }
            hover(r);
        }),
        Control::Enum(values) => rows.custom_dirty(&label, dirty, |ui, name| {
            let shown = match f.text.as_str() {
                "" => "(not set)",
                text => text,
            };
            let r = egui::ComboBox::from_id_salt(("property", &f.name))
                .selected_text(shown)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut f.text, String::new(), "(not set)");
                    for v in values {
                        ui.selectable_value(&mut f.text, v.clone(), v);
                    }
                })
                .response;
            hover(r.labelled_by(name));
        }),
        _ => {
            rows.text(&label, f);
        }
    }
    if prop.revising {
        let why = "A release records it: changing it is work towards the next revision";
        rows.mark("revising", why);
    }
    for fault in &prop.faults {
        rows.note(fault);
    }
}

/// The part's sheet metal (design 346, The app), where it has any: its
/// solid's thickness and allowance and its bend table, as `sheet.get`
/// gives them. A bend pointed at lights its faces; its eye selects them.
/// A solid that isn't sheet metal says why, quietly.
fn sheet(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    view: &View,
    part: &str,
    kept: &mut Kept<(BodyKey, String, &'static str)>,
) {
    use crate::core::sheet::Shown;
    let Some(key) = ws.sheet_solid(part, view.chosen.as_ref()) else {
        return;
    };
    ws.show_sheet(&key);
    let Some(revision) = ws.part(part).map(|p| p.revision.clone()) else {
        return;
    };
    let unit = ws.unit();
    let icon = crate::ui::toolbar::icon_of("base-flange");
    let t = match ws.model.sheets.table(&key, &revision) {
        Some(Shown::Table(t)) => t,
        other => {
            panel::strip(ui, icon, "Sheet metal", "");
            let why = match other {
                Some(Shown::Failed(e)) => format!("Not sheet metal: {}", e.message),
                _ => "Reading the sheet metal…".to_owned(),
            };
            panel::section(ui, |ui| ui.weak(why));
            return;
        }
    };
    let title = format!("Sheet metal of {}", t.solid);
    panel::strip(ui, icon, &title, &t.state);
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        let thickness = t.thickness_m / unit.factor();
        let thickness = format!("{} {}", crate::core::sheet::trim(thickness), unit.as_str());
        pairs.text(ui, "Thickness", &thickness);
        if let Some(a) = &t.allowance {
            pairs.text(ui, "Allowance", a);
        }
    });
    panel::strip(ui, None, "Bends", &t.bends.len().to_string());
    if t.bends.is_empty() {
        let why = match t.state.as_str() {
            "flat" => "Laid flat: its bends are unfolded",
            _ => "No bends",
        };
        panel::section(ui, |ui| ui.weak(why));
        return;
    }
    kept.keep((key, revision, unit.as_str()), || {
        let lines = t.bends.iter().enumerate().map(|(k, b)| {
            let ([way, angle, radius, flat], why) = crate::core::sheet::bend_cells(b, unit);
            let mut l = Line::new([(k + 1).to_string(), way, angle, radius, flat]);
            l.said = Some(format!(
                "Bend {}, {}",
                k + 1,
                l.cells[1..]
                    .iter()
                    .map(|c| c.text.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
            l.cells[0].full = Some(b.bend.clone());
            l.cells[4].full = why;
            l
        });
        lines.collect()
    });
    let columns = [
        Column::new("#", Kind::Number),
        Column::new("Way", Kind::Text),
        Column::new("Angle", Kind::Number),
        Column::new("Radius", Kind::Number),
        Column::new("Flat", Kind::Number),
    ];
    let eye = [Action {
        icon: Icon::EYE,
        name: &|k| format!("Show bend {}", k + 1),
        note: "Selects its faces",
    }];
    let seen = Table::new("bends", &columns).actions(&eye).show(ui, kept);
    let faces = |k: usize| -> Vec<String> { t.bends[k].faces().cloned().collect() };
    if let Some(k) = seen.pointed {
        let row = &t.bends[k].bend;
        ws.hover
            .point(&ws.model, "part", row.as_str(), 0, || faces(k));
    }
    if let Some((k, _)) = seen.action {
        let faces = faces(k);
        ws.select(faces, ryucad::live::SelectMode::Replace);
    }
}

/// Where the part is used: the assemblies in the working files that reach
/// it, the official releases that do, other projects on this computer and
/// the organization's. Each row says how many one holds, and each way
/// down to the part on hover.
fn where_used(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    part: Option<&str>,
    kept: &mut [Kept<u64>; 4],
) {
    ws.show_where_used(part);
    let rev = ws.pdm.where_used_rev;
    let Some(w) = &ws.pdm.where_used else {
        return;
    };
    let [working, released, others, org] = kept;
    let count = |rows: &[Use]| match rows.len() {
        0 => String::new(),
        n => n.to_string(),
    };
    panel::strip(ui, None, "Used in", &count(&w.working));
    if let Some(e) = &w.error {
        form::words(ui, &[(Tone::Bad, e.message.clone())]);
        return;
    }
    let (mut show, mut open) = (None, None);
    if w.working.is_empty() {
        say(ui, "No assembly in the working files uses it");
    } else {
        let eye = Act {
            icon: Icon::EYE,
            verb: "Show",
            of: &|u| Some(u.assembly.clone()),
        };
        let seen = uses(ui, "used in", &w.working, None, Some(eye), rev, working);
        if let Some(k) = seen.pointed {
            let asm = &w.working[k].assembly;
            ws.hover.point(&ws.model, "part", asm.as_str(), rev, || {
                ws.model.instances_of(asm, &w.part)
            });
        }
        show = seen.action.map(|(k, _)| w.working[k].assembly.clone());
    }
    panel::strip(ui, None, "Used in releases", &count(&w.released));
    match &w.note {
        Some(n) => say(ui, n),
        None if w.released.is_empty() => say(ui, "No released assembly uses it"),
        None => {}
    }
    if !w.released.is_empty() {
        uses(ui, "releases", &w.released, None, None, rev, released);
    }
    let problems: Vec<(Tone, String)> =
        (w.problems.iter().map(|p| (Tone::Warning, p.clone()))).collect();
    form::words(ui, &problems);
    panel::strip(ui, None, "Other projects", &count(&w.others));
    if w.others.is_empty() {
        match w.searched.is_empty() {
            true => say(
                ui,
                "No other checkouts searched: the pdm.dependents preference lists their folders",
            ),
            false => say(ui, &format!("None of {} uses it", w.searched.join(", "))),
        }
    } else {
        let arrow = Act {
            icon: Icon::ARROW_SQUARE_OUT,
            verb: "Open",
            of: &|u| {
                u.folder
                    .as_ref()
                    .map(|_| u.place().unwrap_or_default().to_owned())
            },
        };
        let (place, act) = (Some("Project"), Some(arrow));
        let seen = uses(ui, "others", &w.others, place, act, rev, others);
        open = seen.action.and_then(|(k, _)| w.others[k].folder.clone());
    }
    organization(ui, w, rev, org);
    if let Some(a) = show {
        ws.open_part(Some(a), None);
    }
    if let Some(f) = open {
        ws.open_worktree(&f);
    }
}

/// The organization's uses, from the review service: nothing without a
/// token, and plainly when no service knows the project (#751).
fn organization(ui: &mut egui::Ui, w: &WhereUsed, rev: u64, kept: &mut Kept<u64>) {
    let rows = match &w.org {
        Some(Ok(rows)) => rows,
        Some(Err(e)) => {
            if let Some(line) = crate::core::where_used::org_failure(e) {
                panel::strip(ui, None, "Organization", "");
                say(ui, &line);
            }
            return;
        }
        None => return,
    };
    if rows.is_empty() {
        panel::strip(ui, None, "Organization", "");
        say(ui, "No repository of the organization uses it");
        return;
    }
    panel::strip(ui, None, "Organization", &rows.len().to_string());
    let arrow = Act {
        icon: Icon::ARROW_SQUARE_OUT,
        verb: "Open",
        of: &|u| u.repo.clone(),
    };
    let (place, act) = (Some("Repository"), Some(arrow));
    let seen = uses(ui, "organization", rows, place, act, rev, kept);
    if let Some(r) = seen.action.and_then(|(k, _)| rows[k].repo.as_ref()) {
        let base = ryucad::review::base_url();
        let url = format!("{}/{r}", base.trim_end_matches('/'));
        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
    }
}

fn say(ui: &mut egui::Ui, text: &str) {
    panel::section(ui, |ui| ui.weak(text));
}

/// What a use's icon does: `verb` and what of the use it is done to,
/// `None` where it has no icon.
struct Act<'a> {
    icon: Icon,
    verb: &'a str,
    of: &'a dyn Fn(&Use) -> Option<String>,
}

/// A table of uses: under `place` which project or repository, the
/// assembly, its release where any is one, and how many it holds.
fn uses(
    ui: &mut egui::Ui,
    id: &str,
    rows: &[Use],
    place: Option<&str>,
    act: Option<Act<'_>>,
    rev: u64,
    kept: &mut Kept<u64>,
) -> Seen {
    let released = rows.iter().any(|u| u.release().is_some());
    kept.keep(rev, || {
        let line = |u: &Use| {
            let mut cells = Vec::new();
            if place.is_some() {
                cells.push(Cell::from(u.place().unwrap_or_default()));
            }
            cells.push(Cell::from(u.assembly.as_str()).full(u.paths.join("\n")));
            if released {
                cells.push(Cell::from(u.release().unwrap_or_default()));
            }
            cells.push(Cell::from(u.count.to_string()));
            let mut l = Line::new(cells);
            l.said = Some(u.text());
            l
        };
        rows.iter().map(line).collect()
    });
    let mut columns: Vec<Column> = (place.iter()).map(|p| Column::new(p, Kind::Text)).collect();
    columns.push(Column::new("Assembly", Kind::Name));
    if released {
        columns.push(Column::new("Revision", Kind::Text));
    }
    columns.push(Column::new("Count", Kind::Number));
    let Some(a) = act else {
        return Table::new(id, &columns).show(ui, kept);
    };
    let action = [Action {
        icon: a.icon,
        name: &|k| format!("{} {}", a.verb, (a.of)(&rows[k]).unwrap_or_default()),
        note: "",
    }];
    let acts = |k: usize, _: usize| (a.of)(&rows[k]).map(|_| a.icon).into();
    let table = Table::new(id, &columns).actions(&action).acts(&acts);
    table.show(ui, kept)
}
