//! The rules in effect for a project (ryueda 18.D): the organisation's
//! (the library project `schematic.style_from` names), each other
//! library's in alias order, the project's, then the person's own from
//! their preferences; each layer in ID order, each rule by its full ID
//! (`org:<id>`, `lib/<alias>:<id>`, `project:<id>`, `me:<id>`).

use super::rule::{self, Rule, Severity};
use crate::error::{Code, Error};
use crate::fault::{Fault, Severity as Level};
use crate::id::Id;
use crate::library::Loaded;
use crate::project::{Project, SELF};
use crate::source::join;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::Arc;

/// The preference personal rules live under.
pub const PREF: &str = "lint.rules";

/// Where a rule comes from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    Org,
    Library(String),
    Project,
    Person,
}

impl Layer {
    /// The prefix of its rules' full IDs.
    pub fn prefix(&self) -> String {
        match self {
            Layer::Org => "org".into(),
            Layer::Library(a) => format!("lib/{a}"),
            Layer::Project => "project".into(),
            Layer::Person => "me".into(),
        }
    }

    /// A rule's full ID in this layer.
    pub fn full(&self, id: &str) -> String {
        format!("{}:{id}", self.prefix())
    }

    /// Its name in answers: `org`, `lib`, `project` or `me`.
    pub fn name(&self) -> &'static str {
        match self {
            Layer::Org => "org",
            Layer::Library(_) => "lib",
            Layer::Project => "project",
            Layer::Person => "me",
        }
    }
}

/// One rule in effect: its layer, its full ID and the settings after
/// `lint.json`, locks and mandatory.
#[derive(Clone, Debug)]
pub struct Effective {
    pub layer: Layer,
    pub full: String,
    pub rule: Arc<Rule>,
    /// Its file (`rules/led_left.json`), or `preferences:lint.rules.<id>`.
    pub path: String,
    pub severity: Severity,
    pub weight: i64,
    /// Whether the organisation locks or mandates it, so `lint.json`
    /// can't change it.
    pub locked: bool,
    /// A library rule's implied `libcomp: <alias>/*`: it judges only the
    /// library's own components (and their pins).
    pub implied_libcomp: Option<String>,
}

impl Effective {
    /// A project rule as its file sets it: a test's, or a dry run's.
    pub fn project(rule: Rule) -> Effective {
        Effective {
            layer: Layer::Project,
            full: Layer::Project.full(&rule.id),
            path: join(rule::DIR, &format!("{}.json", rule.id)),
            severity: rule.severity,
            weight: rule.weight,
            locked: false,
            implied_libcomp: None,
            rule: Arc::new(rule),
        }
    }

    /// [`Effective::project`] with its weight set.
    pub fn with_weight(rule: Rule, weight: i64) -> Effective {
        Effective {
            weight,
            ..Effective::project(rule)
        }
    }
}

/// The rules in effect, and the faults of those left out.
#[derive(Clone, Debug, Default)]
pub struct Layers {
    pub rules: Vec<Effective>,
    pub faults: Vec<Fault>,
}

/// A rule file that doesn't read, as `rule_invalid` (a format too new or
/// a merge left unfinished keeps its own code).
fn unread(e: &Error, path: &str) -> Fault {
    let error = if matches!(e.code, Code::FormatTooNew | Code::MergeConflict) {
        e.clone()
    } else {
        Error::new(Code::RuleInvalid, e.message.clone()).with("path", path)
    };
    Fault {
        severity: Level::Error,
        error,
    }
}

impl Layers {
    /// The organisation's, each other library's in alias order, the
    /// project's, then the person's (`personal`, the `lint.rules`
    /// preference: callers read it with [`personal`], so tests never read
    /// the user's file); each in ID order.
    pub fn of(p: &Project, personal: Option<&Value>) -> Layers {
        let mut out = Layers::default();
        let org = p.manifest.schematic.style_from.as_ref().map(Id::as_str);
        if let Some(alias) = org
            && let Some(Ok(lib)) = p.libraries.get(alias)
        {
            out.take(Layer::Org, &lib.rules, &lib.base, None);
        }
        for (alias, lib) in p.libraries.iter() {
            if alias == SELF || Some(alias.as_str()) == org {
                continue;
            }
            if let Ok(lib) = lib {
                let implied = format!("{alias}/*");
                out.take(
                    Layer::Library(alias.clone()),
                    &lib.rules,
                    &lib.base,
                    Some(implied),
                );
            }
        }
        out.take(Layer::Project, &p.rules, "", None);
        if let Some(Value::Object(m)) = personal {
            for (id, v) in m {
                out.personal(id, v);
            }
        }
        out
    }

