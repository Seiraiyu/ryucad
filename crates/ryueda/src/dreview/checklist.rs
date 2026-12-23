//! Checklist files (design 1144, ryueda 12.F): `review/checklists/<id>.json`,
//! kind `ryueda.checklist`. Each check is a rule over the flattened netlist
//! and the parts' data in a small declarative form: what it selects
//! (components by category or designator, their pins by name or type, or
//! nets by class) and what must hold of each (a part across its net, a
//! value in a range, a resistor to a rail). A check that doesn't hold is
//! `review_checklist`, naming the file and the check; where the data a
//! check needs is missing, it is silent and its coverage says so.

use super::model::{Model, norm};
use crate::erc::{Finding, finding_id};
use crate::error::{Code, Result};
use crate::fault::{Fault, Severity};
use crate::id::Id;
use crate::library::Loaded;
use crate::source::{Kind, Source, join};
use crate::symbol::PinType;
use ryu_doc::units::Dim;
use ryueda_parts::category::Category;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;

pub const CHECKLISTS_DIR: &str = "checklists";
pub const KIND: &str = "ryueda.checklist";
pub const FORMAT: u64 = 1;

pub fn folder() -> String {
    join(super::record::REVIEW, CHECKLISTS_DIR)
}

pub fn path_of(id: &Id) -> String {
    join(&folder(), &format!("{id}.json"))
}

/// A checklist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checklist {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    pub checks: Vec<Check>,
}

/// One check: what it selects and what must hold of each.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub id: String,
    /// What a finding says (the subject is named after it).
    pub message: String,
    #[serde(default)]
    pub select: Select,
    pub require: Require,
}

/// What a check selects. Components by `category` and `refdes` (a
/// pattern, `*` any run of characters); with `pin_name` (a pattern) or
/// `pin_type`, those components' pins; with `net_class` alone, the nets of
/// that class.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Select {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<Category>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refdes: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin_type: Option<PinType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub net_class: Option<Id>,
}

/// Where a part across a net goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum To {
    Ground,
    Supply,
    Any,
}

/// What must hold of each subject.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Require {
    /// A part of `category` from the subject's net to ground, a supply
    /// or anywhere, its value (when bounds are given) within them. Pins
    /// and nets.
    PartOnNet {
        category: Category,
        to: To,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// A component's `param` (`value` for its value) within bounds, read
    /// in the vocabulary's unit (or its category's for `value`).
    Value {
        param: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
    },
    /// A resistor from the subject's net to the rail named `rail`. Pins
    /// and nets.
    PulledTo { rail: String },
    /// A part of `category` (its value within the bounds) within
    /// `within_mm` of the subject on the board, among the parts `on`
    /// selects, measured `by` its pads' edges or its loop (ryueda 22.F).
    /// Pins and components; judged with a board.
    Near {
        category: Category,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max: Option<String>,
        on: crate::rulelang::require::NearOn,
        within_mm: String,
        by: crate::rulelang::require::NearBy,
    },
}

/// The dimension a category's value is in.
pub(crate) fn value_dim(c: Option<Category>) -> Option<Dim> {
    match c? {
        Category::Resistor => Some(Dim::RESISTANCE),
        Category::Capacitor => Some(Dim::CAPACITANCE),
        Category::Inductor => Some(Dim::INDUCTANCE),
        _ => None,
    }
}

/// The dimension a parameter of the vocabulary is in.
pub(crate) fn param_dim(name: &str) -> Option<Dim> {
    match ryueda_parts::param::kind_of(name)? {
        ryueda_parts::param::Kind::Quantity(d) => Some(d),
        _ => None,
    }
}

