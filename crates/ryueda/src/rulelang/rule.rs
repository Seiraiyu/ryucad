//! `rules/<id>.json`, kind `ryueda.rule` (ryueda 18.D): format 1, and 2
//! for a rule about a board, or one with evidence (ryueda 16.I).

use super::require::Require;
use crate::error::{Code, Result};
use crate::fault::Fault as Found;
use crate::id::Id;
use crate::library::Loaded;
use crate::query::{Kind, Query};
use crate::source::{Kind as Entry, Source, join};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const KIND: &str = "ryueda.rule";
/// The newest format; [`format_of`] gives the lowest that holds a rule.
pub const FORMAT: u64 = 2;
/// The folder rules live in, in a project and in a library project.
pub const DIR: &str = "rules";
/// The suffix of a rule's folder of test cases beside it:
/// `rules/<id>.test/<case>/`, each a project (`lint test`).
pub const TESTS: &str = ".test";

/// How a rule's findings count. `preference` is a personal rule's, set by
/// its layer, never written in a file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Off,
    #[default]
    Warning,
    Error,
    Preference,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Severity::Off => "off",
            Severity::Warning => "warning",
            Severity::Error => "error",
            Severity::Preference => "preference",
        }
    }
}

/// When a rule is judged: as the design is written, or only in review.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    #[default]
    Design,
    Review,
}

/// One rule: what it selects, what it requires of each, and how its
/// findings count.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub what: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fix: String,
    #[serde(default)]
    pub severity: Severity,
    #[serde(default = "one")]
    pub weight: i64,
    #[serde(default = "a_unit")]
    pub unit: String,
    #[serde(default)]
    pub mandatory: bool,
    #[serde(default)]
    pub when: When,
    pub select: Query,
    pub require: Require,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<String>,
    /// What it was made from: a review comment (`comment/<id>`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

impl Rule {
    /// Whether it is about a board: its kind is a board's, or it is `net`
    /// and what it requires is judged on a board.
    pub fn board(&self) -> bool {
        match kind_of(&self.select) {
            Some(Kind::Net) | None => self.require.board().is_some(),
            Some(k) => super::require::BOARD.contains(&k),
        }
    }
}

/// The lowest format that holds `r`: schematic rules stay at 1, so an older
/// ryueda reads them; it says a board rule's file is too new.
pub fn format_of(r: &Rule) -> u64 {
    if r.board() || !r.evidence.is_empty() {
        2
    } else {
        1
    }
}

fn one() -> i64 {
    1
}

fn a_unit() -> String {
    "a subject".into()
}

/// Whether a rule file's value needs format 2; one that doesn't read as a
/// rule is said by its keys.
pub fn needs_2(v: &serde_json::Value) -> bool {
    let mut own = v.clone();
    if let Some(o) = own.as_object_mut() {
        o.remove("kind");
        o.remove("format");
    }
    match serde_json::from_value::<Rule>(own) {
        Ok(r) => format_of(&r) == 2,
        Err(_) => v.get("evidence").is_some(),
    }
}

/// A fault in a rule file, at its JSON pointer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub pointer: String,
    pub message: String,
}

/// The one kind a rule's `select` names, at its top or directly under
/// `all`; `None` when there is none or more than one.
pub fn kind_of(q: &Query) -> Option<Kind> {
    match q {
        Query::Kind(k) => Some(*k),
        Query::All(v) => {
            let mut kinds = v.iter().filter_map(|q| match q {
                Query::Kind(k) => Some(*k),
                _ => None,
            });
            let k = kinds.next()?;
            kinds.next().is_none().then_some(k)
        }
        _ => None,
    }
}

