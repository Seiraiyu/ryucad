//! The Rules tile (ryueda 19.D): a thin view over `core::rules`. The tree
//! on the left (the board's defaults, each class, each scoped rule, the
//! preset, ERC and lint), the chosen node's page on the right: each rule
//! as written and resolved with its source and the preset's floor, a
//! field to edit it in any unit, what the edit would add to and take off
//! the board's DRC, and Apply.

use crate::core::rules::{Control, Node, Row, member_edit, mm};
use crate::core::window::Window;
use eframe::egui;
use ryu_app::icon::Icon;
use ryu_app::panel::table::{Action, Cell, Column, Kept, Kind, Line, Table, Tone, Typed};
use ryu_app::panel::{self, Pairs};
use std::time::Instant;

/// What the tile keeps between frames.
#[derive(Default)]
pub struct Lines {
    /// The rows' tables: the plain rules', then a structured rule's each.
    /// Kept by the lines themselves, a page of them.
    tables: Vec<Kept<Vec<Line>>>,
    members: Kept<Vec<Line>>,
    /// Which of New rule… and New class… is open.
    new: Option<New>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum New {
    Rule,
    Class,
}

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines) {
    let greyed = w.rules.error.is_some();
    if let Some(e) = &w.rules.error {
        panel::words(ui, &[(Tone::Bad, format!("Rules: {}", e.message))]);
    }
    ui.add_enabled_ui(!greyed, |ui| {
        ui.spacing_mut().item_spacing.y = 0.0;
        // Narrower than the tree and a page's rows: the tree above the
        // page, so the page's fields stay inside the tile.
        if ui.available_width() < TREE_WIDTH + PAGE_WIDTH {
            egui::ScrollArea::vertical()
                .id_salt("rules-tree")
                .max_height(ui.available_height() * 0.4)
                .auto_shrink([false, true])
                .show(ui, |ui| tree(ui, w, &mut kept.new));
            page(ui, w, kept);
            return;
        }
        let (all, height) = (ui.available_rect_before_wrap(), ui.available_height());
        let line = ui.visuals().widgets.noninteractive.bg_stroke;
        let split = all.left() + TREE_WIDTH;
        ui.painter().vline(split, all.y_range(), line);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 1.0;
            for (width, left) in [(TREE_WIDTH, true), (all.width() - TREE_WIDTH - 1.0, false)] {
                ui.allocate_ui_with_layout(
                    egui::vec2(width, height),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_width(width);
                        if left {
                            egui::ScrollArea::vertical()
                                .id_salt("rules-tree")
                                .auto_shrink(false)
                                .show(ui, |ui| tree(ui, w, &mut kept.new));
                        } else {
                            page(ui, w, kept);
                        }
                    },
                );
            }
        });
    });
}

/// The tree's column, beside the page.
const TREE_WIDTH: f32 = 180.0;

/// About what a rule set's rows take: a label, the field, what it
/// resolves to and its floor.
const PAGE_WIDTH: f32 = 420.0;
/// A rule row's value field or choice: one width for both.
const VALUE_WIDTH: f32 = 84.0;

fn tree(ui: &mut egui::Ui, w: &mut Window, new: &mut Option<New>) {
    panel::strip(ui, Some(Icon::SCALES), "Rules", "");
    let nodes = w.rules.tree();
    let items = nodes.iter().map(|(node, title)| panel::Item {
        name: title,
        on: w.rules.chosen.as_ref() == Some(node),
        refused: None,
    });
    if let Some(k) = panel::choice(ui, items) {
        w.rules.choose(nodes[k].0.clone());
    }
    panel::buttons(ui, |ui| {
        for (which, words) in [(New::Rule, "New rule…"), (New::Class, "New class…")] {
            let open = *new == Some(which);
            if ui.add(egui::Button::new(words).selected(open)).clicked() {
                *new = (!open).then_some(which);
            }
        }
    });
    match new {
        Some(New::Rule) => new_rule(ui, w),
        Some(New::Class) => new_class(ui, w),
        None => {}
    }
}

