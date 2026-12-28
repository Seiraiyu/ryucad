//! The Rules tile (ryueda 19.D): a thin view over `core::rules`. The tree
//! on the left (the board's defaults, each class, each scoped rule, the
//! preset, ERC and lint), the chosen node's page on the right: each rule
//! as written and resolved with its source and the preset's floor, a
//! field to edit it in any unit, what the edit would add to and take off
//! the board's DRC, and Apply.

use crate::core::rules::{Control, Node, member_edit, mm};
use crate::core::window::Window;
use eframe::egui;
use std::time::Instant;

pub fn show(ui: &mut egui::Ui, w: &mut Window) {
    let greyed = w.rules.error.is_some();
    if let Some(e) = &w.rules.error {
        ui.colored_label(ui.visuals().error_fg_color, format!("Rules: {}", e.message));
    }
    ui.add_enabled_ui(!greyed, |ui| {
        // Narrower than the tree and a page's rows: the tree above the
        // page, so the page's fields stay inside the tile.
        if ui.available_width() < TREE_WIDTH + PAGE_WIDTH {
            egui::ScrollArea::vertical()
                .id_salt("rules-tree")
                .max_height(ui.available_height() * 0.4)
                .show(ui, |ui| tree(ui, w));
            ui.separator();
            page_area(ui, w);
            return;
        }
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(TREE_WIDTH);
                egui::ScrollArea::vertical()
                    .id_salt("rules-tree")
                    .show(ui, |ui| tree(ui, w));
            });
            ui.separator();
            ui.vertical(|ui| {
                page_area(ui, w);
            });
        });
    });
}

/// The tree's column, beside the page.
const TREE_WIDTH: f32 = 180.0;

/// About what a rule set's rows take: a label, the field, what it
/// resolves to and its floor.
const PAGE_WIDTH: f32 = 420.0;
/// A rule row's value field or choice: one width for both, so the grid
/// keeps its Resolved and Floor columns inside the tile.
const VALUE_WIDTH: f32 = 64.0;

fn tree(ui: &mut egui::Ui, w: &mut Window) {
    new_rule(ui, w);
    new_class(ui, w);
    ui.separator();
    for (node, title) in w.rules.tree() {
        let chosen = w.rules.chosen.as_ref() == Some(&node);
        if ui.selectable_label(chosen, title).clicked() {
            w.rules.choose(node);
        }
    }
}

/// The chosen page: a rule set's scrolls its rows itself, under its
/// pinned Apply; every other page scrolls whole.
fn page_area(ui: &mut egui::Ui, w: &mut Window) {
    if matches!(w.rules.chosen, Some(Node::Board | Node::Class(_))) {
        page(ui, w);
    } else {
        egui::ScrollArea::both()
            .id_salt("rules-page")
            .show(ui, |ui| page(ui, w));
    }
}

fn page(ui: &mut egui::Ui, w: &mut Window) {
    why(ui, w);
    let Some(n) = w.rules.chosen.clone() else {
        ui.weak("Choose rules on the left");
        return;
    };
    match &n {
        Node::Board | Node::Class(_) => set_page(ui, w, &n),
        Node::Scoped(id) => scoped(ui, w, id),
        Node::Preset => preset(ui, w),
        Node::Erc => erc(ui, w),
        Node::Lint => lint(ui, w),
    }
}

