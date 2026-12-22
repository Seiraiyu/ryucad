//! The Rules tile's model (ryueda 19.D): a board's rules as `board rules
//! show` answers them, the kinds `board rules kinds` names, the preset's
//! floors, the design's classes with their members, and the edit a person
//! is making, previewed by `--dry-run` while they type. No egui here: the
//! tile draws what this holds.

use ryueda::units::Unit;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// A node of the tile's tree.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    /// The board's defaults.
    Board,
    /// A class's rules, by the class's ID.
    Class(String),
    /// A scoped rule (stage 16), by its ID.
    Scoped(String),
    /// The preset's floors, read only.
    Preset,
    Erc,
    Lint,
}

/// One row of a rule set's page.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// The key `board rules set` takes (`clearance`).
    pub key: String,
    pub label: String,
    /// As written in this set, nanometres; `None` when the set leaves it.
    pub written: Option<i64>,
    /// As resolved, nanometres, with its source (`board`, `preset:jlc-4l`).
    pub resolved: Option<i64>,
    pub source: String,
    /// The preset's floor, nanometres, when the key has one.
    pub floor: Option<i64>,
}

/// A class, with its nets (`<block>/<net>`) and rails (`rail/<id>`).
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub id: String,
    pub name: String,
    pub members: Vec<String>,
}

/// The length rules a rule set holds, by `board rules set`'s key, in the
/// order the page lists them.
pub const LENGTH_KEYS: [&str; 6] = [
    "clearance",
    "track_width",
    "hole_clearance",
    "edge_clearance",
    "courtyard_clearance",
    "placement_grid",
];

#[derive(Clone, Debug, Default)]
pub struct Rules {
    /// The board's ID, whose rules these are.
    pub board: Option<String>,
    /// The board's revision the answer read: every write expects it.
    pub revision: Option<String>,
    /// `board rules show`'s answer.
    pub show: Option<Value>,
    /// Each kind's label, by its key.
    pub labels: BTreeMap<String, String>,
    pub classes: Vec<Class>,
    pub chosen: Option<Node>,
    /// The text typed for each key of the chosen set.
    pub edits: BTreeMap<String, String>,
    /// The last dry run's DRC delta, for the edits it was asked with.
    pub preview: Option<(BTreeMap<String, String>, Value)>,
    /// Why the last read failed: the tile greys its last answer.
    pub error: Option<ryueda::error::Error>,
    /// `board rules explain`'s answer for the pair asked.
    pub explained: Option<Value>,
    /// `lint.get`'s answer: the Lint page's weights and preferences.
    pub lint: Option<Value>,
    /// The ERC codes the project's findings carry, for the ERC page.
    pub erc_codes: Vec<String>,
    /// `preset.show`'s answer for the board's preset.
    pub preset: Option<Value>,
    /// The last lint dry run's answer (its `before` and `after` score).
    pub lint_preview: Option<Value>,
    /// What the tile's other fields hold, by the field's name (a scoped
    /// rule's scope, a member to add, a class's new name, a lint weight).
    pub fields: BTreeMap<String, String>,
}

impl Rules {
    /// Reads `board.rules.show`'s answer.
    pub fn read(&mut self, v: &Value) {
        self.board = v["board"]
            .as_str()
            .and_then(|b| b.strip_prefix("board/"))
            .map(str::to_owned);
        self.revision = v["revision"].as_str().map(str::to_owned);
        self.show = Some(v.clone());
        self.error = None;
    }

    /// Reads `board.rules.kinds`'s answer: each kind's label.
    pub fn read_kinds(&mut self, v: &Value) {
        self.labels = v["kinds"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|k| {
                Some((
                    k["key"].as_str()?.to_owned(),
                    k["label"].as_str()?.to_owned(),
                ))
            })
            .collect();
    }

