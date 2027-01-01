//! The Settings dialog (project settings, kept in `ryucad.json` and Git)
//! and the Preferences dialog (this user's, kept on this machine). Both
//! change values only through `config.set`, and show where each comes
//! from.

use crate::core::workspace::Workspace;
use eframe::egui;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Where a setting's value comes from, for people.
fn source(ws: &Workspace, key: &str) -> &'static str {
    match ws.session.settings.all.iter().find(|s| s.key == key) {
        Some(s) if s.default => "default",
        Some(s) if s.scope == "project" => "this project",
        Some(_) => "your preferences",
        None => "",
    }
}

/// A dialog window, first placed at the top of `view` (the 3D view's
/// rectangle), clear of the menus and panels.
pub fn window(title: &str, view: egui::Rect) -> egui::Window<'_> {
    egui::Window::new(title)
        .pivot(egui::Align2::CENTER_TOP)
        .default_pos(view.center_top() + egui::vec2(0.0, 16.0))
}

fn about(ws: &Workspace, key: &str) -> String {
    ws.session
        .settings
        .all
        .iter()
        .find(|s| s.key == key)
        .map_or_else(String::new, |s| s.about.clone())
}

/// A setting chosen from a list.
fn choice(ui: &mut egui::Ui, ws: &mut Workspace, key: &str, label: &str, options: &[&str]) {
    let current = ws.session.settings.text(key, "").to_owned();
    let name = crate::ui::form::label(ui, label, false).on_hover_text(about(ws, key));
    let mut picked = None;
    egui::ComboBox::from_id_salt(key)
        .selected_text(&current)
        .show_ui(ui, |ui| {
            for o in options {
                if ui.selectable_label(current == *o, *o).clicked() && current != *o {
                    picked = Some(*o);
                }
            }
        })
        .response
        .labelled_by(name.id);
    ui.weak(source(ws, key));
    ui.end_row();
    if let Some(o) = picked {
        ws.set_config(key, json!(o));
    }
}

/// The app's size (`ui.scale`): its steps as percentages, each written
/// as the number it is.
fn scale(ui: &mut egui::Ui, ws: &mut Workspace) {
    let key = "ui.scale";
    let now = f64::from(crate::ui::app::scale_of(
        ws.session.settings.get(key).unwrap_or(&json!(1.0)),
    ));
    let percent = |s: f64| format!("{:.0} %", s * 100.0);
    let name = crate::ui::form::label(ui, "UI scale", false).on_hover_text(about(ws, key));
    let mut picked = None;
    egui::ComboBox::from_id_salt(key)
        .selected_text(percent(now))
        .show_ui(ui, |ui| {
            for s in SCALES {
                if ui.selectable_label(now == s, percent(s)).clicked() && now != s {
                    picked = Some(s);
                }
            }
        })
        .response
        .labelled_by(name.id);
    ui.weak(source(ws, key));
    ui.end_row();
    if let Some(s) = picked {
        ws.set_config(key, json!(s));
    }
}

/// The sizes Preferences offers (View > Zoom in and Zoom out step by an
/// eighth between them).
const SCALES: [f64; 8] = [0.75, 0.875, 1.0, 1.125, 1.25, 1.5, 1.75, 2.0];

/// A setting that is on or off. Returns whether it was changed.
fn toggle(ui: &mut egui::Ui, ws: &mut Workspace, key: &str, label: &str) -> bool {
    let mut on = ws
        .session
        .settings
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let name = crate::ui::form::label(ui, label, false).on_hover_text(about(ws, key));
    let changed = ui.checkbox(&mut on, "").labelled_by(name.id).changed();
    if changed {
        ws.set_config(key, json!(on));
    }
    ui.weak(source(ws, key));
    ui.end_row();
    changed
}

/// A whole number in a range, sent when its field is left.
fn number(
    ui: &mut egui::Ui,
    ws: &mut Workspace,
    key: &'static str,
    label: &str,
    range: (i64, i64),
) {
    let stored = ws
        .session
        .settings
        .get(key)
        .and_then(Value::as_i64)
        .unwrap_or(range.0);
    let name = crate::ui::form::label(ui, label, false).on_hover_text(about(ws, key));
    if let Some(n) = number_field(ui, key, name.id, stored, range) {
        ws.set_config(key, json!(n));
    }
    ui.weak(source(ws, key));
    ui.end_row();
}