/// A rule set's page: one row a rule.
fn set_page(ui: &mut egui::Ui, w: &mut Window, n: &Node) {
    let unit = w.unit;
    let rows = w.rules.page(n);
    // The preview, Apply and Revert, and a class's members stay above the
    // rows, which scroll on their own: the catalogue's rows run past the
    // tile (23.F review), and nothing that writes may need a scroll.
    // Untouched rows aren't edits before the pinned part is drawn either,
    // or it would show "Checking…" for a frame and move the rows.
    w.rules.edits.retain(|k, t| {
        rows.iter()
            .find(|r| r.key == *k)
            .is_none_or(|r| r.shown != *t)
    });
    let fault = rows.iter().find_map(|r| {
        let why = w.rules.local_fault(r, w.rules.edits.get(&r.key)?, unit)?;
        Some(format!("{}: {why}", r.label))
    });
    preview(ui, w, fault.as_deref());
    let faults = fault.is_some();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !w.rules.edits.is_empty() && !faults,
                egui::Button::new("Apply"),
            )
            .clicked()
        {
            w.apply_rules();
        }
        if ui
            .add_enabled(!w.rules.edits.is_empty(), egui::Button::new("Revert"))
            .clicked()
        {
            w.rules.edits.clear();
            w.rules.preview = None;
        }
    });
    if let Node::Class(id) = n {
        class_extras(ui, w, id);
    }
    ui.separator();
    let mut edited = false;
    egui::ScrollArea::both()
        .id_salt("rules-rows-scroll")
        .auto_shrink([false, true])
        .show(ui, |ui| {
            egui::Grid::new("rules-rows")
                .striped(true)
                .num_columns(4)
                // The catalogue's longest labels wrap rather than push Resolved
                // and Floor off the tile (23.F review).
                .max_col_width(150.0)
                .show(ui, |ui| {
                    ui.strong("Rule");
                    ui.strong("Value");
                    ui.strong("Resolved");
                    ui.strong("Floor");
                    ui.end_row();
                    let mut form: Option<&str> = None;
                    for row in &rows {
                        // A structured rule's fields under its heading (ryueda 23.F).
                        if row.form.as_deref() != form {
                            form = row.form.as_deref();
                            if let Some(f) = form {
                                ui.strong(f.replace('_', " "));
                                ui.end_row();
                            }
                        }
                        ui.label(&row.label);
                        let mut text = w
                            .rules
                            .edits
                            .get(&row.key)
                            .cloned()
                            .unwrap_or_else(|| row.shown.clone());
                        match &row.control {
                            Control::Choice(values) => {
                                let before = text.clone();
                                let shown = if text.is_empty() {
                                    "unset"
                                } else {
                                    text.as_str()
                                }
                                .to_owned();
                                // As narrow as a text field, so the Resolved and
                                // Floor columns stay on the tile (23.F review).
                                let r = egui::ComboBox::from_id_salt(("rule", row.key.as_str()))
                                    .width(VALUE_WIDTH)
                                    .truncate()
                                    .selected_text(shown)
                                    .show_ui(ui, |ui| {
                                        ui.selectable_value(&mut text, String::new(), "unset");
                                        for v in values {
                                            ui.selectable_value(&mut text, v.clone(), v);
                                        }
                                    });
                                let label = row.label.clone();
                                r.response.widget_info(move || {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::ComboBox,
                                        true,
                                        label.clone(),
                                    )
                                });
                                edited |= text != before;
                            }
                            Control::Length | Control::Number(_) => {
                                // What is wrong is said above the rows
                                // (`preview`): beside them it had a
                                // character's width left, and blew the row
                                // up (#2152).
                                let why = w.rules.local_fault(row, &text, unit);
                                let mut edit = egui::TextEdit::singleline(&mut text)
                                    .id(egui::Id::unique(("rule value", n, row.key.as_str())))
                                    .desired_width(VALUE_WIDTH)
                                    .hint_text("unset");
                                if why.is_some() {
                                    edit = edit.text_color(ui.visuals().error_fg_color);
                                }
                                let mut r = ui.add(edit);
                                if let Some(why) = why {
                                    r = r.on_hover_text(why);
                                }
                                r.widget_info(|| {
                                    egui::WidgetInfo::labeled(
                                        egui::Role::TextInput,
                                        true,
                                        row.label.clone(),
                                    )
                                });
                                edited |= r.changed();
                            }
                        }
                        ui.label(match row.resolved {
                            Some(v) => format!("{} ({})", mm(v), row.source),
                            None if !row.shown.is_empty() => {
                                format!("{} ({})", row.shown, row.source)
                            }
                            None if row.form.is_some()
                                && matches!(w.rules.chosen, Some(Node::Class(_))) =>
                            {
                                "inherited".to_owned()
                            }
                            None => "—".to_owned(),
                        });
                        w.rules.edits.insert(row.key.clone(), text.clone());
                        ui.weak(row.floor.map(mm).unwrap_or_default());
                        ui.end_row();
                    }
                });
        });
    // Rows the person didn't touch aren't edits.
    w.rules.edits.retain(|k, t| {
        rows.iter()
            .find(|r| r.key == *k)
            .is_none_or(|r| r.shown != *t)
    });
    if edited {
        w.rules_edited(Instant::now());
    }
}

