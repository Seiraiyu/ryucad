//! The Lint rules tile (ryueda 18.D): a thin view over
//! `core::lintrules`. A heading a layer, which folds, and a table of its
//! rules: whether each is judged, its severity and weight (only read,
//! with a lock, where the organisation decides them), its findings, and
//! Edit, which copies the command that edits it. What the picked rule is
//! for is under the list.

use crate::core::lintrules::{Ask, LintRules, Row};
use crate::core::window::Window;
use crate::ui::lists::{Foot, bring};
use eframe::egui;
use ryu_app::icon::{self, Icon};
use ryu_app::panel;
use ryu_app::panel::table::{Act, Action, Cell, Column, Kept, Kind, Line, Table, Tone};
use std::collections::BTreeMap;

/// What the tile keeps between frames.
#[derive(Default)]
pub struct Lines {
    /// A table a layer.
    tables: Vec<Kept<u64>>,
    /// The rule picked, by its full ID.
    picked: Option<String>,
    foot: Foot,
    /// The weights being typed or dragged, by their rules' full IDs.
    weights: BTreeMap<String, Draft>,
}

/// A weight not saved yet.
struct Draft {
    weight: i64,
    /// Its field was drawn this frame, and still has it.
    held: bool,
}

impl Lines {
    /// Once a frame, after every tile: saves the weights whose fields went
    /// before they let go of them (the tile closed, its layer folded, the
    /// row out of view) (#2737).
    pub fn settle(&mut self, w: &mut Window) {
        for a in self.gone(&w.lint_rules) {
            w.lint_rule_write(a);
        }
    }

    fn gone(&mut self, rules: &LintRules) -> Vec<Ask> {
        let mut asks = Vec::new();
        self.weights.retain(|full, d| {
            let held = std::mem::take(&mut d.held);
            if !held && rules.get(full).is_some_and(|r| r.weight != d.weight) {
                asks.extend(rules.set_weight(full, d.weight));
            }
            held
        });
        asks
    }
}

/// The columns whose cells are fields.
const JUDGED: usize = 0;
const SEVERITY: usize = 1;
const WEIGHT: usize = 2;

pub fn show(ui: &mut egui::Ui, w: &mut Window, kept: &mut Lines, copy: &mut Option<String>) {
    for a in tile(ui, w, kept, copy) {
        w.lint_rule_write(a);
    }
}

/// The tile, and the writes its fields ask for.
fn tile(ui: &mut egui::Ui, w: &Window, kept: &mut Lines, copy: &mut Option<String>) -> Vec<Ask> {
    if !w.lint_rules.read {
        panel::words(ui, &[(Tone::Weak, "Reading the rules…".into())]);
        return Vec::new();
    }
    let rules = &w.lint_rules;
    let stamp = rules.layers.stamp();
    kept.tables.resize_with(rules.layers.len(), Kept::default);
    let picked = kept.picked.clone();
    let mut asks = Vec::new();
    let (tables, weights) = (&mut kept.tables, &mut kept.weights);
    let mut pick = None;
    kept.foot.over(ui, "lint_rules", |ui, moved| {
        if rules.faults > 0 {
            let words = format!("{} rule(s) left out: `ryueda lint` lists why", rules.faults);
            panel::words(ui, &[(Tone::Warning, words)]);
        }
        for (l, table) in rules.layers.iter().zip(tables) {
            let title = l.title();
            let heading = (&title[..], &l.rules.len().to_string()[..]);
            let open = l.layer != "builtin";
            panel::fold(ui, &l.layer, None, heading, open, |ui| {
                if l.rules.is_empty() {
                    panel::words(ui, &[(Tone::Weak, "No rules.".into())]);
                    return;
                }
                table.keep(stamp, || l.rules.iter().map(line).collect());
                let on = (picked.as_ref()).and_then(|p| l.rules.iter().position(|r| r.full == *p));
                let top = ui.cursor().top();
                let mut fields = |ui: &mut egui::Ui, k: usize, c: usize| {
                    asks.extend(field(ui, rules, &l.rules[k], c, weights));
                };
                let seen = rows(ui, &l.layer, &l.rules, on, &mut fields, table);
                if let Some((k, _)) = seen.action {
                    *copy = Some(LintRules::edit_command(&l.rules[k].full));
                }
                if let Some(k) = seen.action.map(|(k, _)| k).or(seen.picked) {
                    pick = Some(l.rules[k].full.clone());
                }
                if let Some(k) = on.filter(|_| moved) {
                    bring(ui, top, k);
                }
            });
        }
    });
    let of = picked.as_ref().and_then(|p| rules.get(p));
    let foot = of.map(|r| {
        let mut words: Vec<(Tone, String)> = [&r.what, &r.why, &r.fix]
            .into_iter()
            .filter(|t| !t.is_empty())
            .map(|t| (Tone::Plain, t.clone()))
            .collect();
        words.extend((r.path.iter()).map(|p| (Tone::Weak, p.clone())));
        let title = r.full.clone();
        move |ui: &mut egui::Ui| {
            panel::strip(ui, None, &title, "");
            panel::words(ui, &words);
        }
    });
    let gone = foot.is_none();
    kept.foot.show(ui, foot);
    if gone {
        kept.picked = None;
    }
    if pick.is_some() {
        kept.picked = pick;
    }
    asks
}