/// The numbers being typed or dragged and not saved yet, by their
/// settings: each number, and whether its field was drawn this frame and
/// still has it.
#[derive(Clone, Default)]
struct Numbers(BTreeMap<&'static str, (i64, bool)>);

/// The field: the number to save, once, when it is let go of or left.
/// While it is typed nothing is, since each key gives another number
/// (`5`, `51`, `512`) and one below the range its least. Esc, or a field
/// left with no number in it, leaves the setting as it was.
fn number_field(
    ui: &mut egui::Ui,
    key: &'static str,
    name: egui::Id,
    stored: i64,
    range: (i64, i64),
) -> Option<i64> {
    let mut all = numbers(ui.ctx());
    let kept = all.0.remove(key).map(|(n, _)| n);
    let mut n = kept.unwrap_or(stored);
    let unread = std::cell::Cell::new(false);
    let read = |text: &str| {
        let n = ryu_app::number::read(text);
        unread.set(n.is_none());
        Some(n.unwrap_or(stored as f64))
    };
    let field = egui::DragValue::new(&mut n)
        .range(range.0..=range.1)
        .custom_parser(read);
    let r = ui.add(field).labelled_by(name);
    let kept = match unread.get() {
        true => None,
        false => kept.or(r.changed().then_some(n)).map(|_| n),
    };
    let held = r.dragged() || r.has_focus();
    if let Some(n) = kept.filter(|_| held) {
        all.0.insert(key, (n, true));
    }
    ui.data_mut(|d| d.insert_temp(numbers_id(), all));
    let left = ui.input(|i| i.key_pressed(egui::Key::Escape));
    kept.filter(|n| !held && !left && *n != stored)
}

fn numbers_id() -> egui::Id {
    egui::Id::unique("settings' numbers")
}

fn numbers(ctx: &egui::Context) -> Numbers {
    ctx.data(|d| d.get_temp(numbers_id())).unwrap_or_default()
}

/// Once a frame, after the dialog: the numbers whose fields went before
/// they were left, the dialog closed under them.
fn numbers_left(ctx: &egui::Context) -> Vec<(&'static str, i64)> {
    let mut all = numbers(ctx);
    if all.0.is_empty() {
        return Vec::new();
    }
    let mut left = Vec::new();
    all.0.retain(|key, (n, held)| {
        let drawn = std::mem::take(held);
        if !drawn {
            left.push((*key, *n));
        }
        drawn
    });
    ctx.data_mut(|d| d.insert_temp(numbers_id(), all));
    left
}

/// A line of text, sent when it is entered or loses focus changed.
/// Returns whether it was sent.
fn text(ui: &mut egui::Ui, ws: &mut Workspace, key: &str, label: &str, hint: &str) -> bool {
    let id = ui.make_persistent_id(("setting", key));
    let stored = ws.session.settings.text(key, "").to_owned();
    let mut t = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or(stored.clone());
    let name = crate::ui::form::label(ui, label, false).on_hover_text(about(ws, key));
    let r = ui
        .add(egui::TextEdit::singleline(&mut t).hint_text(hint))
        .labelled_by(name.id);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, t.clone()));
    }
    let sent = r.lost_focus() && t.trim() != stored;
    if sent {
        ws.set_config(key, json!(t.trim()));
    }
    if !r.has_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    ui.weak(source(ws, key));
    ui.end_row();
    sent
}

/// The shared cache: its server, whether this machine writes to it, the
/// token it is sent (kept in a file of its own, never with the
/// preferences) and what it has done.
fn shared_cache(ui: &mut egui::Ui, ws: &mut Workspace) {
    ui.label("Shared cache")
        .on_hover_text("A server your team shares results and meshes through, so what one machine built no other builds again");
    crate::ui::form::plain_grid("shared cache", 3)
        .num_columns(3)
        .show(ui, |ui| {
            let mut changed = text(
                ui,
                ws,
                "cache.remote",
                "Shared cache server",
                "https://cache.example.com",
            );
            changed |= toggle(ui, ws, "cache.remote_write", "Send what I build");
            // Read again every two seconds while shown, so the remote's
            // state follows what the daemon does (#448).
            let at = ui.make_persistent_id("cache read at");
            let now = ui.input(|i| i.time);
            let last = ui.data(|d| d.get_temp::<f64>(at));
            if changed || last.is_none_or(|t| now - t >= 2.0) {
                ws.read_cache();
                ui.data_mut(|d| d.insert_temp(at, now));
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(2));
            let id = ui.make_persistent_id("cache token");
            let mut token = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
            let name = ui.label("Token");
            let r = ui
                .add(egui::TextEdit::singleline(&mut token).password(true))
                .labelled_by(name.id);
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(id, token.clone()));
            }
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(
                        !token.trim().is_empty(),
                        ryu_app::buttons::main(!token.trim().is_empty(), "Save token"),
                    )
                    .clicked()
                {
                    ws.login_cache(&token);
                    ui.data_mut(|d| d.remove::<String>(id));
                }
                let stored = ws
                    .session
                    .cache
                    .as_ref()
                    .is_some_and(|c| c["remote"]["token"] == true)
                    || ws
                        .session
                        .cache_token
                        .as_ref()
                        .is_some_and(|t| t["token"] == "file");
                if ui
                    .add_enabled(stored, egui::Button::new("Forget token"))
                    .clicked()
                {
                    ws.logout_cache();
                }
            });
            ui.end_row();
        });
    ui.weak(shared_text(ws.session.cache.as_ref()));
    if let Some(t) = &ws.session.cache_token {
        ui.weak(token_text(t));
    }
}

/// What the shared cache has done, as the Preferences window says it.
pub fn shared_text(stats: Option<&Value>) -> String {
    let Some(r) = stats.map(|s| &s["remote"]) else {
        return "reading…".to_owned();
    };
    if r["enabled"] != true {
        return match (r["url"].as_str(), r["note"].as_str()) {
            (Some(url), Some(note)) => format!("{url} isn't used: {note}"),
            _ => "None set: this machine builds what it lacks itself".to_owned(),
        };
    }
    let n = |k: &str| r[k].as_u64().unwrap_or_default();
    let state = match r["problem"]["message"].as_str() {
        Some(m) => format!("skipped for now: {m}"),
        None if r["write"] == true => "reading and sending".to_owned(),
        None => "reading only".to_owned(),
    };
    format!(
        "{}, {state}: {} read, {} sent, {} bad",
        r["url"].as_str().unwrap_or_default(),
        n("hits"),
        n("puts"),
        n("bad")
    )
}