/// What the edits would add to and take off the board's DRC, or `fault`:
/// what is wrong with a value, for which no dry run is asked (#2152). Its
/// one line is there with nothing to say, so typing moves no row.
fn preview(ui: &mut egui::Ui, w: &Window, fault: Option<&str>) {
    let line = |ui: &mut egui::Ui, text: egui::RichText| {
        ui.add(egui::Label::new(text).truncate());
    };
    if let Some(why) = fault {
        let colour = ui.visuals().error_fg_color;
        line(ui, egui::RichText::new(why).color(colour));
        return;
    }
    let Some((_, drc)) = &w.rules.preview else {
        let text = if w.rules.edits.is_empty() {
            " "
        } else {
            "Checking…"
        };
        line(ui, egui::RichText::new(text).weak());
        return;
    };
    let added = drc["added"].as_array().map_or(0, Vec::len);
    let removed = drc["removed"].as_array().map_or(0, Vec::len);
    line(
        ui,
        egui::RichText::new(format!(
            "This adds {added} finding{} and clears {removed}",
            if added == 1 { "" } else { "s" }
        )),
    );
    for f in drc["added"].as_array().into_iter().flatten().take(5) {
        ui.weak(format!("+ {}", f["message"].as_str().unwrap_or_default()));
    }
}

/// A text field named `name`, its text kept in the model's `fields`.
fn field(ui: &mut egui::Ui, w: &mut Window, name: &str, width: f32) -> egui::Response {
    let mut text = w.rules.fields.get(name).cloned().unwrap_or_default();
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(egui::Id::unique(("rules field", name)))
            .desired_width(width),
    );
    let label = name.to_owned();
    r.widget_info(move || egui::WidgetInfo::labeled(egui::Role::TextInput, true, label.clone()));
    w.rules.fields.insert(name.to_owned(), text);
    r
}

fn text_of(w: &Window, name: &str) -> String {
    w.rules
        .fields
        .get(name)
        .cloned()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// "New rule…": an ID and a scope, added with no values yet.
fn new_rule(ui: &mut egui::Ui, w: &mut Window) {
    ui.collapsing("New rule…", |ui| {
        ui.horizontal(|ui| {
            ui.label("ID");
            field(ui, w, "New rule ID", 80.0);
        });
        ui.horizontal(|ui| {
            ui.label("Scope");
            field(ui, w, "New rule scope", 120.0);
        });
        let (id, scope) = (text_of(w, "New rule ID"), text_of(w, "New rule scope"));
        let why = (!scope.is_empty())
            .then(|| ryueda::querytext::parse(&scope).err().map(|e| e.message))
            .flatten();
        if let Some(why) = &why {
            ui.colored_label(ui.visuals().error_fg_color, why);
        }
        let ready = !id.is_empty() && !scope.is_empty() && why.is_none();
        if ui
            .add_enabled(ready, egui::Button::new("Add rule"))
            .clicked()
            && let Ok(p) = w.rules.scoped_add(&id, &scope, 1)
        {
            w.rules_write("board.rules.add", p, "Rule");
        }
    });
}

/// "New class…": a class by name.
fn new_class(ui: &mut egui::Ui, w: &mut Window) {
    ui.collapsing("New class…", |ui| {
        field(ui, w, "New class name", 120.0);
        let name = text_of(w, "New class name");
        if ui
            .add_enabled(!name.is_empty(), egui::Button::new("Add class"))
            .clicked()
        {
            let rev = w.revisions.of("project").map(str::to_owned);
            w.rules_write(
                "class.add",
                serde_json::json!({"name": name, "expected_revision": rev}),
                "Class",
            );
        }
    });
}

fn project_revision(w: &Window) -> Option<String> {
    w.revisions.of("project").map(str::to_owned)
}

/// The revision a member's write is checked against: a rail's is the
/// project's, a net's its block's.
fn member_revision(w: &Window, member: &str) -> Option<String> {
    let scope = if member.starts_with("rail/") {
        "project"
    } else {
        member.split('/').next().unwrap_or_default()
    };
    w.revisions.of(scope).map(str::to_owned)
}

/// The Add field's completion (Q2031): the navigator's block nets and
/// the rails the classes name, matching what is typed, not already
/// members; a click takes one into the field.
fn member_completions(ui: &mut egui::Ui, w: &mut Window, members: &[String]) {
    const SHOWN: usize = 8;
    let typed = text_of(w, "Add member");
    if typed.is_empty() {
        return;
    }
    let q = typed.to_lowercase();
    let rails = w
        .rules
        .classes
        .iter()
        .flat_map(|c| c.members.iter())
        .filter(|m| m.starts_with("rail/") && m.to_lowercase().contains(&q))
        .cloned();
    let mut found: Vec<String> = w
        .nav
        .net_references(&typed)
        .into_iter()
        .chain(rails)
        .collect();
    found.sort();
    found.dedup();
    found.retain(|f| *f != typed && !members.contains(f));
    if found.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        for f in found.iter().take(SHOWN) {
            if ui.small_button(f).clicked() {
                w.rules.fields.insert("Add member".into(), f.clone());
            }
        }
        if found.len() > SHOWN {
            ui.weak(format!("and {} more", found.len() - SHOWN));
        }
    });
}

