//! Each rule judged on a block's subjects (ryueda 18.D): electrical
//! requirements on the flattened design through design review's model,
//! naming on the names, placement and drawing on the layout through
//! ryusch's instruction judge, text on the drawn text.

use super::found::{self, Found};
use super::layers::Effective;
use super::require::{Convention, Require};
use super::rule;
use super::subjects::{Item, Subjects};
use crate::dreview::checklist::{part_on_net, pulled_to, value_within};
use crate::dreview::model::Model;
use crate::query::{Kind, Query, Subject};
use crate::standards::ActiveLow;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The items `e` selects: its kind, its `select` surely holding, and a
/// library rule's own components (and their pins) only.
pub fn selected<'s>(s: &'s Subjects, e: &Effective) -> Vec<&'s Item> {
    let Some(kind) = rule::kind_of(&e.rule.select) else {
        return Vec::new();
    };
    let implied = e
        .implied_libcomp
        .as_ref()
        .map(|l| Query::Libcomp(l.clone()));
    s.items
        .iter()
        .filter(|i| i.kind.is_some_and(|k| kind.takes(k)))
        .filter(|i| {
            let subject = i.subject();
            e.rule.select.eval(&subject) == Some(true)
                && implied.as_ref().is_none_or(|q| {
                    !matches!(i.kind, Some(Kind::Component | Kind::Pin))
                        || q.eval(&subject) == Some(true)
                })
        })
        .collect()
}

/// What judging reads beyond the block: the design's model, and how the
/// standards write active-low names.
pub struct Cx<'a> {
    pub m: Model<'a>,
    pub active_low: ActiveLow,
}

impl<'a> Cx<'a> {
    pub fn new(p: &crate::project::Project, nl: &'a crate::netlist::Netlist) -> Cx<'a> {
        Cx {
            m: Model::new(p, nl),
            active_low: p
                .standards_for(crate::project::SELF)
                .map(|(s, _)| s.active_low)
                .unwrap_or_default(),
        }
    }
}

/// `e` judged on block `b`: its findings, in item order.
pub fn judge_one(
    p: &crate::project::Project,
    b: &crate::design::BlockFiles,
    laid: &crate::schem::Laid,
    nl: &crate::netlist::Netlist,
    e: &Effective,
) -> Vec<Found> {
    let s = Subjects::of(p, b, laid, nl);
    judge_in(&s, &Cx::new(p, nl), e)
}

/// The stems usually active low, by a name's last word: resets and
/// shutdowns, selects, write protects and holds, interrupts and alerts,
/// output and write enables.
const ACTIVE_LOW: &[&str] = &[
    "RUN", "RESET", "RST", "MR", "SHDN", "SHUTDOWN", "CS", "SS", "WP", "HOLD", "INT", "IRQ",
    "ALERT", "FAULT", "OE", "WE",
];

/// Why `name` doesn't follow the active-low convention `form`, if not.
pub fn active_low_fault(name: &str, form: ActiveLow) -> Option<String> {
    match ActiveLow::read(name) {
        Some((_, f)) if f == form => None,
        Some((stem, _)) => Some(format!("write it {}", form.write(&stem))),
        None => {
            let last = crate::dreview::model::words(name).pop()?;
            ACTIVE_LOW.contains(&last.as_str()).then(|| {
                format!(
                    "{last} is usually active low: write it {}",
                    form.write(name)
                )
            })
        }
    }
}

/// The flattened nets an item is on: a pin's, by occurrence, or a net's.
fn nets_of(s: &Subjects, item: &Item) -> Vec<(Option<usize>, Option<usize>)> {
    if item.kind == Some(Kind::Pin) {
        return item
            .occ_pins
            .iter()
            .map(|(o, i)| (Some(*o), s.nl.occurrences[*o].pins[*i].net))
            .collect();
    }
    item.flat_nets.iter().map(|n| (None, Some(*n))).collect()
}

/// A component on the model as the query reads it.
struct Other {
    name: String,
    category: Option<String>,
    value: Option<String>,
    tags: BTreeSet<String>,
    libcomp: Option<String>,
}

impl Other {
    fn of(m: &Model, c: usize) -> Other {
        let comp = &m.comps[c];
        let of = &m.nl.occurrences[c].of;
        let libcomp = crate::erc::of_ref(of).map(|r| {
            format!(
                "{}/{}",
                r.library
                    .as_ref()
                    .map_or(crate::project::SELF, |a| a.as_str()),
                r.id
            )
        });
        Other {
            name: comp.refdes.clone(),
            category: comp.category.map(|c| c.as_str().to_owned()),
            value: comp.value.clone(),
            tags: comp.tags.iter().cloned().collect(),
            libcomp,
        }
    }