/// What storing or removing the token did, as the Preferences window says
/// it.
pub fn token_text(answer: &Value) -> String {
    if let Some(m) = answer["error"]["message"].as_str() {
        return format!("Not saved: {m}");
    }
    if answer["token"].is_null() {
        return "No token stored".to_owned();
    }
    let removed = answer["removed"] == true;
    let source = match answer["overridden_by"].as_str() {
        Some(var) if removed => format!("Removed; {var} is still sent"),
        Some(var) => format!("Saved, but {var} is sent instead"),
        None => "Saved".to_owned(),
    };
    match (
        &answer["server"]["write"],
        answer["server"]["error"]["message"].as_str(),
    ) {
        (Value::Bool(true), _) => format!("{source}: the server lets it read and write"),
        (Value::Bool(false), _) => format!("{source}: the server lets it read only"),
        (_, Some(m)) => format!("{source}; the server says: {m}"),
        _ => source,
    }
}

/// The project's settings: only what rebuilding or understanding the
/// model needs.
pub fn settings(ctx: &egui::Context, ws: &mut Workspace, open: &mut bool, view: egui::Rect) {
    window("Project settings", view)
        .open(open)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label("Saved in this project's ryucad.json, so they travel with it in Git.");
            if let crate::core::modes::Gate::Refuse(why) = ws.control("config.set") {
                ui.weak(why);
                ui.disable();
            }
            crate::ui::form::plain_grid("project settings", 3)
                .num_columns(3)
                .show(ui, |ui| {
                    choice(
                        ui,
                        ws,
                        "default_unit",
                        "Default unit",
                        &["mm", "cm", "m", "um", "in", "ft"],
                    );
                });
            ui.weak(
                "Bare numbers in feature files take this unit; values already written keep theirs.",
            );
        });
}

/// This user's preferences, on this machine.
pub fn preferences(ctx: &egui::Context, ws: &mut Workspace, open: &mut bool, view: egui::Rect) {
    // Near the window's top, not the viewport's: it is the tallest
    // dialog, and below the toolbar its last rows ran past a 1000-point
    // window once rotation's preferences joined it (35.B).
    let top = ctx.content_rect().top() + 40.0;
    window("Preferences", view)
        .default_pos(egui::pos2(view.center().x, top))
        .open(open)
        .resizable(false)
        .show(ctx, |ui| {
            ui.label("Saved for you on this machine; projects don't carry them.");
            for w in ws.session.settings.warnings.clone() {
                ui.colored_label(ui.visuals().warn_fg_color, w);
            }
            crate::ui::form::plain_grid("preferences", 3)
                .num_columns(3)
                .show(ui, |ui| {
                    choice(
                        ui,
                        ws,
                        "ui.style",
                        "Style",
                        &["drafting", "graphite", "studio"],
                    );
                    choice(ui, ws, "ui.theme", "Theme", &["system", "light", "dark"]);
                    choice(ui, ws, "ui.contrast", "Contrast", &["normal", "high"]);
                    scale(ui, ws);
                    choice(
                        ui,
                        ws,
                        "ui.navigation",
                        "Mouse navigation",
                        &["ryucad", "solidworks", "onshape"],
                    );
                    choice(ui, ws, "ui.orbit", "Rotation", &["free", "turntable"]);
                    // The turntable's axis only matters for a turntable.
                    if ws.session.settings.text("ui.orbit", "free") == "turntable" {
                        choice(ui, ws, "ui.orbit_up", "Turntable axis", &["z", "y"]);
                    }
                    choice(ui, ws, "ui.orbit_pivot", "Rotation centre", &["centre", "cursor"]);
                    choice(ui, ws, "ui.motion", "Camera motion", &["animate", "reduce"]);
                    toggle(ui, ws, "ui.glide", "Glide after a drag");
                    toggle(ui, ws, "view.follow_work", "Follow agents' work");
                    choice(
                        ui,
                        ws,
                        "display.quality",
                        "Display quality",
                        &["coarse", "normal", "fine"],
                    );
                    toggle(ui, ws, "display.edges", "Draw edges");
                    toggle(ui, ws, "display.sketches", "Draw sketches");
                    toggle(ui, ws, "display.datums", "Draw datums, paths and helices");
                    toggle(ui, ws, "display.threads", "Draw cosmetic threads");
                    toggle(ui, ws, "display.annotations", "Draw annotations' pins");
                    toggle(ui, ws, "display.assumptions", "Draw uncertainty marks");
                    toggle(ui, ws, "display.nav_cube", "Navigation cube");
                    toggle(ui, ws, "display.triad", "Axis triad");
                    toggle(ui, ws, "display.origin", "Origin axes and planes");
                    number(
                        ui,
                        ws,
                        "display.mesh_cache_mib",
                        "Mesh cache (MiB)",
                        (16, 65536),
                    );
                    number(
                        ui,
                        ws,
                        "daemon.poll_ms",
                        "Check files every (ms)",
                        (50, 5000),
                    );
                });
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("Disk cache");
                ui.weak(cache_text(ws.session.cache.as_ref()));
                let enabled = ws.session.cache.as_ref().is_some_and(|c| c["enabled"] == true);
                if ui
                    .add_enabled(enabled, egui::Button::new("Clear cache"))
                    .on_hover_text("Results and meshes every project on this machine reuses; anything cleared is rebuilt when next needed")
                    .clicked()
                {
                    ws.clear_cache();
                }
            });
            ui.separator();
            shared_cache(ui, ws);
        });
    for (key, n) in numbers_left(ctx) {
        ws.set_config(key, json!(n));
    }
}