/// A class's members, each with Remove; Add member, Rename and Delete.
fn class_extras(ui: &mut egui::Ui, w: &mut Window, id: &str) {
    let Some(c) = w.rules.classes.iter().find(|c| c.id == id).cloned() else {
        return;
    };
    ui.separator();
    ui.strong(format!("Members of {}", c.name));
    for m in &c.members {
        ui.horizontal(|ui| {
            ui.label(m);
            if ui
                .small_button("Remove")
                .on_hover_text(format!("Take {m} out of {}", c.name))
                .clicked()
            {
                let (method, mut p) = member_edit(m, "");
                p["expected_revision"] = serde_json::json!(member_revision(w, m));
                w.rules_write(method, p, "Class");
            }
        });
    }
    ui.horizontal(|ui| {
        let r = field(ui, w, "Add member", 140.0);
        r.on_hover_text("<block>/<net> or rail/<id>");
        let m = text_of(w, "Add member");
        if ui
            .add_enabled(!m.is_empty(), egui::Button::new("Add"))
            .clicked()
        {
            let (method, mut p) = member_edit(&m, id);
            p["expected_revision"] = serde_json::json!(member_revision(w, &m));
            w.rules_write(method, p, "Class");
        }
    });
    member_completions(ui, w, &c.members);
    ui.horizontal(|ui| {
        field(ui, w, "Rename class", 120.0);
        let name = text_of(w, "Rename class");
        if ui
            .add_enabled(!name.is_empty(), egui::Button::new("Rename"))
            .clicked()
        {
            w.rules_write(
                "class.edit",
                serde_json::json!({"class": id, "name": name, "expected_revision": project_revision(w)}),
                "Class",
            );
        }
        if ui.button("Delete class").clicked() {
            w.rules_write(
                "class.delete",
                serde_json::json!({"class": id, "expected_revision": project_revision(w)}),
                "Class",
            );
        }
    });
}

/// A scoped rule's page: its scope as text, its values, Apply, Remove
/// and its priority up and down.
fn scoped(ui: &mut egui::Ui, w: &mut Window, id: &str) {
    let Some((scope, values)) = w.rules.scoped(id) else {
        ui.weak(format!("Rule {id} isn't in the board's rules file"));
        return;
    };
    let scope_field = format!("Scope of {id}");
    if !w.rules.fields.contains_key(&scope_field) {
        w.rules.fields.insert(scope_field.clone(), scope.clone());
    }
    ui.horizontal(|ui| {
        ui.label("Scope");
        field(ui, w, &scope_field, 240.0);
    });
    let typed = text_of(w, &scope_field);
    if let Err(e) = ryueda::querytext::parse(&typed) {
        ui.colored_label(ui.visuals().error_fg_color, e.message);
    }
    let mut set = Vec::new();
    egui::Grid::new("scoped-rows")
        .striped(true)
        .num_columns(2)
        .show(ui, |ui| {
            for (k, v) in &values {
                let key = k.strip_suffix("_nm").unwrap_or(k).to_owned();
                ui.label(
                    w.rules
                        .labels
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| key.replace('_', " ")),
                );
                let name = format!("{id} {key}");
                if !w.rules.fields.contains_key(&name) {
                    let shown = match (k.ends_with("_nm"), v.as_i64()) {
                        (true, Some(nm)) => mm(nm),
                        _ => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                    };
                    w.rules.fields.insert(name.clone(), shown);
                }
                field(ui, w, &name, 90.0);
                set.push((key, text_of(w, &name)));
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        if ui.button("Apply").clicked() {
            match w.rules.scoped_edit(id, &typed, &set, false) {
                Ok((method, p)) => w.rules_write(method, p, "Rule"),
                Err(why) => w.toasts.note(&format!("Rule: {why}"), true, Instant::now()),
            }
        }
        if ui.button("Priority up").clicked()
            && let Some(p) = w.rules.scoped_priority(id, 1)
        {
            w.rules_write("board.rules.edit", p, "Rule");
        }
        if ui.button("Priority down").clicked()
            && let Some(p) = w.rules.scoped_priority(id, -1)
        {
            w.rules_write("board.rules.edit", p, "Rule");
        }
        if ui.button("Remove rule").clicked() {
            let p = w.rules.scoped_remove(id);
            w.rules_write("board.rules.remove", p, "Rule");
        }
    });
}