fn line(r: &Row) -> Line {
    let fixed = |text: String| match r.fixed() {
        true => Cell::from(text).fixed(),
        false => Cell::from(text),
    };
    let rule = match r.what.is_empty() {
        true => Cell::from(r.full.as_str()).mono(),
        false => (Cell::from(r.full.as_str()).mono()).full(format!("{}\n{}", r.full, r.what)),
    };
    let judges = match r.board {
        true => Cell::from("boards").full("Judges the project's boards, not its sheets"),
        false => Cell::from("sheets"),
    };
    Line::new([
        Cell::default(),
        fixed(r.severity.clone()),
        fixed(format!("× {}", r.weight)),
        Cell::from(r.findings.to_string()),
        rule,
        judges.tone(Tone::Weak),
    ])
}

fn rows(
    ui: &mut egui::Ui,
    layer: &str,
    rules: &[Row],
    on: Option<usize>,
    fields: &mut dyn FnMut(&mut egui::Ui, usize, usize),
    table: &mut Kept<u64>,
) -> panel::table::Seen {
    let columns = [
        Column::new("", Kind::Field(20.0)),
        Column::new("Severity", Kind::Field(92.0)),
        Column::new("Weight", Kind::Field(52.0)),
        Column::new("Findings", Kind::Number),
        Column::new("Rule", Kind::Name),
        Column::new("Judges", Kind::Text),
    ];
    let edit = [Action {
        icon: Icon::COPY,
        name: &|_| "Edit".into(),
        note: "Copy the command that edits it",
    }];
    let acts = |k: usize, _: usize| Act::from(rules[k].full.contains(':').then_some(Icon::COPY));
    Table::new(layer, &columns)
        .pick(on)
        .actions(&edit)
        .acts(&acts)
        .fields(fields)
        .show(ui, table)
}