/// What the disk cache holds, as the Preferences window says it.
pub fn cache_text(stats: Option<&serde_json::Value>) -> String {
    let Some(s) = stats else {
        return "reading…".to_owned();
    };
    if s["enabled"] != true {
        return "none on this machine".to_owned();
    }
    let mib = |b: &serde_json::Value| b.as_u64().unwrap_or_default() as f64 / f64::from(1 << 20);
    format!(
        "{} entries, {:.1} MiB of {:.0} MiB",
        s["entries"].as_u64().unwrap_or_default(),
        mib(&s["bytes"]),
        mib(&s["max_bytes"])
    )
}

/// Tools > Check interference: the pairs of the shown assembly's solids
/// that share a volume, each with a Show button (the pair's touched
/// faces, to frame), how many only touch, and those that couldn't be
/// checked. Stale once the assembly changes, until Check again. Returns
/// the faces to frame when Show is pressed.
pub fn interference(
    ctx: &egui::Context,
    ws: &mut Workspace,
    open: &mut bool,
    view: egui::Rect,
) -> Option<Vec<String>> {
    let mut show = None;
    let mut again = false;
    window("Interference", view)
        .open(open)
        .default_width(420.0)
        .show(ctx, |ui| {
            let Some(i) = &ws.assembly.interference else {
                ui.label("Show an assembly, then check it.");
                return;
            };
            ui.label(format!("Assembly {}", i.part));
            again = ui.button("Check again").clicked();
            if i.stale {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    "The assembly changed since this check.",
                );
            }
            ui.separator();
            if !i.loaded {
                ui.spinner();
                return;
            }
            if let Some(e) = &i.error {
                ui.colored_label(ui.visuals().error_fg_color, &e.message);
                return;
            }
            if i.pairs.is_empty() {
                ui.label("No instances interfere.");
            }
            for p in &i.pairs {
                ui.horizontal(|ui| {
                    ui.label(p.label(&i.part));
                    if !i.stale && ui.small_button("Show").clicked() {
                        show = Some(p.faces.clone());
                    }
                });
            }
            if i.touching > 0 {
                ui.label(format!("{} pair(s) only touch.", i.touching));
            }
            for (a, b) in &i.unchecked {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{a} and {b} couldn't be checked"),
                );
            }
            ui.weak("Volumes are estimated from meshes.");
        });
    if again {
        ws.check_interference();
    }
    show
}

/// A panel's lines: label, then value, in a grid.
fn line_grid(ui: &mut egui::Ui, id: &str, lines: &[(String, String)]) {
    egui::Grid::new(id)
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for (label, value) in lines {
                ui.label(label);
                ui.label(value);
                ui.end_row();
            }
        });
}

