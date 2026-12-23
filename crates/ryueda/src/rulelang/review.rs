//! Review rules (ryueda 18.D): a checklist file is rules judged only in
//! review (`when: review`), and so is any rule of the four layers that
//! says so. Judged per occurrence over design review's model, as 12.F's
//! checklists were: the same codes, IDs, references and messages, so
//! recorded reviews' findings keep resolving.

use super::require::Require as Req;
use super::rule::{Rule, Severity as Level, When};
use crate::dreview::checklist::{
    Checklist, Require as CheckReq, part_on_net, pulled_to, value_within,
};
use crate::dreview::checks::Coverage;
use crate::dreview::model::{Model, norm};
use crate::erc::{Finding, finding_id};
use crate::error::Code;
use crate::fault::Severity;
use crate::id::Id;
use crate::query::{Kind, Query, Subject};
use serde_json::json;
use std::collections::BTreeSet;

/// A pin type as files write it.
fn type_word(t: crate::symbol::PinType) -> String {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// A checklist's checks as review rules: each check's ID, its message as
/// what the rule finds, its selection as a query, its requirement as the
/// same form.
pub fn as_rules(c: &Checklist) -> Vec<Rule> {
    c.checks
        .iter()
        .map(|ch| {
            let s = &ch.select;
            let pins = s.pin_name.is_some() || s.pin_type.is_some();
            let mut terms = Vec::new();
            if !pins && s.net_class.is_some() {
                terms.push(Query::Kind(Kind::Net));
                terms.push(Query::Class(s.net_class.clone().unwrap().to_string()));
            } else {
                terms.push(Query::Kind(if pins { Kind::Pin } else { Kind::Component }));
                if let Some(cat) = s.category {
                    terms.push(Query::Category(cat.as_str().to_owned()));
                }
                if let Some(r) = &s.refdes {
                    terms.push(Query::Part(r.clone()));
                }
                // The checklist matches pin names normalised: letters and
                // digits, upper case.
                if let Some(n) = &s.pin_name {
                    terms.push(Query::PinName(norm(n)));
                }
                if let Some(t) = s.pin_type {
                    terms.push(Query::PinType(type_word(t)));
                }
                terms.push(Query::Dnp(false));
            }
            let require = match &ch.require {
                CheckReq::PartOnNet {
                    category,
                    to,
                    min,
                    max,
                } => Req::PartOnNet {
                    category: *category,
                    to: *to,
                    min: min.clone(),
                    max: max.clone(),
                },
                CheckReq::Value { param, min, max } => Req::Value {
                    param: param.clone(),
                    min: min.clone(),
                    max: max.clone(),
                },
                CheckReq::PulledTo { rail } => Req::PulledTo { rail: rail.clone() },
            };
            Rule {
                id: ch.id.clone(),
                what: ch.message.clone(),
                why: String::new(),
                fix: String::new(),
                severity: Level::Warning,
                weight: 1,
                unit: "a subject".into(),
                mandatory: false,
                when: When::Review,
                select: Query::All(terms),
                require,
                examples: Vec::new(),
            }
        })
        .collect()
}

/// A subject of the model: a component, one of its pins, or a net.
#[derive(Clone, Copy)]
enum On {
    Comp(usize),
    Pin(usize, usize),
    Net(usize),
}

/// What the query reads of a subject of the model: a pin carries its
/// component's facts, its name normalised as checklists match it.
struct Facts {
    kind: Kind,
    refdes: String,
    category: Option<String>,
    dnp: bool,
    pin_name: Option<String>,
    pin_type: Option<String>,
    net: Option<String>,
    class: Option<String>,
    tags: BTreeSet<String>,
    libcomp: Option<String>,
}

impl Facts {
    fn of(m: &Model, on: On) -> Facts {
        let comp = |c: usize| {
            let x = &m.comps[c];
            (
                x.refdes.clone(),
                x.category.map(|c| c.as_str().to_owned()),
                x.dnp,
                x.tags.iter().cloned().collect(),
            )
        };
        let libcomp = |c: usize| {
            crate::erc::of_ref(&m.nl.occurrences[c].of).map(|r| {
                format!(
                    "{}/{}",
                    r.library
                        .as_ref()
                        .map_or(crate::project::SELF, |a| a.as_str()),
                    r.id
                )
            })
        };
        match on {
            On::Comp(c) | On::Pin(c, _) => {
                let (refdes, category, dnp, tags) = comp(c);
                let (kind, pin_name, pin_type, net) = match on {
                    On::Pin(c, i) => {
                        let p = &m.nl.occurrences[c].pins[i];
                        (
                            Kind::Pin,
                            Some(m.pin_name(c, i)),
                            p.ty.map(type_word),
                            p.net.map(|n| m.nets[n].name.clone()),
                        )
                    }
                    _ => (Kind::Component, None, None, None),
                };
                Facts {
                    kind,
                    refdes,
                    category,
                    dnp,
                    pin_name,
                    pin_type,
                    net,
                    class: None,
                    tags,
                    libcomp: libcomp(c),
                }
            }
            On::Net(n) => Facts {
                kind: Kind::Net,
                refdes: String::new(),
                category: None,
                dnp: false,
                pin_name: None,
                pin_type: None,
                net: Some(m.nets[n].name.clone()),
                class: m.nl.nets[n].class.as_ref().map(|c| c.to_string()),
                tags: BTreeSet::new(),
                libcomp: None,
            },
        }
    }

    fn subject(&self) -> Subject<'_> {
        let part = self.kind != Kind::Net;
        Subject {
            kind: Some(self.kind),
            part: part.then_some(self.refdes.as_str()),
            name: Some(if part {
                self.refdes.as_str()
            } else {
                self.net.as_deref().unwrap_or_default()
            }),
            category: self.category.as_deref(),
            dnp: part.then_some(self.dnp),
            pin_name: self.pin_name.as_deref(),
            pin_type: self.pin_type.as_deref(),
            net: self.net.as_deref().filter(|_| self.kind != Kind::Component),
            class: self.class.as_deref(),
            tags: Some(&self.tags),
            libcomp: self.libcomp.as_deref(),
            ..Subject::default()
        }
    }
}