/// The preset's values, read only; a project preset's can be set, and a
/// built-in can be copied to a project preset.
fn preset(ui: &mut egui::Ui, w: &mut Window) {
    let Some(p) = w.rules.preset.clone() else {
        ui.weak("Reading the preset…");
        return;
    };
    let name = p["name"].as_str().unwrap_or("?").to_owned();
    let built_in = p["built_in"] == true;
    egui::Grid::new("preset-rows")
        .striped(true)
        .num_columns(2)
        .show(ui, |ui| {
            for (k, v) in p["preset"].as_object().into_iter().flatten() {
                if v.is_object() || v.is_array() || k == "name" {
                    continue;
                }
                ui.label(k.replace('_', " "));
                let shown = match (k.ends_with("_nm"), v.as_i64()) {
                    (true, Some(nm)) => mm(nm),
                    _ => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
                };
                if built_in {
                    ui.label(shown);
                } else {
                    let f = format!("preset {k}");
                    if !w.rules.fields.contains_key(&f) {
                        w.rules.fields.insert(f.clone(), shown);
                    }
                    field(ui, w, &f, 90.0);
                }
                ui.end_row();
            }
        });
    let rev = w.revisions.of("project").map(str::to_owned);
    if built_in {
        ui.weak(format!(
            "{name} is built in; copy it to a project preset to change it"
        ));
        if ui.button("Copy to a project preset").clicked() {
            w.rules_write(
                "preset.create",
                serde_json::json!({"name": format!("{name}-copy"), "from": name, "expected_revision": rev}),
                "Preset",
            );
        }
    } else if ui.button("Apply").clicked() {
        let set: Vec<String> = p["preset"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| !v.is_object() && !v.is_array())
            .filter_map(|(k, _)| {
                let t = text_of(w, &format!("preset {k}"));
                (!t.is_empty()).then(|| format!("{k}={t}"))
            })
            .collect();
        w.rules_write(
            "preset.edit",
            serde_json::json!({"name": name, "set": set, "expected_revision": rev}),
            "Preset",
        );
    }
    if ui.button("Change the board's preset…").clicked() {
        w.open_stackup_at_preset();
    }
}

/// ERC's severities: a code (one the project's findings carry, or typed)
/// set to error, warning or off.
fn erc(ui: &mut egui::Ui, w: &mut Window) {
    let rev = w.revisions.of("project").map(str::to_owned);
    for code in w.rules.erc_codes.clone() {
        ui.horizontal(|ui| {
            ui.label(&code);
            for level in ["error", "warning", "off"] {
                if ui.small_button(level).on_hover_text(format!("{code} as {level}")).clicked() {
                    w.rules_write(
                        "erc.configure",
                        serde_json::json!({"severity": {code.clone(): level}, "expected_revision": rev}),
                        "ERC",
                    );
                }
            }
        });
    }
    ui.horizontal(|ui| {
        field(ui, w, "ERC code", 160.0);
        let code = text_of(w, "ERC code");
        for level in ["error", "warning", "off"] {
            if ui.add_enabled(!code.is_empty(), egui::Button::new(level)).clicked() {
                w.rules_write(
                    "erc.configure",
                    serde_json::json!({"severity": {code.clone(): level}, "expected_revision": rev}),
                    "ERC",
                );
            }
        }
    });
}