/// Tools > Measure, while on: what the picks measured, with Copy. Esc or
/// closing it leaves the tool.
pub fn measure(ctx: &egui::Context, ws: &mut Workspace, view: egui::Rect) {
    use crate::core::measure::{Options, pick_text};
    let mut open = ws.view.measure.on;
    if !open {
        return;
    }
    /// What the window asks for, done once it is drawn.
    enum Do {
        Unpick(serde_json::Value),
        Keep,
        Save(String),
        Copy(String),
        Remeasure(Options),
        Forget(usize),
        Open(serde_json::Value),
    }
    let mut todo = Vec::new();
    let frames = crate::core::measure::frame_choices(&ws.model);
    window("Measure", view)
        .open(&mut open)
        .default_width(380.0)
        .show(ctx, |ui| {
            let t = &ws.view.measure;
            // The picks, each with Remove.
            if t.picks.is_empty() {
                ui.label("Click faces, edges, vertices or points to measure (up to 8). Alt+click offers an entity's snap points; Tools > Points only keeps to points.");
            }
            for p in &t.picks {
                ui.horizontal(|ui| {
                    ui.monospace(pick_text(p));
                    if ui.small_button("Remove").clicked() {
                        todo.push(Do::Unpick(p.clone()));
                    }
                });
            }
            // The current result, or the preview.
            if !t.picks.is_empty() {
                ui.separator();
                if let Some(e) = &t.error {
                    ui.colored_label(ui.visuals().error_fg_color, &e.message);
                } else if let Some(r) = &t.reading {
                    line_grid(ui, "measure lines", &r.lines);
                    ui.horizontal(|ui| {
                        if ui.button("Keep").clicked() {
                            todo.push(Do::Keep);
                        }
                        if ui.button("Copy").clicked() {
                            todo.push(Do::Copy(t.text()));
                        }
                    });
                    // Saved as measures/<id>.json, updated with the model
                    // (35.E).
                    ui.horizontal(|ui| {
                        let key = ui.scope_id().with("measure save name");
                        let mut name = ui
                            .data_mut(|d| d.get_temp::<String>(key))
                            .unwrap_or_else(|| r.label.clone().unwrap_or_default());
                        ui.add(
                            egui::TextEdit::singleline(&mut name)
                                .desired_width(140.0)
                                .hint_text("name"),
                        );
                        if crate::ui::modes::button(ui, ws, "measure.save", "Save")
                            .on_hover_text("Keep it with the project, updated with the model")
                            .clicked()
                        {
                            todo.push(Do::Save(name.clone()));
                        }
                        ui.data_mut(|d| d.insert_temp(key, name));
                    });
                } else {
                    ui.spinner();
                }
            }
            if t.reading.is_none() {
                match &t.preview.shown {
                    Some((_, Ok(r))) => {
                        for (l, v) in &r.lines {
                            ui.weak(format!("{l}: {v}"));
                        }
                    }
                    _ => {
                        if let Some(n) = t.preview.note() {
                            ui.weak(n);
                        }
                    }
                }
            }
            // Options, on demand.
            let mut o = t.options.clone();
            let before = o.clone();
            let header = egui::CollapsingHeader::new("Options")
                .id_salt("measure options")
                .open(Some(o.open))
                .show(ui, |ui| {
                    egui::Grid::new("measure options grid").num_columns(2).show(ui, |ui| {
                        ui.label("Mode");
                        let modes = ["auto", "min", "max", "centre", "min_arc", "max_arc", "projected", "along", "clearance"];
                        let shown = o.mode.clone().unwrap_or_else(|| "auto".into());
                        egui::ComboBox::from_id_salt("measure mode")
                            .selected_text(shown.clone())
                            .show_ui(ui, |ui| {
                                for m in modes {
                                    if ui.selectable_label(shown == m, m).clicked() {
                                        o.mode = (m != "auto").then(|| m.to_owned());
                                    }
                                }
                            });
                        ui.end_row();
                        ui.label("Direction");
                        match o.onto.clone() {
                            // A direction given (an opened spec's): kept
                            // as it is until cleared.
                            Some(v @ serde_json::Value::Object(_)) => {
                                ui.horizontal(|ui| {
                                    ui.weak(if v["from"] == "screen" {
                                        "the screen, as it was".to_owned()
                                    } else {
                                        v["direction"].to_string()
                                    });
                                    if ui.small_button("Clear").clicked() {
                                        o.onto = None;
                                    }
                                });
                            }
                            other => {
                                let mut d = other
                                    .as_ref()
                                    .and_then(serde_json::Value::as_str)
                                    .unwrap_or_default()
                                    .to_owned();
                                ui.horizontal(|ui| {
                                    for axis in ["x", "y", "z", "screen"] {
                                        if ui.selectable_label(d == axis, axis).clicked() {
                                            d = axis.to_owned();
                                        }
                                    }
                                    ui.add(
                                        egui::TextEdit::singleline(&mut d)
                                            .desired_width(90.0)
                                            .hint_text("a reference"),
                                    );
                                });
                                o.onto = (!d.is_empty()).then(|| serde_json::json!(d));
                            }
                        }
                        ui.end_row();
                        ui.label("In plane");
                        ui.checkbox(&mut o.in_plane, "");
                        ui.end_row();
                        ui.label("Frame");
                        let mut f = o.frame.clone().unwrap_or_default();
                        ui.horizontal(|ui| {
                            let shown = if f.is_empty() {
                                "world".to_owned()
                            } else {
                                f.clone()
                            };
                            egui::ComboBox::from_id_salt("measure frame")
                                .selected_text(shown.clone())
                                .show_ui(ui, |ui| {
                                    for c in &frames {
                                        if ui.selectable_label(*c == shown, c.as_str()).clicked() {
                                            f = c.clone();
                                        }
                                    }
                                });
                            ui.add(
                                egui::TextEdit::singleline(&mut f)
                                    .desired_width(90.0)
                                    .hint_text("a face, view:<name>"),
                            );
                        });
                        o.frame = (!f.is_empty() && f != "world").then_some(f);
                        ui.end_row();
                        ui.label("Unit");
                        let shown = o.unit.clone().unwrap_or_else(|| "default".into());
                        egui::ComboBox::from_id_salt("measure unit")
                            .selected_text(shown.clone())
                            .show_ui(ui, |ui| {
                                if ui.selectable_label(o.unit.is_none(), "default").clicked() {
                                    o.unit = None;
                                }
                                for u in ryucad::units::Unit::ALL {
                                    if ui.selectable_label(shown == u.as_str(), u.as_str()).clicked() {
                                        o.unit = Some(u.as_str().to_owned());
                                    }
                                }
                            });
                        ui.end_row();
                        ui.label("Precision");
                        ui.horizontal(|ui| {
                            let mut on = o.precision.is_some();
                            ui.checkbox(&mut on, "");
                            let mut p = o.precision.unwrap_or(3);
                            ui.add_enabled(on, egui::DragValue::new(&mut p).range(0..=9));
                            o.precision = on.then_some(p);
                        });
                        ui.end_row();
                    });
                });
            if header.header_response.clicked() {
                o.open = !o.open;
            }
            if o != before {
                todo.push(Do::Remeasure(o));
            }
            // Results kept, newest first.
            if !t.results.is_empty() {
                ui.separator();
                ui.strong("Results");
                for (i, k) in t.results.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(k.reading.label.clone().unwrap_or_else(|| k.command()));
                        if ui.small_button("Copy").clicked() {
                            todo.push(Do::Copy(k.text()));
                        }
                        if ui.small_button("Remove").clicked() {
                            todo.push(Do::Forget(i));
                        }
                    });
                }
            }
            // The session's history, reopened.
            if !t.history.is_empty() {
                egui::CollapsingHeader::new("History")
                    .id_salt("measure history")
                    .show(ui, |ui| {
                        for (i, k) in t.history.iter().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(k.reading.label.clone().unwrap_or_default());
                                ui.weak(k.command());
                                if ui.small_button("Open").on_hover_text("Measure it again").clicked() {
                                    todo.push(Do::Open(k.spec.clone()));
                                }
                            });
                            let _ = i;
                        }
                    });
            }
        });
    for d in todo {
        match d {
            Do::Unpick(p) => ws.measure_pick(p),
            Do::Keep => ws.view.measure.keep(),
            Do::Save(name) => ws.save_measure(name),
            Do::Copy(text) => ctx.copy_text(text),
            Do::Remeasure(o) => {
                let changed = o.mode != ws.view.measure.options.mode
                    || o.onto != ws.view.measure.options.onto
                    || o.in_plane != ws.view.measure.options.in_plane
                    || o.frame != ws.view.measure.options.frame
                    || o.unit != ws.view.measure.options.unit
                    || o.precision != ws.view.measure.options.precision;
                ws.view.measure.options = o;
                if changed {
                    ws.measure_now();
                }
            }
            Do::Forget(i) => {
                if i < ws.view.measure.results.len() {
                    ws.view.measure.results.remove(i);
                }
            }
            Do::Open(spec) => {
                ws.view.measure.open_spec(&spec);
                ws.measure_now();
            }
        }
    }
    if !open {
        ws.measure_off();
    }
}