/// What is wrong with a checklist: checks with one ID, bounds that don't
/// read, a requirement its selection can't take.
pub fn judge(c: &Checklist) -> Vec<Fault> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (k, ch) in c.checks.iter().enumerate() {
        let at = |what: &str| format!("/checks/{k}/{what}");
        if !seen.insert(ch.id.as_str()) {
            out.push(
                Fault::error(Code::InvalidDocument, format!("two checks are {}", ch.id))
                    .with("pointer", at("id")),
            );
        }
        let pins = ch.select.pin_name.is_some() || ch.select.pin_type.is_some();
        let nets = !pins && ch.select.net_class.is_some();
        let dim = match &ch.require {
            Require::PartOnNet { category, .. } => {
                if !pins && !nets {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!(
                                "check {}: part_on_net needs pins (pin_name, pin_type) or nets (net_class) to look across",
                                ch.id
                            ),
                        )
                        .with("pointer", at("select")),
                    );
                }
                value_dim(Some(*category))
            }
            Require::Value { param, .. } => {
                if nets {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("check {}: value needs components or pins, not nets", ch.id),
                        )
                        .with("pointer", at("select")),
                    );
                }
                if param == "value" {
                    value_dim(ch.select.category)
                } else {
                    param_dim(param)
                }
            }
            Require::PulledTo { .. } => {
                if !pins && !nets {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("check {}: pulled_to needs pins or nets", ch.id),
                        )
                        .with("pointer", at("select")),
                    );
                }
                None
            }
            Require::Near {
                category,
                within_mm,
                ..
            } => {
                if nets {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!("check {}: near needs components or pins, not nets", ch.id),
                        )
                        .with("pointer", at("select")),
                    );
                }
                if crate::rulelang::require::near_nm(within_mm).is_none() {
                    out.push(
                        Fault::error(
                            Code::InvalidDocument,
                            format!(
                                "check {}: within_mm {within_mm:?} isn't a positive length (3, 3mm, 120mil)",
                                ch.id
                            ),
                        )
                        .with("pointer", at("require/within_mm")),
                    );
                }
                value_dim(Some(*category))
            }
        };
        let bounds = match &ch.require {
            Require::PartOnNet { min, max, .. }
            | Require::Value { min, max, .. }
            | Require::Near { min, max, .. } => {
                vec![("min", min), ("max", max)]
            }
            Require::PulledTo { .. } => Vec::new(),
        };
        for (name, b) in bounds {
            let Some(text) = b else { continue };
            let ok = dim.is_some_and(|d| crate::si::channel::quantity(text, d).is_some());
            if !ok {
                out.push(
                    Fault::error(
                        Code::InvalidDocument,
                        format!(
                            "check {}: {name} {text:?} isn't a quantity of what it bounds",
                            ch.id
                        ),
                    )
                    .with("pointer", at(&format!("require/{name}"))),
                );
            }
        }
    }
    out
}

/// Every checklist in `review/checklists/`, and the faults of files there
/// that aren't checklists.
#[allow(clippy::type_complexity)]
pub fn load(src: &dyn Source) -> Result<(BTreeMap<Id, Loaded<Checklist>>, Vec<Fault>)> {
    let mut out = BTreeMap::new();
    let mut faults = Vec::new();
    let dir = folder();
    for (file, kind) in src.list(&dir)? {
        let path = join(&dir, &file);
        let id = file
            .strip_suffix(".json")
            .and_then(|s| Id::parse(s, "checklist").ok());
        let (Kind::File, Some(id)) = (kind, id) else {
            faults.push(
                Fault::warning(
                    Code::UnknownFile,
                    format!("{path} isn't a checklist (review/checklists/<id>.json)"),
                )
                .with("path", &path),
            );
            continue;
        };
        let Some(bytes) = src.read(&path)? else {
            continue;
        };
        let loaded = match crate::doc::read::<Checklist>(&bytes, &path, KIND, FORMAT) {
            Ok(c) => Loaded {
                faults: judge(&c)
                    .into_iter()
                    .map(|f| f.with("path", &path))
                    .collect(),
                item: Ok(c),
            },
            Err(e) => Loaded {
                item: Err(e.with("path", &path)),
                faults: Vec::new(),
            },
        };
        out.insert(id, loaded);
    }
    Ok((out, faults))
}

/// A subject: a component, one of its pins, or a net.
enum Subject {
    Comp(usize),
    Pin(usize, usize),
    Net(usize),
}

