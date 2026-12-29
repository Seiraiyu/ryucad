//! Each rule judged on a block's subjects (ryueda 18.D): electrical
//! requirements on the flattened design through design review's model,
//! naming on the names, placement and drawing on the layout through
//! ryusch's instruction judge, text on the drawn text.

use super::found::{self, Found};
use super::layers::Effective;
use super::require::{Convention, Drawn, Reads, Require, ValueFormat};
use super::rule;
use super::subjects::{Item, Subjects};
use crate::dreview::checklist::{part_on_net, pulled_to, value_within};
use crate::dreview::model::Model;
use crate::query::{Kind, Query, Subject};
use crate::standards::ActiveLow;
use ryusch::layout::Instruction;
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The items `e` selects: its kind, its `select` surely holding, and a
/// library rule's own components (and their pins) only.
pub fn selected<'s>(s: &'s Subjects, e: &Effective) -> Vec<&'s Item> {
    let Some(kind) = rule::kind_of(&e.rule.select).filter(|_| !e.rule.board()) else {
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

/// Whether a value is written RKM style: digits, a prefix letter (or
/// `R`) where the point would be, digits, and at most its unit's letter
/// (`4k7`, `100n`, `4u7F`, `0R`).
pub fn is_rkm(v: &str) -> bool {
    let v = v.trim();
    let Some(at) = v.find(|c: char| !c.is_ascii_digit()) else {
        return false;
    };
    let (lead, rest) = v.split_at(at);
    let mut chars = rest.chars();
    let prefix = chars.next();
    let tail: String = chars.collect();
    let digits = tail.trim_end_matches(|c: char| c.is_alphabetic() || c == 'Ω');
    let unit = &tail[digits.len()..];
    !lead.is_empty()
        && prefix.is_some_and(|c| "pnuµmkMGR".contains(c))
        && digits.bytes().all(|b| b.is_ascii_digit())
        && unit.chars().count() <= 1
        && unit.chars().all(|c| "FHΩR".contains(c))
}

/// Whether a value is written as an SI quantity with its unit (`4.7uF`,
/// `10 kOhm`), reading in its category's dimension.
pub fn is_si(v: &str, category: Option<&str>) -> bool {
    let dim = match category {
        Some("resistor") => ryu_doc::units::Dim::RESISTANCE,
        Some("capacitor") => ryu_doc::units::Dim::CAPACITANCE,
        Some("inductor") => ryu_doc::units::Dim::INDUCTANCE,
        _ => return true,
    };
    let unit = v.trim_end().ends_with(|c: char| "FHΩ".contains(c))
        || v.to_ascii_lowercase().ends_with("ohm");
    !is_rkm(v) && unit && crate::si::channel::quantity(v, dim).is_some()
}

/// The height of an item's text: a component's designator and value, a
/// label's or port's name.
fn text_size(s: &Subjects, item: &Item) -> Option<i64> {
    match item.kind? {
        Kind::Component => item
            .parts
            .first()
            .map(|p| s.laid.built.input.parts[*p].text.size),
        Kind::Label | Kind::Port => Some(ryusch::font::SIZE),
        _ => None,
    }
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

/// A derived instruction batch that would make `req` hold for `item`.
fn fixes(item: &Item, req: &Require, s: &Subjects) -> Vec<Vec<Instruction>> {
    super::derive::instructions(item, req, s)
        .into_iter()
        .take(1)
        .map(|i| vec![i])
        .collect()
}

/// A placement or drawing requirement judged on the layout: its first
/// instruction that doesn't hold (for `aligned`, when no axis does), as a
/// finding with the instruction and why.
fn drawing(s: &Subjects, e: &Effective, item: &Item) -> Option<Found> {
    let ins = super::derive::instructions(item, &e.rule.require, s);
    if ins.is_empty() {
        return None;
    }
    let input = &s.laid.built.input;
    let layout = &s.laid.outcome.layout;
    let judged: Vec<Result<(), String>> = ins
        .iter()
        .map(|i| ryusch::instr::judge(input, layout, i))
        .collect();
    let either = matches!(e.rule.require, Require::Aligned { .. });
    let failed = if either {
        if judged.iter().any(Result::is_ok) {
            None
        } else {
            Some(0)
        }
    } else {
        judged.iter().position(Result::is_err)
    };
    let why = match failed {
        Some(i) => judged[i].clone().err().unwrap_or_default(),
        None => {
            // `within_steps`: beside, and no further than that many steps.
            let Require::Position {
                within_steps: Some(n),
                ..
            } = &e.rule.require
            else {
                return None;
            };
            let Instruction::Beside { of, .. } = &ins[0] else {
                return None;
            };
            let gap = ryusch::instr::gap_of(input, layout, &item.key, of)?;
            if gap <= i64::from(*n) * ryusch::geom::GRID {
                return None;
            }
            format!(
                "{} is {:.2} mm from it; the rule allows {n} steps",
                item.name,
                gap as f64 / 1e6
            )
        }
    };
    let at = failed.unwrap_or(0);
    let mut f = found::on(e, item, json!({"instruction": ins[at], "why": why}));
    f.fixes = vec![vec![ins[at].clone()]];
    Some(f)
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
            // Judged in review, with a board (ryueda 22.F).
            Require::PinAttr(_) | Require::Near { .. } => {}
            // A board's, judged with it (ryueda 16.I): `selected` gives
            // none of these a block's items.
            Require::Distance { .. }
            | Require::Rotation(_)
            | Require::OnSide(_)
            | Require::LinedUp { .. }
            | Require::BoardEdge { .. }
            | Require::OnLayers(_)
            | Require::Vias { .. }
            | Require::LengthRatio { .. }
            | Require::Corners { .. }
            | Require::Reads(_)
            | Require::TextHeight { .. } => {}
            Require::Name(pat) => {
                if !super::pattern::matches(pat, &item.name) {
                    out.push(found::on(
                        e,
                        item,
                        json!({"name": item.name, "pattern": pat}),
                    ));
                }
            }
            Require::DrawnAs(Drawn::Harness) => {
                if item.kind != Some(Kind::Harness) || !super::derive::harness_drawn(item, s) {
                    out.push(found::on(
                        e,
                        item,
                        json!({"why": format!("{} isn't drawn as a harness line", item.name)}),
                    ));
                }
            }
            Require::InRegion(pat) => {
                if !item
                    .region
                    .as_deref()
                    .is_some_and(|r| super::pattern::matches(pat, r))
                {
                    let why = match &item.region {
                        Some(r) => format!("{} is in region {r:?}", item.name),
                        None => format!("{} is in no region", item.name),
                    };
                    let mut f = found::on(e, item, json!({"why": why}));
                    f.fixes = fixes(item, &e.rule.require, s);
                    out.push(f);
                }
            }
            Require::OnSheet(pat) => {
                let name = item
                    .sheet
                    .as_ref()
                    .and_then(|id| s.laid.outcome.layout.sheets.get(id))
                    .map(|x| x.name.clone());
                if !name
                    .as_deref()
                    .is_some_and(|n| super::pattern::matches(pat, n))
                {
                    let why = match &name {
                        Some(n) => format!("{} is on {n}", item.name),
                        None => format!("{} isn't placed", item.name),
                    };
                    let mut f = found::on(e, item, json!({"why": why}));
                    f.fixes = fixes(item, &e.rule.require, s);
                    out.push(f);
                }
            }
            Require::Position { .. }
            | Require::Aligned { .. }
            | Require::Orient { .. }
            | Require::DrawnAs(_) => {
                if let Some(f) = drawing(s, e, item) {
                    out.push(f);
                }
            }
            Require::ValueFormat(form) => {
                let Some(v) = item.value.as_deref() else {
                    continue;
                };
                let holds = match form {
                    ValueFormat::Rkm => is_rkm(v),
                    ValueFormat::Si => is_si(v, item.category.as_deref()),
                };
                if !holds {
                    let mut f = found::on(e, item, json!({"value": v}));
                    f.message = format!("{} ({v})", f.message);
                    out.push(f);
                }
            }
            Require::TextSize { min, max } => {
                let size = text_size(s, item);
                let read = |b: &Option<String>| {
                    b.as_deref().and_then(|t| {
                        crate::coord::nm(&Value::from(t), crate::units::Unit::Mm).ok()
                    })
                };
                let (lo, hi) = (read(min), read(max));
                if let Some(size) = size
                    && (lo.is_some_and(|lo| size < lo) || hi.is_some_and(|hi| size > hi))
                {
                    out.push(found::on(
                        e,
                        item,
                        json!({"size": format!("{:.2} mm", size as f64 / 1e6)}),
                    ));
                }
            }
            Require::LabelReads(Reads::Across) => {
                let labels = item
                    .kind
                    .filter(|k| matches!(k, Kind::Label | Kind::Net))
                    .and_then(|_| {
                        let key = item.key.strip_prefix("label:").unwrap_or(&item.key);
                        s.laid.outcome.layout.labels.get(key)
                    });
                let down = labels.into_iter().flatten().find(|l| {
                    matches!(l.side, ryusch::geom::Side::Up | ryusch::geom::Side::Down)
                        && l.kind == ryusch::layout::LabelKind::Net
                });
                if let Some(l) = down {
                    out.push(found::on(
                        e,
                        item,
                        json!({"why": format!("a label of {} reads up the sheet", item.name), "sheet": l.sheet}),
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
        }
    }
    out
}