/// The opacity's slider and number. Its number is shown rounded, and only
/// passed through stays as it is (#2809).
fn opacity(ui: &mut egui::Ui, opacity: &mut f32) -> egui::Response {
    let name = ui.label("Opacity");
    let id = ui.id().with("opacity typed");
    let shown = ryu_app::number::Shown::new(ui.data(|d| d.get_temp(id)).unwrap_or(false));
    let r = ui.add(
        egui::Slider::new(opacity, 0.05..=1.0)
            .custom_formatter(|n, decimals| shown.write(n, decimals))
            .custom_parser(|text| shown.read(text)),
    );
    // What was typed counts until the number is left.
    let typed = shown.typed() && r.has_focus();
    ui.data_mut(|d| d.insert_temp(id, typed));
    r.labelled_by(name.id)
}

/// Tools > Appearance: the colour and opacity of what is selected (a
/// face, its solid or its part; an occurrence's solid or the occurrences
/// above it), each shown on the model as it is dragged and written once
/// when it is let go (or typed), one undoable change each; the part's
/// material's colour; and Clear, which takes the entry out.
pub fn appearance(ctx: &egui::Context, ws: &mut Workspace, view: egui::Rect) {
    use crate::core::appearance::Preview;
    let mut open = ws.view.appearance.open;
    if !open {
        return;
    }
    // What to do once the window is drawn: preview, write a field, clear.
    let mut preview = None;
    let mut write = None;
    let mut clear = false;
    let released = !ctx.input(|i| i.pointer.any_down());
    let gate = ws.control("appearance.set");
    window("Appearance", view)
        .open(&mut open)
        .default_width(340.0)
        .show(ctx, |ui| {
            let e = &mut ws.view.appearance;
            if e.targets.is_empty() {
                ui.label("Select a face, a solid or an occurrence, or show one part.");
                return;
            }
            match &gate {
                crate::core::modes::Gate::Refuse(why) => {
                    ui.weak(*why);
                    ui.disable();
                }
                crate::core::modes::Gate::Propose => {
                    ui.weak("Sent to the agent as a suggestion (Annotate).");
                }
                crate::core::modes::Gate::Send => {}
            }
            let chosen = e.chosen;
            // The label above the box: beside a long reference it wrapped a
            // letter a line (#426).
            let what = ui.label("Colour what");
            egui::ComboBox::from_id_salt("appearance target")
                .selected_text(e.targets[chosen].clone())
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (k, t) in e.targets.clone().iter().enumerate() {
                        ui.selectable_value(&mut e.chosen, k, t);
                    }
                })
                .response
                .labelled_by(what.id);
            if e.chosen != chosen {
                e.dragging = None;
            }
            ui.horizontal(|ui| {
                let name = ui.label("Colour");
                let r = egui::color_picker::color_edit_button_srgb(ui, &mut e.colour)
                    .labelled_by(name.id);
                if r.changed() {
                    e.typed = e.hex();
                    preview = Some(Preview {
                        colour: Some(e.colour.map(|c| f32::from(c) / 255.0)),
                        opacity: None,
                    });
                }
                let hex = ui.label("Hex");
                let r = ui
                    .add(egui::TextEdit::singleline(&mut e.typed).desired_width(80.0))
                    .labelled_by(hex.id);
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && e.take_typed()
                {
                    write = Some("colour");
                }
            });
            let r = opacity(ui, &mut e.opacity);
            if r.changed() {
                preview = Some(Preview {
                    colour: None,
                    opacity: Some(e.opacity),
                });
            }
            if r.drag_stopped() || (r.changed() && !r.dragged()) {
                write = Some("opacity");
            }
            if e.from_file {
                ui.label("From the STEP file");
                ui.weak(
                    "A colour set here is drawn over it; ryucad colour <part> --no-file-styles leaves the file's colours out.",
                );
            }
            ui.horizontal(|ui| {
                if ui.button("Use material colour").clicked() {
                    write = Some("material");
                }
                if ui.button("Clear").clicked() {
                    clear = true;
                }
            });
            if let Some(err) = &e.error {
                ui.colored_label(ui.visuals().error_fg_color, &err.message);
            }
            ui.weak("Colours are kept in Git, in the part's appearance.json: ryucad colour.");
        });
    if let Some(p) = preview {
        ws.preview_appearance(p);
    }
    // A colour dragged in the picker is written when the pointer is let go.
    if write.is_none()
        && released
        && ws
            .view
            .appearance
            .dragging
            .is_some_and(|d| d.colour.is_some())
    {
        write = Some("colour");
    }
    if let Some(field) = write {
        ws.write_appearance(field);
    }
    if clear {
        ws.clear_appearance();
    }
    if !open {
        ws.close_appearance();
    }
}