/// One of a rule's fields, and the write it asks for.
fn field(
    ui: &mut egui::Ui,
    rules: &LintRules,
    r: &Row,
    column: usize,
    weights: &mut BTreeMap<String, Draft>,
) -> Option<Ask> {
    match column {
        JUDGED if r.fixed() => {
            let ink = ui.visuals().weak_text_color();
            icon::show(ui, Icon::FILE_LOCK, 14.0, icon::Ink::Flat(ink)).on_hover_text(format!(
                "The organisation decides this rule\n{}: {}",
                r.state, r.full
            ));
            None
        }
        JUDGED => {
            let mut on = r.on();
            let b = ui.add(egui::Checkbox::without_text(&mut on));
            let b =
                (b.on_hover_text("Judge this rule")).accessible_name(format!("Judge {}", r.full));
            b.changed().then(|| rules.toggle(&r.full))?
        }
        SEVERITY => {
            let mut severity = r.severity.clone();
            egui::ComboBox::from_id_salt("severity")
                .selected_text(&severity)
                .width(ui.available_width())
                .truncate()
                .show_ui(ui, |ui| {
                    for s in ["error", "warning", "off"] {
                        ui.selectable_value(&mut severity, s.to_owned(), s);
                    }
                })
                .response
                .accessible_name(format!("Severity of {}", r.full));
            (severity != r.severity).then(|| rules.set_severity(&r.full, &severity))?
        }
        WEIGHT => {
            // What was typed or dragged is kept until the field lets go, and
            // saved then, once (#2737); Esc, or no number in the field,
            // leaves the weight as it was.
            let mut weight = weights.get(&r.full).map_or(r.weight, |d| d.weight);
            let unread = std::cell::Cell::new(false);
            let read = |text: &str| {
                let n = ryu_app::number::read(text);
                unread.set(n.is_none());
                Some(n.unwrap_or(r.weight as f64))
            };
            let drag = egui::DragValue::new(&mut weight)
                .range(0..=100)
                .prefix("× ")
                .custom_parser(read);
            let b = ui
                .add(drag)
                .on_hover_text("Points per finding")
                .accessible_name(format!("Weight of {}", r.full));
            let held = b.has_focus() || b.dragged();
            if unread.get() {
                weights.remove(&r.full);
            } else if b.changed() {
                weights.insert(r.full.clone(), Draft { weight, held });
            }
            if held {
                if let Some(d) = weights.get_mut(&r.full) {
                    d.held = true;
                }
                return None;
            }
            let d = weights.remove(&r.full)?;
            let left = ui.input(|i| i.key_pressed(egui::Key::Escape));
            (!left && d.weight != r.weight).then(|| rules.set_weight(&r.full, d.weight))?
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;
    use serde_json::json;

    /// The window, what the tile keeps, what was copied, the writes asked
    /// for, and whether the tile is open.
    type State = (Window, Lines, Option<String>, Vec<Ask>, bool);

    fn harness(rules: &[serde_json::Value]) -> Harness<'static, State> {
        let mut w = Window::for_test_as("me");
        w.lint_rules
            .set(&json!({"layers": [{"layer": "org", "rules": rules}]}));
        let mut h = Harness::builder()
            .with_size(egui::vec2(620.0, 240.0))
            .with_context_setup(ryu_app::fonts::install)
            .build_ui_state(
                |ui, (w, kept, copy, asks, open): &mut State| {
                    if *open {
                        panel::stack(ui, |ui| asks.extend(tile(ui, w, kept, copy)));
                    }
                    asks.extend(kept.gone(&w.lint_rules));
                },
                (w, Lines::default(), None, Vec::new(), true),
            );
        h.run_steps(4);
        h
    }

    fn rule(k: usize, state: &str) -> serde_json::Value {
        json!({"full": format!("org:r{k}"), "what": format!("what {k}"), "severity": "error",
               "weight": 3, "state": state, "findings": 2})
    }

    /// What the organisation decides is only read; Edit still copies.
    #[test]
    fn a_rule_the_organisation_decides_has_no_field() {
        use egui::accesskit::Role;
        let fields = |h: &Harness<'_, State>| {
            [Role::CheckBox, Role::ComboBox, Role::SpinButton]
                .map(|r| h.query_all_by_role(r).count())
        };
        let mut h = harness(&[rule(0, "locked"), rule(1, "mandatory")]);
        assert_eq!(fields(&h), [0, 0, 0]);
        h.query_all_by_label("Edit").next().unwrap().click();
        h.run_steps(2);
        let copied = h.state().2.clone().unwrap();
        assert_eq!(copied, LintRules::edit_command("org:r0"));
        assert_eq!(h.query_all_by_label("what 0").count(), 1, "what it is for");
        let h = harness(&[rule(0, "on")]);
        assert_eq!(fields(&h), [1, 1, 1]);
        h.get_by_label("Judge org:r0");
    }

    /// The weights asked for so far, a rule and a number each.
    fn weights(h: &Harness<'_, State>) -> Vec<(String, i64)> {
        let asks = h.state().3.iter();
        asks.flat_map(|a| {
            let set = a.params["weights"].as_object().expect("a weight");
            set.iter().map(|(k, v)| (k.clone(), v.as_i64().unwrap()))
        })
        .collect()
    }

    /// Types `text` over the weight of `rule`, a key at a time.
    fn typed(h: &mut Harness<'_, State>, rule: &str, text: &str) {
        h.get_by_label(&format!("Weight of {rule}")).click();
        h.run_steps(3);
        for c in text.chars() {
            h.event(egui::Event::Text(c.to_string()));
            h.run_steps(2);
        }
        assert_eq!(weights(h), [], "nothing is saved while it is typed");
    }

    /// #2737: a typed weight is saved whole, once, however its field is
    /// left; Esc leaves it as it was.
    #[test]
    fn a_typed_weight_is_saved_when_its_field_is_left() {
        use egui::accesskit::Role;
        type Leave = fn(&mut Harness<'_, State>);
        let ways: [(&str, Leave, bool); 7] = [
            ("Enter", |h| h.key_press(egui::Key::Enter), true),
            ("Tab", |h| h.key_press(egui::Key::Tab), true),
            (
                "clicking a row",
                |h| h.query_all_by_role(Role::Row).nth(1).unwrap().click(),
                true,
            ),
            (
                "clicking another weight",
                |h| h.get_by_label("Weight of org:r1").click(),
                true,
            ),
            (
                "folding its layer",
                |h| h.get_by_label("Close Organisation").click(),
                true,
            ),
            ("closing the tile", |h| h.state_mut().4 = false, true),
            ("Esc", |h| h.key_press(egui::Key::Escape), false),
        ];
        for (how, leave, saved) in ways {
            let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
            typed(&mut h, "org:r0", "12");
            leave(&mut h);
            h.run_steps(4);
            let want: &[(String, i64)] = &[("org:r0".into(), 12)];
            assert_eq!(weights(&h), &want[..usize::from(saved)], "{how}");
        }
    }

    /// What was typed and then deleted isn't saved: a field left with no
    /// number in it leaves the weight as it was, however it is left.
    #[test]
    fn an_emptied_weight_is_left_as_it_was() {
        type Leave = fn(&mut Harness<'_, State>);
        let ways: [(&str, Leave); 5] = [
            ("Enter", |h| h.key_press(egui::Key::Enter)),
            ("Tab", |h| h.key_press(egui::Key::Tab)),
            ("clicking another weight", |h| {
                h.get_by_label("Weight of org:r1").click();
            }),
            ("closing the tile", |h| h.state_mut().4 = false),
            ("Esc", |h| h.key_press(egui::Key::Escape)),
        ];
        // The digit deleted, and one deleted for what is no number.
        for rest in ["", "-"] {
            for (how, leave) in ways {
                let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
                typed(&mut h, "org:r0", "5");
                h.key_press(egui::Key::Backspace);
                h.run_steps(2);
                for c in rest.chars() {
                    h.event(egui::Event::Text(c.to_string()));
                    h.run_steps(2);
                }
                leave(&mut h);
                h.run_steps(4);
                assert_eq!(weights(&h), [], "{how}, with {rest:?} in the field");
            }
        }
    }

    /// An emptied field can be typed in again, and that is saved.
    #[test]
    fn a_weight_typed_after_emptying_the_field_is_saved() {
        let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
        typed(&mut h, "org:r0", "5");
        h.key_press(egui::Key::Backspace);
        h.run_steps(2);
        for c in ["1", "2"] {
            h.event(egui::Event::Text(c.into()));
            h.run_steps(2);
        }
        h.key_press(egui::Key::Enter);
        h.run_steps(4);
        assert_eq!(weights(&h), [("org:r0".to_owned(), 12)]);
    }

    /// An emptied field doesn't undo what another person set meanwhile.
    #[test]
    fn an_emptied_weight_keeps_another_persons() {
        let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
        typed(&mut h, "org:r0", "5");
        h.key_press(egui::Key::Backspace);
        h.run_steps(2);
        let mut theirs = rule(0, "on");
        theirs["weight"] = json!(7);
        let list = json!({"layers": [{"layer": "org", "rules": [theirs, rule(1, "on")]}]});
        h.state_mut().0.lint_rules.set(&list);
        h.state_mut().4 = false;
        h.run_steps(4);
        assert_eq!(weights(&h), []);
    }

    /// A dragged weight is saved when it is let go, once.
    #[test]
    fn a_dragged_weight_is_saved_when_let_go() {
        let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
        let at = h.get_by_label("Weight of org:r0").rect().center();
        h.drag_at(at);
        h.run_steps(2);
        for x in [10.0, 20.0, 30.0] {
            h.hover_at(at + egui::vec2(x, 0.0));
            h.run_steps(2);
        }
        assert_eq!(weights(&h), [], "nothing is saved while it is dragged");
        h.drop_at(at + egui::vec2(30.0, 0.0));
        h.run_steps(4);
        let asked = weights(&h);
        assert_eq!(asked.len(), 1, "{asked:?}");
        assert!(asked[0].0 == "org:r0" && asked[0].1 > 3, "{asked:?}");
    }

    /// A weight another person changes while its field only has the
    /// keyboard isn't written back.
    #[test]
    fn a_field_left_untouched_writes_nothing() {
        let mut h = harness(&[rule(0, "on"), rule(1, "on")]);
        typed(&mut h, "org:r0", "");
        let mut theirs = rule(0, "on");
        theirs["weight"] = json!(7);
        let list = json!({"layers": [{"layer": "org", "rules": [theirs, rule(1, "on")]}]});
        h.state_mut().0.lint_rules.set(&list);
        h.run_steps(2);
        h.key_press(egui::Key::Tab);
        h.run_steps(4);
        assert_eq!(weights(&h), []);
    }

    /// #2610: thousands of rules draw those in view.
    #[test]
    fn thousands_of_rules_draw_only_those_in_view() {
        let h = harness(&(0..5_000).map(|k| rule(k, "on")).collect::<Vec<_>>());
        let edits = h.query_all_by_label("Edit").count();
        assert!((4..60).contains(&edits), "{edits} rows laid out");
    }

    /// The longest severity is read whole, on one line inside its field.
    #[test]
    fn a_severity_is_read_whole() {
        let mut r = rule(0, "on");
        r["severity"] = json!("warning");
        let h = harness(&[r]);
        let list = h.get_by_role(egui::accesskit::Role::ComboBox).rect();
        let texts = h.output().shapes.iter().filter_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "warning" => Some(t),
            _ => None,
        });
        let drawn: Vec<_> = texts.collect();
        assert_eq!(drawn.len(), 1);
        let (g, at) = (&drawn[0].galley, drawn[0].pos);
        assert!(!g.elided && g.rows.len() == 1, "shortened or wrapped");
        assert!(list.contains_rect(g.rect.translate(at.to_vec2())), "{list}");
    }
}
