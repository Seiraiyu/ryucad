//! The Lint rules tile's model (ryueda 18.D): what `lint.rule.list`
//! answers, by layer (built-in, the organisation's, each library's, the
//! project's, the person's), and the writes a row's toggle and weight
//! make. No egui here: `ui::lintrules` draws what this holds.

use ryu_app::panel::table::Counted;
use serde_json::{Value, json};

/// One rule's row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    /// Its full ID (`project:led_left`), or a built-in rule's code.
    pub full: String,
    pub what: String,
    /// Why it matters, and what to do; empty for a built-in one here.
    pub why: String,
    pub fix: String,
    /// Whether it judges boards (ryueda 16.I), not sheets.
    pub board: bool,
    pub severity: String,
    pub weight: i64,
    /// `on`, `off`, `overridden`, `locked` or `mandatory`.
    pub state: String,
    pub findings: u64,
    /// Its file, relative to the project, or `preferences:…`.
    pub path: Option<String>,
}

impl Row {
    fn of(v: &Value) -> Row {
        let s = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
        Row {
            full: s("full"),
            what: s("what"),
            why: s("why"),
            fix: s("fix"),
            board: v["of"] == "board",
            severity: s("severity"),
            weight: v["weight"].as_i64().unwrap_or(0),
            state: s("state"),
            findings: v["findings"].as_u64().unwrap_or(0),
            path: v["path"].as_str().map(str::to_owned),
        }
    }

    /// Whether the organisation decides it, so no toggle changes it.
    pub fn fixed(&self) -> bool {
        matches!(self.state.as_str(), "locked" | "mandatory")
    }

    /// Whether it is judged.
    pub fn on(&self) -> bool {
        self.severity != "off"
    }

    /// A person's own rule: in their preferences, edited on this machine.
    pub fn personal(&self) -> bool {
        self.full.starts_with("me:")
    }
}

/// One layer's rows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LayerRows {
    /// `builtin`, `org`, `lib/<alias>`, `project` or `me`.
    pub layer: String,
    pub rules: Vec<Row>,
}

impl LayerRows {
    /// Its heading.
    pub fn title(&self) -> String {
        match self.layer.as_str() {
            "builtin" => "Built-in".into(),
            "org" => "Organisation".into(),
            "project" => "Project".into(),
            "me" => "Mine".into(),
            other => match other.strip_prefix("lib/") {
                Some(a) => format!("Library {a}"),
                None => other.to_owned(),
            },
        }
    }
}

/// A write a row asks for: its method and params.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub method: &'static str,
    pub params: Value,
}

/// What `lint.rule.list` answered, and how many rules it left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LintRules {
    pub layers: Counted<Vec<LayerRows>>,
    pub faults: usize,
    /// Read at least once.
    pub read: bool,
}

impl LintRules {
    /// Reads `lint.rule.list`'s answer.
    pub fn set(&mut self, v: &Value) {
        self.layers = v["layers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|l| LayerRows {
                layer: l["layer"].as_str().unwrap_or_default().to_owned(),
                rules: l["rules"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(Row::of)
                    .collect(),
            })
            .collect();
        self.faults = v["faults"].as_array().map_or(0, Vec::len);
        self.read = true;
    }

    /// The row of rule `full`.
    pub fn get(&self, full: &str) -> Option<&Row> {
        self.layers
            .iter()
            .flat_map(|l| &l.rules)
            .find(|r| r.full == full)
    }

    /// What, why and fix of user rule `full`, in its own words; `None`
    /// for a built-in rule, or before the list is read.
    pub fn words(&self, full: &str) -> Option<[&str; 3]> {
        let r = self.get(full).filter(|_| full.contains(':'))?;
        Some([&r.what, &r.why, &r.fix])
    }

    /// The write that turns rule `full` off, or (off) back to what its
    /// layers say; `None` for one the organisation decides. A person's
    /// rule is edited (`lint.rule.edit`); others are set in `lint.json`
    /// (`lint.configure`, `null` its default).
    pub fn toggle(&self, full: &str) -> Option<Ask> {
        let r = self.get(full).filter(|r| !r.fixed())?;
        if r.personal() {
            let to = if r.on() { "off" } else { "warning" };
            return Some(Ask {
                method: "lint.rule.edit",
                params: json!({"full": full, "set": {"severity": to}}),
            });
        }
        let to = if r.on() { json!("off") } else { Value::Null };
        Some(Ask {
            method: "lint.configure",
            params: json!({"severity": {full: to}}),
        })
    }