/// The chosen page: a rule set's scrolls its rows itself, under its
/// pinned Apply; every other page scrolls whole.
fn page(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines) {
    why(ui, w);
    let Some(n) = w.rules.chosen.clone() else {
        panel::words(ui, &[(Tone::Weak, "Choose rules from the list".into())]);
        return;
    };
    if matches!(n, Node::Board | Node::Class(_)) {
        set_page(ui, w, &n, kept);
        return;
    }
    egui::ScrollArea::vertical()
        .id_salt("rules-page")
        .auto_shrink(false)
        .show(ui, |ui| match &n {
            Node::Scoped(id) => scoped(ui, w, id),
            Node::Preset => preset(ui, w),
            Node::Erc => erc(ui, w),
            Node::Lint => lint(ui, w),
            Node::Board | Node::Class(_) => {}
        });
}

/// How many nets and rails a class has.
fn nets(n: usize) -> String {
    match n {
        1 => "1 net".to_owned(),
        n => format!("{n} nets"),
    }
}

/// A rule set's page: one row a rule.
fn set_page(ui: &mut egui::Ui, w: &mut Window, n: &Node, kept: &mut Lines) {
    let unit = w.unit;
    let rows = w.rules.page(n);
    let (title, right) = match n {
        Node::Class(id) => {
            let class = w.rules.classes.iter().find(|c| c.id == *id);
            class.map_or((format!("Class {id}"), String::new()), |c| {
                (format!("Class {}", c.name), nets(c.members.len()))
            })
        }
        _ => (
            "Board defaults".to_owned(),
            w.rules.board.clone().unwrap_or_default(),
        ),
    };
    panel::strip(ui, None, &title, &right);
    // The preview, Apply and Revert stay above the rows, which scroll on
    // their own: the catalogue's rows run past the tile (23.F review), and
    // nothing that writes may need a scroll.
    // Untouched rows aren't edits before the pinned part is drawn either,
    // or it would show "Checking…" for a frame and move the rows.
    w.rules.edits.retain(|k, t| {
        rows.iter()
            .find(|r| r.key == *k)
            .is_none_or(|r| r.shown != *t)
    });
    let state = |w: &Window, r: &Row, text: &str| match w.rules.local_fault(r, text, unit) {
        Some(why) => Typed::Wrong(why),
        None if text != r.shown => Typed::Changed,
        None => Typed::Same,
    };
    let typed: Vec<Typed> = (rows.iter())
        .map(|r| match w.rules.edits.get(&r.key) {
            Some(t) => state(w, r, t),
            None => Typed::Same,
        })
        .collect();
    let fault = (rows.iter().zip(&typed)).find_map(|(r, t)| match t {
        Typed::Wrong(why) => Some(format!("{}: {why}", r.label)),
        _ => None,
    });
    preview(ui, w, fault.as_deref());
    panel::buttons(ui, |ui| {
        let can = !w.rules.edits.is_empty() && fault.is_none();
        if ui
            .add_enabled(can, ryu_app::buttons::main(can, "Apply"))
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
    let classed = matches!(n, Node::Class(_));
    // A structured rule's fields are under its own heading (ryueda 23.F).
    let mut groups: Vec<std::ops::Range<usize>> = Vec::new();
    for (k, r) in rows.iter().enumerate() {
        match groups.last_mut() {
            Some(g) if rows[g.start].form == r.form => g.end = k + 1,
            _ => groups.push(k..k + 1),
        }
    }
    kept.tables.resize_with(groups.len(), Kept::default);
    let mut edited = false;
    egui::ScrollArea::vertical()
        .id_salt("rules-rows-scroll")
        .auto_shrink(false)
        .show(ui, |ui| {
            if let Node::Class(id) = n {
                class_extras(ui, w, id, &mut kept.members);
            }
            for (g, table) in groups.iter().zip(&mut kept.tables) {
                let (group, typed) = (&rows[g.clone()], &typed[g.clone()]);
                match &group[0].form {
                    Some(f) => {
                        let mut title = f.replace('_', " ");
                        title[..1].make_ascii_uppercase();
                        panel::strip(ui, None, &title, "");
                    }
                    // The rules of one value, after a class's members.
                    None if classed => {
                        panel::strip(ui, None, "Values", "");
                    }
                    None => {}
                }
                let lines: Vec<Line> = group.iter().map(|r| line(r, classed)).collect();
                table.keep(lines.clone(), || lines.clone());
                let columns = [
                    Column::new("Rule", Kind::Name),
                    Column::new("Value", Kind::Field(VALUE_WIDTH)),
                    Column::new("Resolved", Kind::Text),
                    Column::new("Floor", Kind::Number),
                ];
                let mut fields = |ui: &mut egui::Ui, k: usize, _: usize| {
                    let row = &group[k];
                    let was = w.rules.edits.get(&row.key).unwrap_or(&row.shown).clone();
                    let mut text = was.clone();
                    let r = value(ui, n, row, &mut text, &typed[k]);
                    panel::edge(ui, &r, &typed[k]);
                    if text != was {
                        edited = true;
                        w.rules.edits.insert(row.key.clone(), text);
                    }
                };
                Table::new("rules", &columns)
                    .typed(&|k| typed[k].clone())
                    .fields(&mut fields)
                    .show(ui, table);
            }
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

fn line(r: &Row, classed: bool) -> Line {
    let resolved = match r.resolved {
        Some(v) => format!("{} ({})", mm(v), r.source),
        None if !r.shown.is_empty() => format!("{} ({})", r.shown, r.source),
        None if r.form.is_some() && classed => "inherited".to_owned(),
        None => "—".to_owned(),
    };
    Line::new([
        Cell::from(r.label.as_str()),
        Cell::default(),
        Cell::from(resolved),
        Cell::from(r.floor.map(mm).unwrap_or_default()).tone(Tone::Weak),
    ])
}

/// A rule's value: one of its choices, or typed in any unit.
fn value(
    ui: &mut egui::Ui,
    n: &Node,
    row: &Row,
    text: &mut String,
    typed: &Typed,
) -> egui::Response {
    match &row.control {
        Control::Choice(values) => {
            let shown = match text.is_empty() {
                true => "unset".to_owned(),
                false => text.clone(),
            };
            let r = egui::ComboBox::from_id_salt(("rule", row.key.as_str()))
                .width(ui.available_width())
                .truncate()
                .selected_text(shown)
                .show_ui(ui, |ui| {
                    ui.selectable_value(text, String::new(), "unset");
                    for v in values {
                        ui.selectable_value(text, v.clone(), v);
                    }
                });
            r.response.accessible_name(&row.label)
        }
        Control::Length | Control::Number(_) => {
            let mut edit = egui::TextEdit::singleline(text)
                .id(egui::Id::unique(("rule value", n, row.key.as_str())))
                .desired_width(ui.available_width())
                .hint_text("unset");
            // What is wrong is said above the rows (`preview`): beside
            // them it had a character's width left, and blew the row up
            // (#2152).
            if matches!(typed, Typed::Wrong(_)) {
                edit = edit.text_color(ui.visuals().error_fg_color);
            }
            let r = ui.add(edit).accessible_name(&row.label);
            match typed {
                Typed::Wrong(why) => r.on_hover_text(why),
                _ => r,
            }
        }
    }
}

/// What the edits would add to and take off the board's DRC, or `fault`:
/// what is wrong with a value, for which no dry run is asked (#2152). Its
/// one line is there with nothing to say, so typing moves no row.
fn preview(ui: &mut egui::Ui, w: &Window, fault: Option<&str>) {
    let line = |ui: &mut egui::Ui, text: egui::RichText| {
        ui.add(egui::Label::new(text).truncate());
    };
    panel::section(ui, |ui| {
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
    });
}

/// A text field named `name`, its text kept in the model's `fields`.
fn field(ui: &mut egui::Ui, w: &mut Window, name: &str, width: f32) -> egui::Response {
    let mut text = w.rules.fields.get(name).cloned().unwrap_or_default();
    // A class's two fields have no label beside them.
    let hint = match name {
        "Add member" | "Rename class" => name,
        _ => "",
    };
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .id(egui::Id::unique(("rules field", name)))
            .hint_text(hint)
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
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        for (label, name) in [("ID", "New rule ID"), ("Scope", "New rule scope")] {
            pairs.field(ui, label, false, |ui| {
                let width = ui.available_width();
                field(ui, w, name, width)
            });
        }
        let (id, scope) = (text_of(w, "New rule ID"), text_of(w, "New rule scope"));
        let why = (!scope.is_empty())
            .then(|| ryueda::querytext::parse(&scope).err().map(|e| e.message))
            .flatten();
        if let Some(why) = &why {
            let words = egui::RichText::new(why).color(ui.visuals().error_fg_color);
            ui.add(egui::Label::new(words).wrap());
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
    panel::section(ui, |ui| {
        let width = ui.available_width();
        field(ui, w, "New class name", width);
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
fn class_extras(ui: &mut egui::Ui, w: &mut Window, id: &str, kept: &mut Kept<Vec<Line>>) {
    let Some(c) = w.rules.classes.iter().find(|c| c.id == id).cloned() else {
        return;
    };
    let count = c.members.len().to_string();
    panel::strip(ui, None, &format!("Members of {}", c.name), &count);
    if !c.members.is_empty() {
        let lines: Vec<Line> = (c.members.iter())
            .map(|m| Line::new([Cell::from(m.as_str()).mono()]))
            .collect();
        kept.keep(lines.clone(), || lines.clone());
        let note = format!("Take it out of {}", c.name);
        let remove = [Action {
            icon: Icon::TRASH,
            name: &|_| "Remove".into(),
            note: &note,
        }];
        let columns = [Column::new("Net", Kind::Name)];
        let seen = Table::new("members", &columns)
            .actions(&remove)
            .show(ui, kept);
        if let Some((k, _)) = seen.action {
            let m = &c.members[k];
            let (method, mut p) = member_edit(m, "");
            p["expected_revision"] = serde_json::json!(member_revision(w, m));
            w.rules_write(method, p, "Class");
        }
    }
    panel::section(ui, |ui| {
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
        ui.horizontal_wrapped(|ui| {
            field(ui, w, "Rename class", 140.0);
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
    });
}

/// A scoped rule's page: its scope as text, its values, Apply, Remove
/// and its priority up and down.
fn scoped(ui: &mut egui::Ui, w: &mut Window, id: &str) {
    panel::strip(ui, None, &format!("Rule {id}"), "");
    let Some((scope, values)) = w.rules.scoped(id) else {
        let why = format!("Rule {id} isn't in the board's rules file");
        panel::words(ui, &[(Tone::Weak, why)]);
        return;
    };
    let scope_field = format!("Scope of {id}");
    if !w.rules.fields.contains_key(&scope_field) {
        w.rules.fields.insert(scope_field.clone(), scope.clone());
    }
    let mut set = Vec::new();
    let mut typed = String::new();
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        let changed = w.rules.fields.get(&scope_field) != Some(&scope);
        pairs.field(ui, "Scope", changed, |ui| {
            let width = ui.available_width();
            field(ui, w, &scope_field, width)
        });
        typed = text_of(w, &scope_field);
        if let Err(e) = ryueda::querytext::parse(&typed) {
            let words = egui::RichText::new(e.message).color(ui.visuals().error_fg_color);
            ui.add(egui::Label::new(words).wrap());
        }
        for (k, v) in &values {
            let key = k.strip_suffix("_nm").unwrap_or(k).to_owned();
            let label = (w.rules.labels.get(&key).cloned()).unwrap_or(key.replace('_', " "));
            let name = format!("{id} {key}");
            let shown = match (k.ends_with("_nm"), v.as_i64()) {
                (true, Some(nm)) => mm(nm),
                _ => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
            };
            let now = w.rules.fields.entry(name.clone()).or_insert(shown.clone());
            let changed = *now != shown;
            pairs.field(ui, &label, changed, |ui| field(ui, w, &name, VALUE_WIDTH));
            set.push((key, text_of(w, &name)));
        }
    });
    panel::buttons(ui, |ui| {
        if ui.add(ryu_app::buttons::main(true, "Apply")).clicked() {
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
        panel::words(ui, &[(Tone::Weak, "Reading the preset…".into())]);
        return;
    };
    let name = p["name"].as_str().unwrap_or("?").to_owned();
    let built_in = p["built_in"] == true;
    let right = if built_in { "built in" } else { "" };
    panel::strip(ui, None, &format!("Preset {name}"), right);
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        for (k, v) in p["preset"].as_object().into_iter().flatten() {
            if v.is_object() || v.is_array() || k == "name" {
                continue;
            }
            let label = k.replace('_', " ");
            let shown = match (k.ends_with("_nm"), v.as_i64()) {
                (true, Some(nm)) => mm(nm),
                _ => v.as_str().map_or_else(|| v.to_string(), str::to_owned),
            };
            if built_in {
                pairs.text(ui, &label, &shown);
                continue;
            }
            let f = format!("preset {k}");
            let now = w.rules.fields.entry(f.clone()).or_insert(shown.clone());
            let changed = *now != shown;
            pairs.field(ui, &label, changed, |ui| field(ui, w, &f, VALUE_WIDTH));
        }
    });
    let rev = w.revisions.of("project").map(str::to_owned);
    if built_in {
        let why = format!("{name} is built in; copy it to a project preset to change it");
        panel::words(ui, &[(Tone::Weak, why)]);
    }
    panel::buttons(ui, |ui| {
        if built_in {
            if ui.button("Copy to a project preset").clicked() {
                w.rules_write(
                    "preset.create",
                    serde_json::json!({"name": format!("{name}-copy"), "from": name, "expected_revision": rev}),
                    "Preset",
                );
            }
        } else if ui.add(ryu_app::buttons::main(true, "Apply")).clicked() {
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
    });
}

/// ERC's severities: a code (one the project's findings carry, or typed)
/// set to error, warning or off.
fn erc(ui: &mut egui::Ui, w: &mut Window) {
    let codes = w.rules.erc_codes.clone();
    panel::strip(ui, None, "ERC", &codes.len().to_string());
    let mut set: Option<(String, &str)> = None;
    panel::section(ui, |ui| {
        for code in &codes {
            ui.horizontal(|ui| {
                // The buttons line up: the code takes the room left.
                let room = (ui.available_width() - LEVELS).max(40.0);
                let size = egui::vec2(room, ui.spacing().interact_size.y);
                ui.allocate_ui_with_layout(
                    size,
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        ui.set_width(room);
                        let text = egui::RichText::new(code).monospace().size(12.0);
                        ui.add(egui::Label::new(text).truncate());
                    },
                );
                for level in ["error", "warning", "off"] {
                    let r = ui.small_button(level);
                    if r.on_hover_text(format!("{code} as {level}")).clicked() {
                        set = Some((code.clone(), level));
                    }
                }
            });
        }
    });
    panel::strip(ui, None, "Another code", "");
    panel::buttons(ui, |ui| {
        field(ui, w, "ERC code", 160.0);
        let code = text_of(w, "ERC code");
        for level in ["error", "warning", "off"] {
            if ui
                .add_enabled(!code.is_empty(), egui::Button::new(level))
                .clicked()
            {
                set = Some((code.clone(), level));
            }
        }
    });
    if let Some((code, level)) = set {
        let rev = w.revisions.of("project").map(str::to_owned);
        w.rules_write(
            "erc.configure",
            serde_json::json!({"severity": {code: level}, "expected_revision": rev}),
            "ERC",
        );
    }
}

/// About what an ERC code's three buttons take.
const LEVELS: f32 = 150.0;

/// Lint's weights: each rule's, as `lint.get` answers it; a change is
/// dry-run for its score, then Apply.
fn lint(ui: &mut egui::Ui, w: &mut Window) {
    let Some(l) = w.rules.lint.clone() else {
        panel::words(ui, &[(Tone::Weak, "Reading lint…".into())]);
        return;
    };
    let mut changed = false;
    panel::strip(ui, None, "Lint", "points per finding");
    panel::section(ui, |ui| {
        let pairs = Pairs::new(ui);
        for r in l["rules"].as_array().into_iter().flatten() {
            let Some(code) = r["code"].as_str() else {
                continue;
            };
            let name = format!("weight {code}");
            let was = l["own"]["weights"][code]
                .as_f64()
                .or(r["weight"].as_f64())
                .map(|x| x.to_string())
                .unwrap_or_default();
            let now = w.rules.fields.entry(name.clone()).or_insert(was.clone());
            let dirty = *now != was;
            changed |= pairs
                .field(ui, code, dirty, |ui| field(ui, w, &name, 60.0))
                .changed();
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
        let score = format!("Score {} → {}", p["before"]["score"], p["after"]["score"]);
        panel::words(ui, &[(Tone::Plain, score)]);
    }
    panel::buttons(ui, |ui| {
        let can = !weights.is_empty();
        if ui
            .add_enabled(can, ryu_app::buttons::main(can, "Apply"))
            .clicked()
        {
            w.rules_write(
                "lint.configure",
                serde_json::json!({"weights": weights, "expected_revision": rev}),
                "Lint",
            );
        }
    });
}

/// Why?: `board rules explain`'s answer for the two items asked, each
/// rule between them with its value and source, and the scoped rules
/// that matched.
fn why(ui: &mut egui::Ui, w: &mut Window) {
    let Some(v) = &w.rules.explained else {
        return;
    };
    // A value is a bare number or {value, source}.
    let shown = |r: &serde_json::Value| {
        let nm = r["value"].as_i64().or(r.as_i64());
        let src = (r["source"].as_str()).map_or(String::new(), |s| format!(" ({s})"));
        nm.map(|n| format!("{}{src}", mm(n)))
    };
    let mut close = false;
    panel::strip(ui, None, "Why?", "");
    if let Some(c) = (v.get("pair")).and_then(|p| shown(&p["clearance_nm"])) {
        let words = format!("Clearance between them {c}");
        panel::words(ui, &[(Tone::Plain, words)]);
    }
    for item in v["items"].as_array().into_iter().flatten() {
        let right = format!(
            "net {}, class {}",
            item["net"].as_str().unwrap_or("—"),
            item["class"].as_str().unwrap_or("—")
        );
        panel::strip(ui, None, item["reference"].as_str().unwrap_or("?"), &right);
        let mut words: Vec<(Tone, String)> = Vec::new();
        for (k, r) in item.as_object().into_iter().flatten() {
            if let (Some(key), Some(x)) = (k.strip_suffix("_nm"), shown(r)) {
                words.push((Tone::Plain, format!("{} {x}", key.replace('_', " "))));
            }
        }
        for s in item["scoped"].as_array().into_iter().flatten() {
            let id = s["id"].as_str().unwrap_or("?");
            let how = match s["applies"] == true {
                true => "applies",
                false => "doesn't apply",
            };
            words.push((Tone::Weak, format!("rule {id} {how}")));
        }
        panel::words(ui, &words);
    }
    panel::buttons(ui, |ui| close = ui.button("Close").clicked());
    if close {
        w.rules.explained = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    fn tile(width: f32) -> Harness<'static, (Window, Lines)> {
        let mut w = Window::for_test_as("me");
        w.rules = crate::core::rules::tests::buck();
        w.rules.choose(Node::Board);
        let mut h = Harness::builder()
            .with_size(egui::vec2(width, 500.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, kept): &mut (Window, Lines)| {
                    panel::stack(ui, |ui| show(ui, w, kept));
                },
                (w, Lines::default()),
            );
        h.run_steps(4);
        h
    }

    /// The tree is above its page in a narrow tile, beside it in a wide
    /// one (ryucad 59.F).
    #[test]
    fn the_tree_is_above_the_page_in_a_narrow_tile() {
        let places = |width: f32| {
            let h = tile(width);
            let tree = h.get_by_label("New rule…").rect();
            let page = h.get_by_label("Revert").rect();
            assert!(page.right() <= width, "Revert is cut off at {width}");
            (tree, page)
        };
        let (tree, page) = places(400.0);
        assert!(tree.bottom() <= page.top(), "{tree} {page}");
        let (tree, page) = places(700.0);
        assert!(tree.right() < page.left(), "{tree} {page}");
    }

    /// A changed rule has the dot before its name until Revert (ryucad
    /// 59.F).
    #[test]
    fn a_changed_rule_has_a_dot_until_reverted() {
        let mut h = tile(700.0);
        let dots = |h: &Harness<'static, (Window, Lines)>| {
            let small = |s: &&egui::epaint::ClippedShape| matches!(&s.shape, egui::Shape::Circle(c) if c.radius == 2.5);
            h.output().shapes.iter().filter(small).count()
        };
        assert_eq!(dots(&h), 0);
        let edits = &mut h.state_mut().0.rules.edits;
        edits.insert("clearance".into(), "0.2 mm".into());
        h.run_steps(3);
        assert_eq!(dots(&h), 1);
        h.get_by_label("Revert").click();
        h.run_steps(3);
        assert_eq!(dots(&h), 0);
        assert!(h.state().0.rules.edits.is_empty());
    }
}