/// `rules` of checklist (or layer) `cid` judged on design `d`: findings
/// coded `review_checklist`, each check's coverage.
pub fn judge_review(d: &Id, m: &Model, cid: &str, rules: &[Rule]) -> (Vec<Finding>, Vec<Coverage>) {
    let mut findings = Vec::new();
    let mut coverage = Vec::new();
    let mut subjects: Vec<On> = Vec::new();
    for c in 0..m.comps.len() {
        subjects.push(On::Comp(c));
        for i in 0..m.nl.occurrences[c].pins.len() {
            subjects.push(On::Pin(c, i));
        }
    }
    subjects.extend((0..m.nets.len()).map(On::Net));
    let facts: Vec<Facts> = subjects.iter().map(|on| Facts::of(m, *on)).collect();
    for r in rules {
        let mut cov = Coverage {
            code: format!("review_checklist:{cid}/{}", r.id),
            ..Default::default()
        };
        let Some(kind) = super::rule::kind_of(&r.select) else {
            coverage.push(cov);
            continue;
        };
        // In the checklist's order: components, then their pins, then nets.
        let mut order: Vec<usize> = (0..subjects.len()).collect();
        order.sort_by_key(|i| match subjects[*i] {
            On::Comp(c) => (0, c, 0),
            On::Pin(c, p) => (1, c, p),
            On::Net(n) => (2, n, 0),
        });
        for i in order {
            let (on, f) = (subjects[i], &facts[i]);
            if !kind.takes(f.kind) || r.select.eval(&f.subject()) != Some(true) {
                continue;
            }
            let (subject_ref, label, net, comp) = match on {
                On::Comp(c) => (m.comp_ref(c), m.comps[c].refdes.clone(), None, Some(c)),
                On::Pin(c, i) => (
                    m.pin_ref(c, i),
                    m.pin_label(c, i),
                    m.nl.occurrences[c].pins[i].net,
                    Some(c),
                ),
                On::Net(n) => (
                    m.nl.nets[n].id.clone(),
                    m.nets[n].name.clone(),
                    Some(n),
                    None,
                ),
            };
            let holds = match &r.require {
                Req::PartOnNet {
                    category,
                    to,
                    min,
                    max,
                } => net
                    .is_some_and(|n| part_on_net(m, n, *category, *to, min.as_ref(), max.as_ref())),
                Req::Value { param, min, max } => {
                    let Some(c) = comp else { continue };
                    match value_within(m, c, param, min.as_ref(), max.as_ref()) {
                        Some(h) => h,
                        None => {
                            cov.skipped.push(json!({"ref": subject_ref,
                                "reason": format!("no {param} to judge")}));
                            continue;
                        }
                    }
                }
                Req::PulledTo { rail } => net.is_some_and(|n| pulled_to(m, n, rail)),
                Req::Name(p) => super::pattern::matches(p, &label),
                // Review judges the design, not its drawing.
                _ => continue,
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
                        d,
                        &[cid.to_owned(), r.id.clone(), refs[0].clone()],
                    ),
                    code: Code::ReviewChecklist,
                    severity: Severity::Warning,
                    design: d.clone(),
                    refs,
                    message: format!("{} ({label})", r.what),
                    details: json!({"checklist": cid, "check": r.id}),
                    waived: None,
                });
            }
        }
        coverage.push(cov);
    }
    (findings, coverage)
}