/// Tools > Mass properties: the weighed solid, part or assembly's values,
/// each part's material and mass, and the warnings. Weigh again takes
/// the selection (or what is shown) anew.
pub fn mass(ctx: &egui::Context, ws: &mut Workspace, open: &mut bool, view: egui::Rect) {
    let mut again = None;
    window("Mass properties", view)
        .open(open)
        .default_width(380.0)
        .show(ctx, |ui| {
            let Some(m) = &ws.view.mass else {
                ui.label("Select a solid, or show a part or assembly.");
                return;
            };
            ui.label(format!("Of {}", m.of));
            if ui.button("Weigh again").clicked() {
                again = ws.mass_target();
            }
            ui.separator();
            if !m.loaded {
                ui.spinner();
                return;
            }
            if let Some(e) = &m.error {
                ui.colored_label(ui.visuals().error_fg_color, &e.message);
                return;
            }
            line_grid(ui, "mass lines", &m.lines);
            if !m.parts.is_empty() {
                ui.separator();
                line_grid(ui, "mass parts", &m.parts);
            }
            for w in &m.warnings {
                ui.colored_label(ui.visuals().warn_fg_color, w);
            }
            ui.weak("Materials and their densities are in materials.json: ryucad materials set.");
        });
    if let Some(of) = again {
        ws.weigh(&of);
    }
}