    /// Reads `class.list --members`'s answer.
    pub fn read_classes(&mut self, v: &Value) {
        self.classes = v["classes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                Some(Class {
                    id: c["id"].as_str()?.to_owned(),
                    name: c["name"].as_str().unwrap_or_default().to_owned(),
                    members: c["members"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|m| m.as_str().map(str::to_owned))
                        .collect(),
                })
            })
            .collect();
    }

    /// The tree: the board's defaults, each class, each scoped rule by
    /// priority (as the answer lists them), the preset, ERC and lint.
    pub fn tree(&self) -> Vec<(Node, String)> {
        let mut out = vec![(Node::Board, "Board defaults".to_owned())];
        for c in &self.classes {
            out.push((Node::Class(c.id.clone()), format!("Class {}", c.name)));
        }
        let rules = self.show.as_ref().map(|s| &s["rules"]);
        for r in rules
            .and_then(|r| r["scoped"].as_array())
            .into_iter()
            .flatten()
        {
            if let Some(id) = r["id"].as_str() {
                out.push((Node::Scoped(id.to_owned()), format!("Rule {id}")));
            }
        }
        let preset = rules.and_then(|r| r["preset"].as_str()).unwrap_or("?");
        out.push((Node::Preset, format!("Preset {preset}")));
        out.push((Node::Erc, "ERC".to_owned()));
        out.push((Node::Lint, "Lint".to_owned()));
        out
    }

    /// Chooses a node: the edits typed for another go.
    pub fn choose(&mut self, n: Node) {
        if self.chosen.as_ref() != Some(&n) {
            self.edits.clear();
            self.preview = None;
        }
        self.chosen = Some(n);
    }

    /// The rows of a rule set's page: the board's defaults or a class's.
    pub fn page(&self, n: &Node) -> Vec<Row> {
        let Some(show) = &self.show else {
            return Vec::new();
        };
        let (written, resolved) = match n {
            Node::Board => (&show["file"]["defaults"], &show["rules"]["board"]),
            Node::Class(id) => (&show["file"]["classes"][id], &show["rules"]["classes"][id]),
            _ => return Vec::new(),
        };
        LENGTH_KEYS
            .iter()
            .map(|k| {
                let field = format!("{k}_nm");
                let r = &resolved[&field];
                // A resolved value is a bare number or {value, source}.
                let (value, source) = match r {
                    Value::Object(_) => (r["value"].as_i64(), r["source"].as_str().unwrap_or("")),
                    _ => (
                        r.as_i64(),
                        if written[&field].is_i64() {
                            "board"
                        } else {
                            ""
                        },
                    ),
                };
                Row {
                    key: (*k).to_owned(),
                    label: self
                        .labels
                        .get(*k)
                        .cloned()
                        .unwrap_or_else(|| k.replace('_', " ")),
                    written: written[&field].as_i64(),
                    resolved: value,
                    source: source.to_owned(),
                    floor: show["floors"][&field].as_i64(),
                }
            })
            .collect()
    }

    /// What is wrong with a typed value before the daemon is asked: it
    /// doesn't read as a length, or it is under the preset's floor. The
    /// daemon still judges every write.
    pub fn local_fault(&self, row: &Row, text: &str, unit: Unit) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        let nm = match ryueda::coord::nm(&json!(text.trim()), unit) {
            Ok(nm) => nm,
            Err(e) => return Some(e.message),
        };
        match row.floor {
            Some(f) if nm < f => Some(format!(
                "under the preset's floor of {}",
                crate::core::rules::mm(f)
            )),
            _ => None,
        }
    }

    /// The one write the chosen set's edits make, with `dry_run` as asked
    /// and the board's revision expected: `board.rules.set` for the values
    /// typed, `board.rules.unset` for those cleared, or, for both, one
    /// `batch` of the two, so neither is refused for the revision the
    /// other moved and the dry run's delta is the whole edit's (#1752's
    /// review). The batch's ops expect the revision on the first alone:
    /// the batch is one write. It goes with `allow_errors`, since a
    /// `batch` is judged by the guard and `board.rules.set` and `unset`
    /// are not (`guard::SKIPS`, Q1920): the pair is judged as each alone.
    pub fn writes(&self, dry_run: bool) -> Option<(&'static str, Value)> {
        let (Some(board), Some(n)) = (&self.board, &self.chosen) else {
            return None;
        };
        let class = match n {
            Node::Board => None,
            Node::Class(id) => Some(id.clone()),
            _ => return None,
        };
        let mut set = Vec::new();
        let mut unset = Vec::new();
        for (k, t) in &self.edits {
            if t.trim().is_empty() {
                unset.push(k.clone());
            } else {
                set.push(format!("{k}={}", t.trim()));
            }
        }
        let base = |key: &str, list: Vec<String>, expect: bool| {
            let mut p = json!({"board": board, key: list});
            if expect {
                p["expected_revision"] = json!(self.revision);
            }
            if let Some(c) = &class {
                p["class"] = json!(c);
            }
            p
        };
        let dry = |mut p: Value| {
            if dry_run {
                p["dry_run"] = json!(true);
            }
            p
        };
        match (set.is_empty(), unset.is_empty()) {
            (true, true) => None,
            (false, true) => Some(("board.rules.set", dry(base("set", set, true)))),
            (true, false) => Some(("board.rules.unset", dry(base("keys", unset, true)))),
            (false, false) => Some((
                "batch",
                dry(json!({"allow_errors": true, "ops": [
                    {"method": "board.rules.set", "params": base("set", set, true)},
                    {"method": "board.rules.unset", "params": base("keys", unset, false)},
                ]})),
            )),
        }
    }

    /// Takes a dry run's answer for the edits it was asked with; an answer
    /// for edits since changed is dropped.
    pub fn previewed(&mut self, asked: BTreeMap<String, String>, v: &Value) {
        if asked != self.edits {
            return;
        }
        // A batch answers its board's delta under `checks.boards`.
        let drc = match v.get("drc") {
            Some(d) => d.clone(),
            None => v["checks"]["boards"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|b| {
                    b["board"].as_str().and_then(|x| x.strip_prefix("board/"))
                        == self.board.as_deref()
                })
                .map(|b| b["drc"].clone())
                .unwrap_or_default(),
        };
        self.preview = Some((asked, drc));
    }

    /// A scoped rule's scope as text (`part=U1`), and the values it
    /// sets, as `board.rules.show`'s `file.scoped[id]` holds them.
    pub fn scoped(&self, id: &str) -> Option<(String, serde_json::Map<String, Value>)> {
        let r = &self.show.as_ref()?["file"]["scoped"][id];
        let q: ryueda::query::Query = serde_json::from_value(r["scope"].clone()).ok()?;
        let values = r["set"].as_object().cloned().unwrap_or_default();
        Some((ryueda::querytext::to_text(&q), values))
    }

    /// The writes a scoped rule's page makes: `board.rules.edit` with the
    /// scope typed (as text, sent as the query's JSON) and the values
    /// (`clearance=0.25mm`); a scope that doesn't read is refused here.
    pub fn scoped_edit(
        &self,
        id: &str,
        scope: &str,
        set: &[(String, String)],
        dry_run: bool,
    ) -> Result<(&'static str, Value), String> {
        let q = ryueda::querytext::parse(scope).map_err(|e| e.message)?;
        let mut p = json!({
            "board": self.board,
            "id": id,
            "scope": q,
            "set": set.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>(),
            "expected_revision": self.revision,
        });
        if dry_run {
            p["dry_run"] = json!(true);
        }
        Ok(("board.rules.edit", p))
    }

    /// `board.rules.add`'s params: a new scoped rule with no values yet.
    pub fn scoped_add(&self, id: &str, scope: &str, priority: i64) -> Result<Value, String> {
        let q = ryueda::querytext::parse(scope).map_err(|e| e.message)?;
        Ok(
            json!({"board": self.board, "id": id, "scope": q, "priority": priority,
                   "set": [], "expected_revision": self.revision}),
        )
    }

    /// `board.rules.remove`'s params for one scoped rule.
    pub fn scoped_remove(&self, id: &str) -> Value {
        json!({"board": self.board, "ids": [id], "expected_revision": self.revision})
    }

    /// `board.rules.edit`'s params moving a scoped rule's priority by `by`.
    pub fn scoped_priority(&self, id: &str, by: i64) -> Option<Value> {
        let now = self.show.as_ref()?["file"]["scoped"][id]["priority"].as_i64()?;
        Some(json!({"board": self.board, "id": id, "priority": now + by,
                    "expected_revision": self.revision}))
    }

    /// Reads `erc`'s answer: the codes its findings carry.
    pub fn read_erc(&mut self, v: &Value) {
        let mut codes = std::collections::BTreeSet::new();
        for d in v["designs"].as_array().into_iter().flatten() {
            for f in d["findings"].as_array().into_iter().flatten() {
                if let Some(c) = f["code"].as_str() {
                    codes.insert(c.to_owned());
                }
            }
        }
        for f in v["findings"].as_array().into_iter().flatten() {
            if let Some(c) = f["code"].as_str() {
                codes.insert(c.to_owned());
            }
        }
        self.erc_codes = codes.into_iter().collect();
    }

    /// The class that holds `member`, if any.
    pub fn class_of(&self, member: &str) -> Option<&Class> {
        self.classes
            .iter()
            .find(|c| c.members.iter().any(|m| m == member))
    }
}

