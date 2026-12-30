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
use crate::dreview::model::Model;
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
                // digits, upper case, a pattern's `*` and `#` kept.
                if let Some(n) = &s.pin_name {
                    terms.push(Query::PinName(crate::dreview::model::norm_pattern(n)));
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
                CheckReq::Near {
                    category,
                    min,
                    max,
                    on,
                    within_mm,
                    by,
                } => Req::Near {
                    category: *category,
                    min: min.clone(),
                    max: max.clone(),
                    on: *on,
                    within_mm: within_mm.clone(),
                    by: *by,
                },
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
                evidence: Vec::new(),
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

/// How a `near` requirement went for one subject.
enum Near {
    /// Not judged, and why: `no_board`, `unplaced`, `no_pad`.
    Skipped(&'static str),
    /// Judged: whether it holds, and what a finding adds (its details,
    /// and what its message says of the distance).
    Judged {
        holds: bool,
        details: (serde_json::Value, String),
    },
}

/// A subject's nets: a pin's own, or all of its part's pins'.
fn nets_of(m: &Model, c: usize, pin: Option<usize>) -> BTreeSet<usize> {
    let pins = &m.nl.occurrences[c].pins;
    let mut out = BTreeSet::new();
    let each = match pin {
        Some(i) => &pins[i..=i],
        None => &pins[..],
    };
    for p in each {
        if let Some(n) = p.net {
            out.extend(m.group(n));
        }
    }
    out
}

/// A distance in nanometres as millimetres to the micrometre.
fn mm(nm: f64) -> f64 {
    (nm / 1000.0).round() / 1000.0
}

/// `near` judged for subject `on` of component `c` (ryueda 22.F): the
/// nearest part of the category among those `on` selects, measured on
/// the model's board.
fn near(m: &Model, on: On, c: usize, req: &Req) -> Near {
    use super::require::NearOn;
    let Req::Near {
        category,
        min,
        max,
        on: among,
        within_mm,
        by,
    } = req
    else {
        unreachable!("near judged only for near")
    };
    let Some(v) = m.board else {
        return Near::Skipped("no_board");
    };
    let refdes = &m.comps[c].refdes;
    if !v.placed(refdes) {
        return Near::Skipped("unplaced");
    }
    let pin = match on {
        On::Pin(_, i) => Some(i),
        _ => None,
    };
    let from: Vec<usize> = match pin {
        Some(i) => m.nl.occurrences[c].pins[i]
            .pads
            .iter()
            .filter_map(|p| v.pad(refdes, p))
            .collect(),
        None => v.part(refdes).to_vec(),
    };
    if from.is_empty() {
        return Near::Skipped("no_pad");
    }
    // A rule whose distance doesn't read is a rule fault, not judged.
    let Some(limit) = super::require::near_nm(within_mm) else {
        return Near::Skipped("no_distance");
    };
    let nets = match among {
        NearOn::SameNet => nets_of(m, c, pin),
        NearOn::PinNet => nets_of(m, c, None),
        NearOn::Any => BTreeSet::new(),
    };
    let mut best: Option<(f64, usize)> = None;
    for x in 0..m.comps.len() {
        let comp = &m.comps[x];
        if x == c
            || comp.dnp
            || comp.category != Some(*category)
            || !crate::dreview::checklist::value_of(m, x, *category, min.as_ref(), max.as_ref())
        {
            continue;
        }
        if *among != NearOn::Any && nets_of(m, x, None).is_disjoint(&nets) {
            continue;
        }
        let to = v.part(&comp.refdes);
        if to.is_empty() {
            continue;
        }
        if let Some(d) = v.distance(*by, &from, to, best.map(|b| b.0))
            && best.is_none_or(|(b, _)| d < b)
        {
            best = Some((d, x));
        }
    }
    let by_word = match by {
        super::require::NearBy::Edge => "edge",
        super::require::NearBy::Loop => "loop",
    };
    let details = json!({
        "distance_mm": best.map(|b| mm(b.0)),
        "nearest": best.map(|b| m.comp_ref(b.1)),
        "within_mm": mm(limit as f64),
        "by": by_word,
        "board": format!("board/{}", v.board),
    });
    let says = match best {
        Some((d, x)) => format!(
            "{} is {} mm by {by_word}, over {} mm",
            m.comps[x].refdes,
            mm(d),
            mm(limit as f64)
        ),
        None => format!("none found to measure by {by_word}"),
    };
    Near::Judged {
        holds: best.is_some_and(|b| b.0 <= limit as f64),
        details: (details, says),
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
            let mut extra: Option<(serde_json::Value, String)> = None;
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
                Req::Near { .. } => {
                    let Some(c) = comp else { continue };
                    match near(m, on, c, &r.require) {
                        Near::Skipped(why) => {
                            cov.skipped.push(json!({"ref": subject_ref, "reason": why}));
                            continue;
                        }
                        Near::Judged { holds, details } => {
                            extra = Some(details);
                            holds
                        }
                    }
                }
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
                    message: match &extra {
                        Some((_, says)) => format!("{} ({label}: {says})", r.what),
                        None => format!("{} ({label})", r.what),
                    },
                    details: {
                        let mut d = json!({"checklist": cid, "check": r.id});
                        if let Some((more, _)) = extra {
                            d.as_object_mut()
                                .unwrap()
                                .extend(more.as_object().cloned().unwrap_or_default());
                        }
                        d
                    },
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
    use crate::dreview::checks::tests::{c, model_of, netlist_of, part};
    use crate::dreview::near::BoardView;
    use crate::dreview::near::tests::u1_c1;
    use crate::symbol::PinType::{Passive, PowerIn};
    use ryueda_parts::category::Category;

    /// U1's VDD (pin 1) on 3V3, C1 100 nF from 3V3 to ground.
    fn parts() -> Vec<crate::dreview::checks::tests::Part> {
        vec![
            part(
                "U1",
                Category::Ic,
                &[],
                &[("VDD", PowerIn, "3V3"), ("GND", Passive, "GND")],
            ),
            c("C1", "100n", "3V3"),
        ]
    }

    /// One check: U1's VDD has a 100 nF capacitor on its net within
    /// `within` mm, measured `by`.
    fn rules(within: &str, by: &str) -> Vec<Rule> {
        let c: Checklist = serde_json::from_value(json!({"name": "Near", "checks": [
            {"id": "vdd", "message": "VDD has its capacitor near",
             "select": {"refdes": "U1", "pin_name": "VDD"},
             "require": {"near": {"category": "capacitor", "min": "100nF",
                                  "on": "same_net", "within_mm": within, "by": by}}}]}))
        .unwrap();
        assert!(crate::dreview::checklist::judge(&c).is_empty());
        as_rules(&c)
    }

    fn judged(board: Option<&BoardView>, within: &str, by: &str) -> (Vec<Finding>, Coverage) {
        let ps = parts();
        let nl = netlist_of(&ps);
        let mut m = model_of(&nl, &ps, &[]);
        m.board = board;
        let d = nl.design.clone();
        let (f, mut cov) = judge_review(&d, &m, "near", &rules(within, by));
        (f, cov.remove(0))
    }

    #[test]
    fn near_is_met_within_the_distance_and_missed_past_it() {
        // Pads 2 mm apart: 1.4 mm between edges, about 3 mm of loop.
        let close = u1_c1(2_000_000);
        let (f, cov) = judged(Some(&close), "2", "edge");
        assert!(f.is_empty(), "{f:?}");
        assert_eq!((cov.passed.len(), cov.findings), (1, 0));
        let (f, _) = judged(Some(&close), "2", "loop");
        assert_eq!(f.len(), 1, "the loop is longer than the gap");
        assert_eq!(f[0].details["by"], "loop");
        let l = f[0].details["distance_mm"].as_f64().unwrap();
        assert!(l > 2.5 && l < 3.5, "{l}");
        assert!(judged(Some(&close), "4mm", "loop").0.is_empty());
        // 10 mm apart: 9.4 mm between edges.
        let far = u1_c1(10_000_000);
        let (f, cov) = judged(Some(&far), "3", "edge");
        assert_eq!(cov.findings, 1);
        assert_eq!(f[0].code, Code::ReviewChecklist);
        assert_eq!(f[0].details["distance_mm"], 9.4);
        assert_eq!(f[0].details["within_mm"], 3.0);
        assert_eq!(f[0].details["nearest"], "top/c1");
        assert_eq!(f[0].details["check"], "vdd");
        assert!(
            f[0].message.contains("C1 is 9.4 mm by edge"),
            "{}",
            f[0].message
        );
    }

    /// A checklist's pin name is a pattern: normalised, its `*` kept
    /// (`*DD` selects VDD; before 22.F the `*` was dropped).
    #[test]
    fn a_checklist_pin_pattern_keeps_its_wildcard() {
        let ps = parts();
        let nl = netlist_of(&ps);
        let m = model_of(&nl, &ps, &[]);
        for (pattern, selected) in [("*DD", 1), ("v*", 1), ("*X*", 0)] {
            let c: Checklist = serde_json::from_value(json!({"name": "P", "checks": [
                {"id": "p", "message": "m", "select": {"refdes": "U1", "pin_name": pattern},
                 "require": {"part_on_net": {"category": "capacitor", "to": "ground"}}}]}))
            .unwrap();
            let (_, cov) = judge_review(&nl.design, &m, "p", &as_rules(&c));
            assert_eq!(cov[0].judged, selected, "{pattern}");
            let (_, old) = crate::dreview::checklist::run(
                &nl.design,
                &m,
                &crate::id::Id::parse("p", "checklist").unwrap(),
                &c,
            );
            assert_eq!(old[0].judged, selected, "{pattern}: the file's own judge");
        }
    }

    #[test]
    fn near_without_a_board_is_skipped_no_board() {
        let (f, cov) = judged(None, "3", "edge");
        assert!(f.is_empty());
        assert!(cov.passed.is_empty());
        assert_eq!(cov.skipped.len(), 1);
        assert_eq!(cov.skipped[0]["reason"], "no_board");
    }

    #[test]
    fn an_unplaced_part_is_skipped_unplaced() {
        let empty = BoardView::new(
            "b",
            std::sync::Arc::new(Default::default()),
            crate::board::length::tests::st(),
        );
        let (f, cov) = judged(Some(&empty), "3", "edge");
        assert!(f.is_empty());
        assert_eq!(cov.skipped[0]["reason"], "unplaced");
    }
}