/// What is wrong with a rule; empty when it judges.
pub fn judge(r: &Rule) -> Vec<Fault> {
    let mut out = Vec::new();
    let mut fault = |pointer: &str, message: String| {
        out.push(Fault {
            pointer: pointer.into(),
            message,
        })
    };
    if let Err(e) = crate::id::Id::parse(&r.id, "rule") {
        fault("/id", e.message);
    }
    if r.weight < 0 {
        fault("/weight", "a weight is 0 or more".into());
    }
    if r.severity == Severity::Preference {
        fault(
            "/severity",
            "preference is a personal rule's level, set by its layer".into(),
        );
    }
    let kind = kind_of(&r.select);
    let why = match kind.filter(|_| r.board()) {
        Some(k) => super::require::board_fault(&r.select, k),
        None if r.board() => None,
        None => r.select.schematic_fault(),
    };
    if let Some((at, m)) = why {
        fault(&format!("/select{at}"), m);
    }
    if r.board() && r.when == When::Review {
        fault(
            "/when",
            "a board rule is judged whenever its board is, not only in review".into(),
        );
    }
    let Some(kind) = kind else {
        fault(
            "/select",
            "a rule's select names exactly one kind, at its top or under all".into(),
        );
        return out;
    };
    if !kind.schematic() && !r.board() {
        fault(
            "/select",
            format!("{} isn't a kind a rule selects", kind.as_str()),
        );
    }
    out.extend(r.require.faults(kind).into_iter().map(|(at, m)| Fault {
        pointer: format!("/require{at}"),
        message: m,
    }));
    out
}

/// [`judge`]'s faults as `rule_invalid` errors, and one at `/id` when
/// the file's stem isn't the rule's ID.
pub fn faults(r: &Rule, stem: Option<&str>) -> Vec<Found> {
    let mut out: Vec<Found> = judge(r)
        .into_iter()
        .map(|f| Found::error(Code::RuleInvalid, f.message).with("pointer", f.pointer))
        .collect();
    if let Some(stem) = stem.filter(|s| *s != r.id) {
        out.push(
            Found::error(
                Code::RuleInvalid,
                format!(
                    "{stem}.json holds rule {:?}; a rule's file is named by its ID",
                    r.id
                ),
            )
            .with("pointer", "/id"),
        );
    }
    for f in &mut out {
        f.error = f.error.clone().with("rule", &r.id);
    }
    out
}

/// Rule files by ID, each with its faults.
pub type Rules = BTreeMap<Id, Loaded<Rule>>;

/// A rule file read and judged: the library's reader.
pub fn read(bytes: &[u8], path: &str) -> Result<(Rule, Vec<Found>)> {
    let r: Rule = crate::doc::read(bytes, path, KIND, FORMAT)?;
    let stem = path
        .rsplit('/')
        .next()
        .and_then(|f| f.strip_suffix(".json"));
    let faults = faults(&r, stem);
    Ok((r, faults))
}