    fn take(
        &mut self,
        layer: Layer,
        rules: &BTreeMap<Id, Loaded<Rule>>,
        base: &str,
        implied: Option<String>,
    ) {
        let dir = if layer == Layer::Project {
            rule::DIR.to_owned()
        } else {
            join(&join(base, crate::library::DIR), rule::DIR)
        };
        for (id, l) in rules {
            let path = join(&dir, &format!("{id}.json"));
            let r = match &l.item {
                Ok(r) => r,
                Err(e) => {
                    self.faults.push(unread(e, &path));
                    continue;
                }
            };
            if l.faults.iter().any(Fault::is_error) {
                self.faults.extend(
                    l.faults
                        .iter()
                        .map(|f| f.clone().with("path", &path).with("layer", layer.name())),
                );
                continue;
            }
            self.rules.push(Effective {
                full: layer.full(id.as_str()),
                layer: layer.clone(),
                path,
                severity: r.severity,
                weight: r.weight,
                locked: false,
                implied_libcomp: implied.clone(),
                rule: Arc::new(r.clone()),
            });
        }
    }

    fn personal(&mut self, id: &str, v: &Value) {
        let path = format!("preferences:{PREF}.{id}");
        let fault = |m: String, pointer: &str| {
            Fault::error(Code::RuleInvalid, m)
                .with("path", &path)
                .with("pointer", pointer)
                .with("rule", id)
                .with("layer", "me")
        };
        if Id::parse(id, "rule").is_err() {
            self.faults
                .push(fault(format!("{id:?} isn't a rule ID"), ""));
            return;
        }
        let mut v = v.clone();
        if let Value::Object(o) = &mut v {
            o.insert("id".into(), Value::from(id));
        }
        let mut r: Rule = match serde_json::from_value(v) {
            Ok(r) => r,
            Err(e) => {
                self.faults.push(fault(e.to_string(), ""));
                return;
            }
        };
        if r.severity == Severity::Preference {
            r.severity = Severity::Warning;
        }
        let judged = rule::judge(&r);
        if !judged.is_empty() {
            self.faults
                .extend(judged.into_iter().map(|f| fault(f.message, &f.pointer)));
            return;
        }
        r.severity = Severity::Preference;
        self.rules.push(Effective {
            layer: Layer::Person,
            full: Layer::Person.full(id),
            path,
            severity: Severity::Preference,
            weight: r.weight,
            locked: false,
            implied_libcomp: None,
            rule: Arc::new(r),
        });
    }

    /// The rule in effect by its full ID.
    pub fn get(&self, full: &str) -> Option<&Effective> {
        self.rules.iter().find(|r| r.full == full)
    }
}

/// The person's rules: the `lint.rules` preference, when they set it.
pub fn personal() -> Option<Value> {
    ryu_session::prefs::Preferences::<crate::Eda>::load()
        .ok()?
        .values
        .get(PREF)
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn rule(v: Value) -> Rule {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn full_ids_name_their_layer() {
        assert_eq!(Layer::Library("parts".into()).full("x"), "lib/parts:x");
        assert_eq!(Layer::Person.full("x"), "me:x");
        assert!(Layer::Org < Layer::Library("a".into()));
        assert!(Layer::Library("z".into()) < Layer::Project);
        let e = Effective::with_weight(
            rule(
                json!({"id": "x", "what": "w", "select": {"kind": "net"}, "require": {"name": "*"}}),
            ),
            4,
        );
        assert_eq!(
            (e.full.as_str(), e.weight, e.path.as_str()),
            ("project:x", 4, "rules/x.json")
        );
    }

    #[test]
    fn a_personal_rule_is_a_preference_or_a_fault() {
        let mut l = Layers::default();
        l.personal(
            "bus_straight",
            &json!({"what": "w", "select": {"kind": "bus"}, "require": {"drawn_as": "bus"}}),
        );
        l.personal(
            "bad",
            &json!({"what": "w", "select": {"kind": "bus"}, "require": {"naming": "active_low"}}),
        );
        assert_eq!(l.rules.len(), 1);
        assert_eq!(l.rules[0].severity, Severity::Preference);
        assert_eq!(l.faults[0].error.code, Code::RuleInvalid);
        assert_eq!(
            l.faults[0].error.details["path"],
            "preferences:lint.rules.bad"
        );
    }
}