/// Tools > Clearance: the shown assembly's pairs of solids, closest
/// first, each with a Show button (both nearest points, to frame); those
/// that couldn't be measured. Returns the points to frame when Show is
/// pressed.
pub fn clearance(
    ctx: &egui::Context,
    ws: &mut Workspace,
    open: &mut bool,
    view: egui::Rect,
) -> Option<Vec<[f64; 3]>> {
    let mut show = None;
    let mut again = false;
    window("Clearance", view)
        .open(open)
        .default_width(440.0)
        .show(ctx, |ui| {
            let Some(c) = &mut ws.assembly.clearance else {
                ui.label("Show an assembly, then measure its clearance.");
                return;
            };
            ui.label(format!("Assembly {}", c.part));
            again = ui.button("Measure again").clicked();
            ui.separator();
            if !c.loaded {
                ui.spinner();
                return;
            }
            if let Some(e) = &c.error {
                ui.colored_label(ui.visuals().error_fg_color, &e.message);
                return;
            }
            if c.gaps.is_empty() {
                ui.label("No instances come within a hundredth of the assembly's size.");
            }
            for (k, g) in c.gaps.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(g.label(&c.part));
                    if ui.small_button("Show").clicked() {
                        show = Some((k, g.points.to_vec()));
                    }
                });
            }
            for (a, b) in &c.unchecked {
                ui.colored_label(
                    ui.visuals().warn_fg_color,
                    format!("{a} and {b} couldn't be measured"),
                );
            }
            ui.weak("Pairs at 0 touch or interfere: Tools > Check interference says which.");
        });
    if again {
        ws.check_clearance();
    }
    let (k, points) = show?;
    if let Some(c) = &mut ws.assembly.clearance {
        c.shown = Some(k);
    }
    Some(points)
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    /// The number stored, every one saved, and whether the dialog is open.
    type State = (i64, Vec<i64>, bool);

    fn field() -> Harness<'static, State> {
        let mut h = Harness::builder().build_ui_state(
            |ui, (stored, saved, open): &mut State| {
                let mut save = Vec::new();
                if *open {
                    let name = ui.label("Mesh cache");
                    if let Some(n) = number_field(ui, "mib", name.id, *stored, (16, 65536)) {
                        save.push(n);
                    }
                }
                save.extend(numbers_left(ui.ctx()).into_iter().map(|(_, n)| n));
                for n in save {
                    *stored = n;
                    saved.push(n);
                }
                let _ = ui.button("elsewhere");
            },
            (1024, Vec::new(), true),
        );
        h.run_steps(2);
        h
    }

    /// Types `text` over the number, a key at a time; `<` deletes one.
    fn typed(h: &mut Harness<'_, State>, text: &str) {
        h.get_by_role(egui::accesskit::Role::SpinButton).click();
        h.run_steps(3);
        for c in text.chars() {
            match c {
                '<' => h.key_press(egui::Key::Backspace),
                c => h.event(egui::Event::Text(c.to_string())),
            }
            h.run_steps(2);
        }
        let saved = &h.state().1;
        assert!(saved.is_empty(), "{text}: saved while typed: {saved:?}");
    }

    type Leave = fn(&mut Harness<'_, State>);
    const WAYS: [(&str, Leave); 5] = [
        ("Enter", |h| h.key_press(egui::Key::Enter)),
        ("Tab", |h| h.key_press(egui::Key::Tab)),
        ("a click", |h| h.get_by_label("elsewhere").click()),
        ("closing the dialog", |h| h.state_mut().2 = false),
        ("Esc", |h| h.key_press(egui::Key::Escape)),
    ];

    /// Typing 512 saves 512 once, not 16 (the least, for `5`) and 51 on
    /// the way, however the field is left; Esc saves nothing.
    #[test]
    fn a_typed_setting_is_saved_once_when_its_field_is_left() {
        for (how, leave) in WAYS {
            let mut h = field();
            typed(&mut h, "512");
            leave(&mut h);
            h.run_steps(4);
            let want: &[i64] = if how == "Esc" { &[] } else { &[512] };
            assert_eq!(h.state().1, want, "{how}");
        }
    }

    /// The opacity's number passed through with Tab stays as it is, and one
    /// typed is taken.
    #[test]
    fn an_opacity_only_passed_through_is_left_whole() {
        let mut h = Harness::builder().build_ui_state(
            |ui, (o, changes): &mut (f32, usize)| {
                *changes += usize::from(opacity(ui, o).changed());
                let _ = ui.button("elsewhere");
            },
            (1.0 / 3.0, 0),
        );
        h.run_steps(2);
        for _ in 0..4 {
            h.key_press(egui::Key::Tab);
            h.run_steps(3);
        }
        assert_eq!(*h.state(), (1.0 / 3.0, 0));
        (h.get_all_by_role(egui::accesskit::Role::SpinButton).last())
            .unwrap()
            .click();
        h.run_steps(3);
        h.event(egui::Event::Text("0.5".to_owned()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().0, 0.5);
    }

    #[test]
    fn rv_opacity_deleted_digit() {
        let mut bad = 0;
        for text in ["0.53125<", "0.53125", "0.28125<", "0.5004<", "0.504<", "0.54<", "0.50004<", "0.123", "0.3333", "0.1234<", "0.333"] {
            let mut h = Harness::builder().build_ui_state(
                |ui, o: &mut f32| {
                    opacity(ui, o);
                    let _ = ui.button("elsewhere");
                },
                1.0 / 3.0,
            );
            h.run_steps(2);
            (h.get_all_by_role(egui::accesskit::Role::SpinButton).last()).unwrap().click();
            h.run_steps(3);
            for c in text.chars() {
                match c {
                    '<' => h.key_press(egui::Key::Backspace),
                    c => h.event(egui::Event::Text(c.to_string())),
                }
                h.run_steps(2);
            }
            h.key_press(egui::Key::Tab);
            h.run_steps(3);
            let n = text.matches('<').count();
            let want: f32 = text[..text.len() - 2 * n].parse().unwrap();
            bad += usize::from(*h.state() != want);
            println!("RV opacity {text}: got {} want {want} {}", h.state(), if *h.state() == want { "ok" } else { "WRONG" });
        }
        assert_eq!(bad, 0);
    }

    /// A digit typed past what the opacity shows and deleted again is gone.
    /// The next pass through leaves what was typed whole.
    /// (0.53125 is exact as an `f32`: egui takes any other for a number
    /// changed by something else, and shows it rounded at once.)
    #[test]
    fn a_digit_deleted_from_an_opacity_is_not_kept() {
        for (text, want) in [("0.53125<", 0.5312), ("0.53125", 0.53125)] {
            let mut h = Harness::builder().build_ui_state(
                |ui, o: &mut f32| {
                    opacity(ui, o);
                },
                1.0,
            );
            h.run_steps(2);
            (h.get_all_by_role(egui::accesskit::Role::SpinButton).last())
                .unwrap()
                .click();
            h.run_steps(3);
            for c in text.chars() {
                match c {
                    '<' => h.key_press(egui::Key::Backspace),
                    c => h.event(egui::Event::Text(c.to_string())),
                }
                h.run_steps(2);
            }
            h.key_press(egui::Key::Enter);
            h.run_steps(3);
            assert_eq!(*h.state(), want, "{text}");
            for _ in 0..4 {
                h.key_press(egui::Key::Tab);
                h.run_steps(3);
            }
            assert_eq!(*h.state(), want, "{text}, passed through");
        }
    }

    /// A field left empty leaves the setting as it was.
    #[test]
    fn an_emptied_setting_is_left_as_it_was() {
        for (how, leave) in WAYS {
            let mut h = field();
            typed(&mut h, "99<<");
            leave(&mut h);
            h.run_steps(4);
            assert!(h.state().1.is_empty(), "{how}: {:?}", h.state().1);
        }
    }

    /// A dragged one is saved once, when it is let go.
    #[test]
    fn a_dragged_setting_is_saved_when_let_go() {
        let mut h = field();
        let at = (h.get_by_role(egui::accesskit::Role::SpinButton))
            .rect()
            .center();
        h.drag_at(at);
        h.run_steps(2);
        for x in [10.0, 20.0, 30.0] {
            h.hover_at(at + egui::vec2(x, 0.0));
            h.run_steps(2);
        }
        assert!(h.state().1.is_empty(), "saved while dragged");
        h.drop_at(at + egui::vec2(30.0, 0.0));
        h.run_steps(4);
        assert_eq!(h.state().1.len(), 1, "{:?}", h.state().1);
        assert!(h.state().1[0] > 1024);
    }
}