/// Nanometres as millimetres, trailing zeros cut (`0.09mm`).
pub fn mm(nm: i64) -> String {
    let s = format!("{:.6}", nm as f64 / 1e6);
    format!("{}mm", s.trim_end_matches('0').trim_end_matches('.'))
}

/// `net.edit`'s or `rail.edit`'s params that put `member` in `class`
/// (`""` takes it out).
pub fn member_edit(member: &str, class: &str) -> (&'static str, Value) {
    match member.strip_prefix("rail/") {
        Some(rail) => ("rail.edit", json!({"rail": rail, "class": class})),
        None => ("net.edit", json!({"net": member, "class": class})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn buck() -> Rules {
        let mut r = Rules::default();
        r.read(&json!({
            "board": "board/mi637mewmf", "revision": "r1",
            "file": {"defaults": {"clearance_nm": 150000}, "classes": {"power": {"track_width_nm": 500000}}},
            "rules": {"preset": "jlc-4l",
                      "board": {"clearance_nm": {"value": 150000, "source": "board"},
                                "track_width_nm": {"value": 90000, "source": "preset:jlc-4l"}},
                      "classes": {"power": {"track_width_nm": {"value": 500000, "source": "class:power"}}}},
            "floors": {"clearance_nm": 90000, "track_width_nm": 90000}
        }));
        r.read_kinds(&json!({"kinds": [{"key": "clearance", "label": "Clearance between nets"}]}));
        r.read_classes(&json!({"classes": [{"id": "power", "name": "Power", "members": ["buck/ph", "rail/gnd"]}]}));
        r
    }

    #[test]
    fn the_tree_and_a_page_read_from_the_answers() {
        let r = buck();
        let tree: Vec<String> = r.tree().into_iter().map(|(_, t)| t).collect();
        assert_eq!(
            tree,
            [
                "Board defaults",
                "Class Power",
                "Preset jlc-4l",
                "ERC",
                "Lint"
            ]
        );
        let page = r.page(&Node::Board);
        assert_eq!(page[0].label, "Clearance between nets");
        assert_eq!(
            (page[0].written, page[0].resolved, page[0].floor),
            (Some(150000), Some(150000), Some(90000))
        );
        assert_eq!(page[1].source, "preset:jlc-4l");
        assert_eq!(
            r.page(&Node::Class("power".into()))[1].resolved,
            Some(500000)
        );
    }

    #[test]
    fn a_value_under_the_floor_is_refused_before_asking() {
        let r = buck();
        let row = &r.page(&Node::Board)[0];
        assert_eq!(
            r.local_fault(row, "0.05mm", Unit::Mm).as_deref(),
            Some("under the preset's floor of 0.09mm")
        );
        assert_eq!(r.local_fault(row, "4mil", Unit::Mm), None);
        assert!(r.local_fault(row, "wide", Unit::Mm).is_some());
    }

    #[test]
    fn edits_become_set_and_unset_with_the_revision_expected() {
        let mut r = buck();
        r.choose(Node::Class("power".into()));
        r.edits.insert("track_width".into(), "0.6mm".into());
        r.edits.insert("clearance".into(), String::new());
        let (m, w) = r.writes(true).unwrap();
        assert_eq!(m, "batch");
        assert_eq!(
            (&w["dry_run"], &w["allow_errors"]),
            (&json!(true), &json!(true))
        );
        assert_eq!(
            w["ops"][0],
            json!({"method": "board.rules.set", "params": {"board": "mi637mewmf", "class": "power", "set": ["track_width=0.6mm"], "expected_revision": "r1"}})
        );
        assert_eq!(w["ops"][1]["method"], "board.rules.unset");
        assert_eq!(w["ops"][1]["params"]["keys"], json!(["clearance"]));
        assert!(w["ops"][1]["params"].get("expected_revision").is_none());
        // The batch's delta is read from its board's checks.
        let asked = r.edits.clone();
        r.previewed(
            asked,
            &json!({"ops": [], "checks": {"boards": [{"board": "board/mi637mewmf", "drc": {"added": [1]}}]}}),
        );
        assert_eq!(r.preview.as_ref().unwrap().1, json!({"added": [1]}));
        // One kind of edit alone is that one write.
        r.edits.remove("clearance");
        assert_eq!(
            r.writes(false).unwrap(),
            (
                "board.rules.set",
                json!({"board": "mi637mewmf", "class": "power", "set": ["track_width=0.6mm"], "expected_revision": "r1"})
            )
        );
        // A preview for edits since changed is dropped.
        r.preview = None;
        let asked = r.edits.clone();
        r.edits.insert("track_width".into(), "0.7mm".into());
        r.previewed(asked, &json!({"drc": {"added": []}}));
        assert!(r.preview.is_none());
    }

    #[test]
    fn a_scoped_rules_page_reads_its_file_and_writes_by_edit() {
        let mut r = buck();
        let mut show = r.show.clone().unwrap();
        show["file"]["scoped"] = json!({"u1": {"priority": 10, "scope": {"part": "U1"}, "set": {"clearance_nm": 200000}}});
        show["rules"]["scoped"] = json!([{"id": "u1", "priority": 10, "pair": false}]);
        r.read(&show);
        assert!(
            r.tree()
                .iter()
                .any(|(n, _)| *n == Node::Scoped("u1".into()))
        );
        let (scope, values) = r.scoped("u1").unwrap();
        assert_eq!(scope, "part=U1");
        assert_eq!(values["clearance_nm"], json!(200000));
        let (m, p) = r
            .scoped_edit(
                "u1",
                "part=U1 | part=U2",
                &[("clearance".into(), "0.25mm".into())],
                true,
            )
            .unwrap();
        assert_eq!(m, "board.rules.edit");
        assert_eq!(
            p,
            json!({"board": "mi637mewmf", "id": "u1", "scope": {"any": [{"part": "U1"}, {"part": "U2"}]},
                   "set": ["clearance=0.25mm"], "expected_revision": "r1", "dry_run": true})
        );
        assert!(r.scoped_edit("u1", "(part=U1", &[], true).is_err());
        assert_eq!(r.scoped_priority("u1", 1).unwrap()["priority"], json!(11));
        assert_eq!(r.scoped_remove("u1")["ids"], json!(["u1"]));
    }

    #[test]
    fn members_move_by_net_or_rail_edit() {
        let r = buck();
        assert_eq!(r.class_of("rail/gnd").map(|c| c.id.as_str()), Some("power"));
        assert_eq!(
            member_edit("rail/gnd", ""),
            ("rail.edit", json!({"rail": "gnd", "class": ""}))
        );
        assert_eq!(
            member_edit("buck/fb", "power"),
            ("net.edit", json!({"net": "buck/fb", "class": "power"}))
        );
        assert_eq!(mm(90_000), "0.09mm");
    }
}