    /// The write that sets rule `full`'s severity (`error`, `warning`,
    /// `off`); `None` for one the organisation decides.
    pub fn set_severity(&self, full: &str, severity: &str) -> Option<Ask> {
        let r = self.get(full).filter(|r| !r.fixed())?;
        Some(if r.personal() {
            Ask {
                method: "lint.rule.edit",
                params: json!({"full": full, "set": {"severity": severity}}),
            }
        } else {
            Ask {
                method: "lint.configure",
                params: json!({"severity": {full: severity}}),
            }
        })
    }

    /// The write that sets rule `full`'s weight; `None` for one the
    /// organisation decides.
    pub fn set_weight(&self, full: &str, weight: i64) -> Option<Ask> {
        let r = self.get(full).filter(|r| !r.fixed())?;
        Some(if r.personal() {
            Ask {
                method: "lint.rule.edit",
                params: json!({"full": full, "set": {"weight": weight}}),
            }
        } else {
            Ask {
                method: "lint.configure",
                params: json!({"weights": {full: weight}}),
            }
        })
    }

    /// What a person runs to edit rule `full`'s file or preference.
    pub fn edit_command(full: &str) -> String {
        format!("ryueda lint rule edit {full} --json '{{…}}'")
    }
}

/// Whether a `project.changed`'s `changed` moves what the tile lists:
/// the project, the style or a library.
pub fn moved_by(changed: &Value) -> bool {
    changed.as_array().into_iter().flatten().any(|k| {
        k.as_str()
            .is_some_and(|k| k == "project" || k == "style" || k.starts_with("lib/"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tile() -> LintRules {
        let list: Value =
            serde_json::from_str(include_str!("../../tests/data/lint_rule_list.json")).unwrap();
        let mut t = LintRules::default();
        t.set(&list);
        t
    }

    #[test]
    fn the_tile_groups_rules_and_toggles_write_lint_configure() {
        let t = tile();
        assert_eq!(
            t.layers
                .iter()
                .map(|l| l.layer.as_str())
                .collect::<Vec<_>>(),
            ["builtin", "org", "project", "me"]
        );
        assert_eq!(t.layers[1].title(), "Organisation");
        let req = t.toggle("project:r1_left").unwrap();
        assert_eq!(req.method, "lint.configure");
        assert_eq!(req.params["severity"]["project:r1_left"], "off");
        assert!(t.toggle("org:upper").is_none(), "locked rules don't toggle");
        assert!(t.set_weight("org:upper", 3).is_none());
        let me = t.toggle("me:bus_straight").unwrap();
        assert_eq!(me.method, "lint.rule.edit");
        assert_eq!(me.params["set"]["severity"], "off");
        let w = t.set_weight("sch_crossings", 5).unwrap();
        assert_eq!(w.params, json!({"weights": {"sch_crossings": 5}}));
    }

    /// Ryueda 16.I: a board rule is listed beside the sheets', says so and
    /// keeps its words, and its switch is the same write as theirs.
    #[test]
    fn a_board_rule_is_listed_and_switched_as_the_others() {
        let mut t = LintRules::default();
        t.set(
            &json!({"faults": [], "layers": [{"layer": "project", "rules": [
                {"full": "project:upper", "what": "U", "of": "schematic", "severity": "warning",
                 "state": "on", "weight": 1, "findings": 0},
                {"full": "project:passives", "what": "W", "why": "Y", "fix": "F", "of": "board",
                 "severity": "warning", "state": "on", "weight": 3, "findings": 2},
            ]}]}),
        );
        let rows = &t.layers[0].rules;
        assert_eq!((rows[0].board, rows[1].board), (false, true));
        assert_eq!(rows[1].findings, 2);
        assert_eq!(t.words("project:passives"), Some(["W", "Y", "F"]));
        assert_eq!(t.words("pcb_jog"), None);
        let ask = t.toggle("project:passives").unwrap();
        assert_eq!(ask.method, "lint.configure");
        assert_eq!(ask.params, json!({"severity": {"project:passives": "off"}}));
    }

    #[test]
    fn an_off_rule_toggles_back_to_its_default() {
        let mut t = tile();
        t.layers[2].rules[0].severity = "off".into();
        let req = t.toggle("project:r1_left").unwrap();
        assert_eq!(req.params["severity"]["project:r1_left"], Value::Null);
        assert!(moved_by(&json!(["block/x", "lib/passives"])));
        assert!(!moved_by(&json!(["block/x", "board/main"])));
    }
}
