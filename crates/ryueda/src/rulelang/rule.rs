//! `rules/<id>.json`, kind `ryueda.rule`, format 1 (ryueda 18.D).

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
pub const FORMAT: u64 = 1;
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
}

fn one() -> i64 {
    1
}

fn a_unit() -> String {
    "a subject".into()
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
    if let Some((at, m)) = r.select.schematic_fault() {
        fault(&format!("/select{at}"), m);
    }
    let Some(kind) = kind_of(&r.select) else {
        fault(
            "/select",
            "a rule's select names exactly one kind, at its top or under all".into(),
        );
        return out;
    };
    if !kind.schematic() {
        fault(
            "/select",
            format!("{} isn't a schematic kind", kind.as_str()),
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
    use serde_json::json;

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