fn subjects(m: &Model, s: &Select, classes: &[Option<Id>]) -> Vec<Subject> {
    let comp_ok = |c: usize| {
        !m.comps[c].dnp
            && s.category
                .is_none_or(|cat| m.comps[c].category == Some(cat))
            && s.refdes
                .as_deref()
                .is_none_or(|p| crate::standards::matches(p, &m.comps[c].refdes))
    };
    if s.pin_name.is_some() || s.pin_type.is_some() {
        let mut out = Vec::new();
        for c in (0..m.comps.len()).filter(|c| comp_ok(*c)) {
            for (i, pin) in m.nl.occurrences[c].pins.iter().enumerate() {
                let named = s
                    .pin_name
                    .as_deref()
                    .is_none_or(|p| crate::standards::matches(&norm(p), &m.pin_name(c, i)));
                if named && s.pin_type.is_none_or(|t| pin.ty == Some(t)) {
                    out.push(Subject::Pin(c, i));
                }
            }
        }
        return out;
    }
    if let Some(class) = &s.net_class {
        return (0..m.nets.len())
            .filter(|n| classes[*n].as_ref() == Some(class))
            .map(Subject::Net)
            .collect();
    }
    (0..m.comps.len())
        .filter(|c| comp_ok(*c))
        .map(Subject::Comp)
        .collect()
}

fn within(v: f64, min: Option<&String>, max: Option<&String>, dim: Dim) -> bool {
    let read = |b: Option<&String>| b.and_then(|t| crate::si::channel::quantity(t, dim));
    read(min).is_none_or(|lo| v >= lo * (1.0 - 1e-9))
        && read(max).is_none_or(|hi| v <= hi * (1.0 + 1e-9))
}

/// Whether a part of `category` placed on net `n` runs to ground, a
/// supply or anywhere, its value within the bounds (design review's
/// checklists and ryueda 18.D's rules share it).
pub(crate) fn part_on_net(
    m: &Model,
    n: usize,
    category: Category,
    to: To,
    min: Option<&String>,
    max: Option<&String>,
) -> bool {
    m.across(n, category).iter().any(|(x, other)| {
        let place = match to {
            To::Ground => m.nets[*other].ground,
            To::Supply => m.supply(*other),
            To::Any => true,
        };
        place && value_of(m, *x, category, min, max)
    })
}

/// Whether component `x`, of `category`, has a value within the bounds
/// (any value when none are given).
pub(crate) fn value_of(
    m: &Model,
    x: usize,
    category: Category,
    min: Option<&String>,
    max: Option<&String>,
) -> bool {
    match (value_dim(Some(category)), min.is_some() || max.is_some()) {
        (_, false) => true,
        (Some(d), true) => m.quantity(x, d, "").is_some_and(|v| within(v, min, max, d)),
        (None, true) => false,
    }
}

/// Whether component `c`'s `param` (`value` for its value) is within the
/// bounds; `None` when it has none to judge.
pub(crate) fn value_within(
    m: &Model,
    c: usize,
    param: &str,
    min: Option<&String>,
    max: Option<&String>,
) -> Option<bool> {
    let dim = if param == "value" {
        value_dim(m.comps[c].category)
    } else {
        param_dim(param)
    }?;
    let v = if param == "value" {
        m.quantity(c, dim, "")
    } else {
        m.param(c, param, dim)
    }?;
    Some(within(v, min, max, dim))
}

/// Whether a resistor runs from net `n` to the rail named `rail`.
pub(crate) fn pulled_to(m: &Model, n: usize, rail: &str) -> bool {
    m.across(n, Category::Resistor)
        .iter()
        .any(|(_, other)| m.nets[*other].rail && m.nets[*other].name == rail)
}