    fn subject(&self) -> Subject<'_> {
        Subject {
            kind: Some(Kind::Component),
            part: Some(&self.name),
            name: Some(&self.name),
            category: self.category.as_deref(),
            value: self.value.as_deref(),
            tags: Some(&self.tags),
            libcomp: self.libcomp.as_deref(),
            ..Subject::default()
        }
    }
}

/// An occurrence's detail, for every occurrence but an item's first.
fn occurrence(s: &Subjects, first: Option<usize>, o: Option<usize>) -> Value {
    match o {
        Some(o) if Some(o) != first => json!({"occurrence": s.nl.occurrences[o].reference}),
        _ => json!({}),
    }
}

/// `e` judged on the subjects `s`, with the design's model `m`.
pub fn judge_in(s: &Subjects, cx: &Cx, e: &Effective) -> Vec<Found> {
    let m = &cx.m;
    let mut out = Vec::new();
    for item in selected(s, e) {
        match &e.rule.require {
            Require::PartOnNet {
                category,
                to,
                min,
                max,
            } => {
                let nets = nets_of(s, item);
                let first = nets.first().and_then(|(o, _)| *o);
                for (o, n) in nets {
                    let holds = n.is_some_and(|n| {
                        part_on_net(m, n, *category, *to, min.as_ref(), max.as_ref())
                    });
                    if !holds {
                        out.push(found::on(e, item, occurrence(s, first, o)));
                    }
                }
            }
            Require::PulledTo { rail } => {
                let nets = nets_of(s, item);
                let first = nets.first().and_then(|(o, _)| *o);
                for (o, n) in nets {
                    if !n.is_some_and(|n| pulled_to(m, n, rail)) {
                        out.push(found::on(e, item, occurrence(s, first, o)));
                    }
                }
            }
            Require::ConnectedTo(q) => {
                let nets = nets_of(s, item);
                let first = nets.first().and_then(|(o, _)| *o);
                for (o, n) in nets {
                    let holds = n.is_some_and(|n| {
                        m.on[n].iter().any(|(c, _)| {
                            Some(*c) != o && q.eval(&Other::of(m, *c).subject()) == Some(true)
                        })
                    });
                    if !holds {
                        out.push(found::on(e, item, occurrence(s, first, o)));
                    }
                }
            }
            Require::Value { param, min, max } => {
                let occs: Vec<usize> = if item.kind == Some(Kind::Pin) {
                    item.occ_pins.iter().map(|(o, _)| *o).collect()
                } else {
                    item.occurrences.clone()
                };
                let first = occs.first().copied();
                for o in occs {
                    if value_within(m, o, param, min.as_ref(), max.as_ref()) == Some(false) {
                        out.push(found::on(e, item, occurrence(s, first, Some(o))));
                    }
                }
            }
            // Refused by the rule's judge until 18.E's pin data.
            Require::PinAttr(_) => {}
            Require::Name(pat) => {
                if !super::pattern::matches(pat, &item.name) {
                    out.push(found::on(
                        e,
                        item,
                        json!({"name": item.name, "pattern": pat}),
                    ));
                }
            }
            Require::Naming(Convention::ActiveLow) => {
                if let Some(why) = active_low_fault(&item.name, cx.active_low) {
                    let mut f = found::on(e, item, json!({"name": item.name, "why": why}));
                    f.message = format!("{} ({why})", f.message);
                    out.push(f);
                }
            }
            _ => {}
        }
    }
    out
}
