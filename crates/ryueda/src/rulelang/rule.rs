//! `rules/<id>.json`, kind `ryueda.rule`, format 1 (ryueda 18.D).

use super::require::Require;
use crate::query::{Kind, Query};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "ryueda.rule";
pub const FORMAT: u32 = 1;
/// The folder rules live in, in a project and in a library project.
pub const DIR: &str = "rules";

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