/// Lint's weights: each rule's, as `lint.get` answers it; a change is
/// dry-run for its score, then Apply.
fn lint(ui: &mut egui::Ui, w: &mut Window) {
    let Some(l) = w.rules.lint.clone() else {
        ui.weak("Reading lint…");
        return;
    };
    let mut changed = false;
    egui::Grid::new("lint-rows")
        .striped(true)
        .num_columns(2)
        .show(ui, |ui| {
            for r in l["rules"].as_array().into_iter().flatten() {
                let Some(code) = r["code"].as_str() else {
                    continue;
                };
                ui.label(code);
                let name = format!("weight {code}");
                if !w.rules.fields.contains_key(&name) {
                    let now = l["own"]["weights"][code]
                        .as_f64()
                        .or(r["weight"].as_f64())
                        .map(|x| x.to_string())
                        .unwrap_or_default();
                    w.rules.fields.insert(name.clone(), now);
                }
                changed |= field(ui, w, &name, 60.0).changed();
                ui.end_row();
            }
        });
    let weights: serde_json::Map<String, serde_json::Value> = l["rules"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let code = r["code"].as_str()?;
            let typed: f64 = text_of(w, &format!("weight {code}")).parse().ok()?;
            let now = l["own"]["weights"][code].as_f64().or(r["weight"].as_f64());
            (now != Some(typed)).then(|| (code.to_owned(), serde_json::json!(typed)))
        })
        .collect();
    let rev = w.revisions.of("project").map(str::to_owned);
    if changed && !weights.is_empty() {
        w.lint_edited(
            serde_json::json!({"weights": weights, "expected_revision": rev}),
            Instant::now(),
        );
    }
    if let Some(p) = &w.rules.lint_preview {
        ui.label(format!(
            "Score {} → {}",
            p["before"]["score"], p["after"]["score"]
        ));
    }
    if ui
        .add_enabled(!weights.is_empty(), egui::Button::new("Apply"))
        .clicked()
    {
        w.rules_write(
            "lint.configure",
            serde_json::json!({"weights": weights, "expected_revision": rev}),
            "Lint",
        );
    }
}

/// Why?: `board rules explain`'s answer for the two items asked, each
/// rule between them with its value and source, and the scoped rules
/// that matched.
fn why(ui: &mut egui::Ui, w: &mut Window) {
    let Some(v) = w.rules.explained.clone() else {
        return;
    };
    let mut close = false;
    egui::CollapsingHeader::new("Why?")
        .default_open(true)
        .show(ui, |ui| {
            // A value is a bare number or {value, source}.
            let shown = |r: &serde_json::Value| {
                let nm = r["value"].as_i64().or(r.as_i64());
                let src = r["source"]
                    .as_str()
                    .map(|s| format!(" ({s})"))
                    .unwrap_or_default();
                nm.map(|n| format!("{}{src}", mm(n)))
            };
            if let Some(pair) = v.get("pair")
                && let Some(c) = shown(&pair["clearance_nm"])
            {
                ui.label(format!("Clearance between them {c}"));
            }
            for item in v["items"].as_array().into_iter().flatten() {
                ui.strong(format!(
                    "{} (net {}, class {})",
                    item["reference"].as_str().unwrap_or("?"),
                    item["net"].as_str().unwrap_or("—"),
                    item["class"].as_str().unwrap_or("—")
                ));
                for (k, r) in item.as_object().into_iter().flatten() {
                    if let (Some(key), Some(x)) = (k.strip_suffix("_nm"), shown(r)) {
                        ui.label(format!("{} {x}", key.replace('_', " ")));
                    }
                }
                for s in item["scoped"].as_array().into_iter().flatten() {
                    ui.weak(format!(
                        "rule {} {}",
                        s["id"].as_str().unwrap_or("?"),
                        if s["applies"] == true {
                            "applies"
                        } else {
                            "doesn't apply"
                        }
                    ));
                }
            }
            close = ui.button("Close").clicked();
        });
    if close {
        w.rules.explained = None;
    }
    ui.separator();
}