/// The findings of every check of checklist `cid`, and its coverage.
pub fn run(
    design: &Id,
    m: &Model,
    cid: &Id,
    c: &Checklist,
) -> (Vec<Finding>, Vec<super::checks::Coverage>) {
    let classes: Vec<Option<Id>> = m.nl.nets.iter().map(|n| n.class.clone()).collect();
    let mut findings = Vec::new();
    let mut coverage = Vec::new();
    for ch in &c.checks {
        let mut cov = super::checks::Coverage {
            code: format!("review_checklist:{cid}/{}", ch.id),
            ..Default::default()
        };
        for s in subjects(m, &ch.select, &classes) {
            let (subject_ref, label, net, comp) = match s {
                Subject::Comp(c) => (m.comp_ref(c), m.comps[c].refdes.clone(), None, Some(c)),
                Subject::Pin(c, i) => (
                    m.pin_ref(c, i),
                    m.pin_label(c, i),
                    m.nl.occurrences[c].pins[i].net,
                    Some(c),
                ),
                Subject::Net(n) => (
                    m.nl.nets[n].id.clone(),
                    m.nets[n].name.clone(),
                    Some(n),
                    None,
                ),
            };
            let holds = match &ch.require {
                Require::PartOnNet {
                    category,
                    to,
                    min,
                    max,
                } => net
                    .is_some_and(|n| part_on_net(m, n, *category, *to, min.as_ref(), max.as_ref())),
                Require::Value { param, min, max } => {
                    let Some(c) = comp else { continue };
                    match value_within(m, c, param, min.as_ref(), max.as_ref()) {
                        Some(holds) => holds,
                        None => {
                            cov.skipped.push(json!({"ref": subject_ref,
                                "reason": format!("no {param} to judge")}));
                            continue;
                        }
                    }
                }
                Require::PulledTo { rail } => net.is_some_and(|n| pulled_to(m, n, rail)),
                // Judged as a review rule, with a board
                // (`rulelang::review`).
                Require::Near { .. } => continue,
            };
            if holds {
                cov.judged(subject_ref, true);
                continue;
            }
            cov.judged(subject_ref.clone(), false);
            {
                let refs = vec![subject_ref];
                findings.push(Finding {
                    id: finding_id(
                        Code::ReviewChecklist,
                        design,
                        &[cid.to_string(), ch.id.clone(), refs[0].clone()],
                    ),
                    code: Code::ReviewChecklist,
                    severity: Severity::Warning,
                    design: design.clone(),
                    refs,
                    message: format!("{} ({label})", ch.message),
                    details: json!({"checklist": cid, "check": ch.id}),
                    waived: None,
                });
            }
        }
        coverage.push(cov);
    }
    (findings, coverage)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Checklist {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn a_checklists_faults_name_their_checks() {
        let ok = read(
            r#"{"name": "Power", "checks": [
                {"id": "a", "message": "m", "select": {"category": "regulator", "pin_name": "VIN"},
                 "require": {"part_on_net": {"category": "capacitor", "to": "ground", "min": "10 uF"}}},
                {"id": "b", "message": "m", "select": {"category": "resistor"},
                 "require": {"value": {"param": "power_rating", "min": "100 mW"}}},
                {"id": "c", "message": "m", "select": {"net_class": "power"},
                 "require": {"pulled_to": {"rail": "+3V3"}}}]}"#,
        );
        assert_eq!(judge(&ok), Vec::new());
        let bad = read(
            r#"{"name": "Bad", "checks": [
                {"id": "a", "message": "m", "select": {"category": "resistor"},
                 "require": {"part_on_net": {"category": "capacitor", "to": "any"}}},
                {"id": "a", "message": "m", "select": {"category": "resistor"},
                 "require": {"value": {"param": "value", "max": "3 V"}}},
                {"id": "c", "message": "m", "select": {"net_class": "power"},
                 "require": {"value": {"param": "value"}}}]}"#,
        );
        let f = judge(&bad);
        let pointers: Vec<&str> = f
            .iter()
            .map(|x| x.error.details["pointer"].as_str().unwrap())
            .collect();
        assert_eq!(
            pointers,
            [
                "/checks/0/select",
                "/checks/1/id",
                "/checks/1/require/max",
                "/checks/2/select"
            ]
        );
        assert!(f.iter().all(|x| x.error.code == Code::InvalidDocument));
        // Unknown keys, categories and requirements don't read at all.
        for t in [
            r#"{"name": "n", "checks": [], "extra": 1}"#,
            r#"{"name": "n", "checks": [{"id": "a", "message": "m", "select": {"category": "valve"}, "require": {"pulled_to": {"rail": "x"}}}]}"#,
            r#"{"name": "n", "checks": [{"id": "a", "message": "m", "require": {"glows": {}}}]}"#,
        ] {
            assert!(serde_json::from_str::<Checklist>(t).is_err(), "{t}");
        }
    }
}