/// The rules in `dir` (a project's `rules/`), by ID, each with its
/// faults; the faults of files there that aren't rules; and a digest of
/// every file there, name and bytes in name order, when there are any
/// (the project's revision takes it).
pub fn load(src: &dyn Source, dir: &str) -> Result<(Rules, Vec<Found>, Option<blake3::Hash>)> {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    let mut h = blake3::Hasher::new();
    let mut any = false;
    for (file, kind) in src.list(dir)? {
        let path = join(dir, &file);
        // A rule's test cases, `<id>.test/<case>/`: `lint test`'s.
        if kind == Entry::Dir && file.ends_with(TESTS) {
            continue;
        }
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, "rule").ok());
        let (Entry::File, Some(id)) = (kind, id) else {
            faults.push(
                Found::warning(
                    Code::UnknownFile,
                    format!("{path} isn't a rule ({dir}/<id>.json)"),
                )
                .with("path", &path),
            );
            continue;
        };
        let Some(bytes) = src.read(&path)? else {
            continue;
        };
        any = true;
        h.update(&(file.len() as u64).to_le_bytes());
        h.update(file.as_bytes());
        h.update(&(bytes.len() as u64).to_le_bytes());
        h.update(&bytes);
        let loaded = match read(&bytes, &path) {
            Ok((r, f)) => Loaded {
                item: Ok(r),
                faults: f.into_iter().map(|f| f.with("path", &path)).collect(),
            },
            Err(e) => Loaded {
                item: Err(e.with("path", &path)),
                faults: Vec::new(),
            },
        };
        out.insert(id, loaded);
    }
    Ok((out, faults, any.then(|| h.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn rule(v: serde_json::Value) -> Rule {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_rule_reads_with_its_defaults() {
        let r = rule(
            json!({"id": "active_low_n", "what": "Active-low nets end in _N",
            "select": {"all": [{"kind": "net"}, {"name": "~{*}"}]},
            "require": {"name": "*_N"}}),
        );
        assert_eq!(r.severity, Severity::Warning);
        assert_eq!((r.weight, r.when, r.mandatory), (1, When::Design, false));
        assert!(judge(&r).is_empty(), "{:?}", judge(&r));
    }

    /// Every board requirement on every kind (ryueda 16.I): taken or
    /// refused by what the plan's table says it judges.
    #[test]
    fn a_board_requirement_takes_its_kinds() {
        let shaped = [
            "part", "track", "via", "pad", "smd_pad", "th_pad", "pour", "plane",
        ];
        let table: Vec<(Value, &[&str])> = vec![
            (
                json!({"distance": {"of": {"part": "U1"}, "min": "1mm", "by": "edge"}}),
                &shaped,
            ),
            (
                json!({"board_edge": {"max": "2mm", "edge": "left"}}),
                &shaped,
            ),
            (json!({"rotation": [0, 90, "22.5"]}), &["part"]),
            (json!({"on_side": "top"}), &["part", "silk", "text"]),
            (
                json!({"on_side": {"same_as": {"category": "ic"}}}),
                &["part", "silk", "text"],
            ),
            (
                json!({"lined_up": {"with": {"part": "R*"}, "axis": "x", "within": "0.1mm"}}),
                &["part", "via"],
            ),
            (
                json!({"on_layers": ["top"]}),
                &["track", "via", "pour", "plane", "net"],
            ),
            (json!({"vias": {"max": 2}}), &["net"]),
            (json!({"length_ratio": {"max": 1500}}), &["net"]),
            (json!({"corners": {"max": 4}}), &["net"]),
            (json!({"reads": "across"}), &["silk", "text"]),
            (json!({"reads": ["bottom", "right"]}), &["silk", "text"]),
            (json!({"text_height": {"min": "0.8mm"}}), &["silk", "text"]),
        ];
        for (require, kinds) in table {
            for k in Kind::ALL {
                let r = rule(json!({"id": "x", "what": "w", "select": {"kind": k},
                                    "require": require.clone()}));
                let ok = judge(&r).is_empty();
                assert_eq!(
                    ok,
                    kinds.contains(&k.as_str()),
                    "{require} on {k:?}: {:?}",
                    judge(&r)
                );
                if ok {
                    assert!(r.board());
                    assert_eq!(format_of(&r), 2);
                    let text = crate::doc::to_string(&r, KIND, format_of(&r));
                    let (back, f) = read(text.as_bytes(), "rules/x.json").unwrap();
                    assert!(f.is_empty() && back == r, "{text}");
                }
            }
        }
    }

    #[test]
    fn a_board_rules_faults_name_their_pointer() {
        let told = |select: Value, require: Value| {
            let r = rule(json!({"id": "x", "what": "w", "select": select, "require": require}));
            let f = judge(&r);
            assert!(!f.is_empty(), "{r:?}");
            (f[0].pointer.clone(), f[0].message.clone())
        };
        let part = || json!({"kind": "part"});
        for (select, require, at, says) in [
            (part(), json!({"name": "*"}), "/require/name", "part"),
            (
                json!({"kind": "component"}),
                json!({"rotation": [0]}),
                "/require/rotation",
                "judges part, not component",
            ),
            (
                json!({"all": [{"kind": "part"}, {"net": "GND"}]}),
                json!({"rotation": [0]}),
                "/select/all/1",
                "doesn't answer net",
            ),
            (
                json!({"kind": "track"}),
                json!({"rotation": [0]}),
                "/require/rotation",
                "not track",
            ),
            (
                part(),
                json!({"rotation": []}),
                "/require/rotation",
                "list the angles",
            ),
            (
                part(),
                json!({"rotation": [0, 360]}),
                "/require/rotation/1",
                "under 360",
            ),
            (
                part(),
                json!({"rotation": ["x"]}),
                "/require/rotation/0",
                "degrees",
            ),
            (
                part(),
                json!({"distance": {"of": {"part": "U1"}, "by": "edge"}}),
                "/require/distance",
                "min, max or both",
            ),
            (
                part(),
                json!({"distance": {"of": {"kind": "net"}, "min": "1mm", "by": "edge"}}),
                "/require/distance/of",
                "not net",
            ),
            (
                part(),
                json!({"distance": {"of": {"pin_name": "A"}, "min": "1mm", "by": "edge"}}),
                "/require/distance/of",
                "answer pin_name",
            ),
            (
                part(),
                json!({"distance": {"of": {"part": "U1"}, "min": "3mm", "max": "2mm", "by": "edge"}}),
                "/require/distance/min",
                "more than max",
            ),
            (
                part(),
                json!({"board_edge": {"min": "far"}}),
                "/require/board_edge/min",
                "length",
            ),
            (
                part(),
                json!({"on_side": {"same_as": {"kind": "via"}}}),
                "/require/on_side/same_as",
                "selects part",
            ),
            (
                part(),
                json!({"lined_up": {"with": {"part": "R*"}, "axis": "x", "within": "-1mm"}}),
                "/require/lined_up/within",
                "0 or more",
            ),
            (
                json!({"kind": "net"}),
                json!({"length_ratio": {"max": 900}}),
                "/require/length_ratio/max",
                "1000",
            ),
            (
                json!({"kind": "net"}),
                json!({"on_layers": []}),
                "/require/on_layers",
                "name the layers",
            ),
            (
                json!({"kind": "silk"}),
                json!({"reads": []}),
                "/require/reads",
                "sides",
            ),
        ] {
            let (p, m) = told(select, require);
            assert!(p == at && m.contains(says), "{p}: {m}, not {at}: {says}");
        }
        let r = rule(
            json!({"id": "x", "what": "w", "when": "review", "select": {"kind": "part"},
                            "require": {"rotation": [0]}}),
        );
        assert_eq!(judge(&r)[0].pointer, "/when");
    }

    /// A schematic rule keeps format 1; evidence alone makes it 2.
    #[test]
    fn schematic_rules_stay_at_format_1() {
        let mut r = rule(
            json!({"id": "x", "what": "w", "select": {"kind": "net"}, "require": {"name": "*"}}),
        );
        assert!(!r.board());
        assert_eq!(format_of(&r), 1);
        assert!(!crate::doc::to_string(&r, KIND, 1).contains("evidence"));
        r.evidence.push("comment/c1".into());
        assert_eq!(format_of(&r), 2);
    }

    #[test]
    fn faults_name_their_pointer() {
        let r = rule(json!({"id": "x", "what": "w",
            "select": {"all": [{"kind": "net"}, {"kind": "pin"}]},
            "require": {"position": {"of": {"kind": "component"}, "side": "left"}}}));
        let f = judge(&r);
        assert!(
            f.iter()
                .any(|f| f.pointer == "/select" && f.message.contains("exactly one kind")),
            "{f:?}"
        );
        let r = rule(json!({"id": "x", "what": "w", "select": {"kind": "net"},
            "require": {"position": {"of": {"kind": "component"}, "side": "left"}}}));
        assert!(
            judge(&r).iter().any(|f| f.pointer == "/require/position"),
            "{:?}",
            judge(&r)
        );
        let bad = rule(json!({"id": "y", "what": "w", "select": {"kind": "net"},
            "require": {"name": "/(/"}}));
        assert_eq!(judge(&bad)[0].pointer, "/require/name");
        let pref = rule(json!({"id": "Z", "what": "w", "severity": "preference",
            "select": {"kind": "net"}, "require": {"name": "*"}}));
        let f = judge(&pref);
        assert_eq!(f[0].pointer, "/id");
        assert_eq!(f[1].pointer, "/severity");
    }
}
