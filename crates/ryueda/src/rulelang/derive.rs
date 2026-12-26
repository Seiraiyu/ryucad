//! A placement or drawing requirement as ryusch's instructions (ryueda
//! 18.D): what judging asks `instr::judge` of the layout, and what a
//! layout derives from a rule (Task 21).

use super::require::{AlignOn, Drawn, Require};
use super::subjects::{Item, Subjects};
use crate::query::{Kind, Query};
use ryusch::layout::{Axis, Instruction};

/// The first component `q` selects, by key order, that isn't `item`.
pub fn target<'s>(s: &'s Subjects, q: &Query, item: &Item) -> Option<&'s Item> {
    s.items.iter().find(|i| {
        i.kind == Some(Kind::Component) && i.key != item.key && q.eval(&i.subject()) == Some(true)
    })
}

/// A part's subject for lining up by pins: its first pin on a net the
/// other part has a pin on, else its body.
fn by_pin(s: &Subjects, a: &Item, b: &Item) -> String {
    let pins = |c: &Item| {
        s.items
            .iter()
            .filter(|i| i.kind == Some(Kind::Pin) && i.key.starts_with(&format!("{}/", c.key)))
            .collect::<Vec<_>>()
    };
    let theirs: Vec<Option<usize>> = pins(b).iter().map(|p| p.input_net).collect();
    pins(a)
        .into_iter()
        .find(|p| p.input_net.is_some() && theirs.contains(&p.input_net))
        .map_or(a.key.clone(), |p| p.key.clone())
}

/// The instructions `req` asks of `item`; empty for a requirement that
/// isn't placement or drawing, or one judged directly (a harness drawn
/// as one, a region or sheet no title or name matches).
pub fn instructions(item: &Item, req: &Require, s: &Subjects) -> Vec<Instruction> {
    let parts = || vec![item.key.clone()];
    match req {
        Require::Position { of, side, .. } => target(s, of, item)
            .map(|t| Instruction::Beside {
                parts: parts(),
                of: t.key.clone(),
                side: side.geom(),
            })
            .into_iter()
            .collect(),
        Require::Aligned { with, on } => {
            let Some(t) = target(s, with, item) else {
                return Vec::new();
            };
            let pair = match on {
                AlignOn::Body => vec![item.key.clone(), t.key.clone()],
                AlignOn::Pins => vec![by_pin(s, item, t), by_pin(s, t, item)],
            };
            [Axis::Row, Axis::Column]
                .into_iter()
                .map(|axis| Instruction::Align {
                    parts: pair.clone(),
                    axis,
                })
                .collect()
        }
        Require::Orient { rotation, mirror } => vec![Instruction::Orient {
            parts: parts(),
            rotation: *rotation,
            mirror: *mirror,
        }],
        Require::DrawnAs(d) => d
            .style()
            .map(|style| Instruction::Net {
                net: item.key.clone(),
                style,
                bus: None,
                force: false,
            })
            .into_iter()
            .collect(),
        Require::InRegion(pat) => s
            .items
            .iter()
            .find(|i| i.kind == Some(Kind::Region) && super::pattern::matches(pat, &i.name))
            .map(|r| Instruction::Region {
                title: r.name.clone(),
                parts: parts(),
            })
            .into_iter()
            .collect(),
        Require::OnSheet(pat) => s
            .items
            .iter()
            .find(|i| i.kind == Some(Kind::Sheet) && super::pattern::matches(pat, &i.name))
            .map(|sh| Instruction::Sheet {
                parts: parts(),
                sheet: sh.name.clone(),
            })
            .into_iter()
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether a harness is drawn as its harness line.
pub fn harness_drawn(item: &Item, s: &Subjects) -> bool {
    s.laid
        .outcome
        .layout
        .harnesses
        .get(&item.key)
        .is_some_and(|m| !m.is_empty())
}

/// Whether `d` is a drawing a harness takes.
pub fn is_harness(d: Drawn) -> bool {
    d == Drawn::Harness
}

/// What a part's derived instruction says of it, so a second rule saying
/// the same of the same part gives way to the first: its slot and part.
fn slots(ins: &Instruction) -> Vec<(&'static str, String)> {
    let slot = match ins {
        Instruction::Beside { .. } | Instruction::Edge { .. } | Instruction::Near { .. } => "place",
        Instruction::Orient { .. } => "orientation",
        Instruction::Sheet { .. } => "sheet",
        Instruction::Region { .. } => "region",
        Instruction::Net { net, .. } => return vec![("style", net.clone())],
        _ => return Vec::new(),
    };
    ins.parts().iter().map(|p| (slot, p.clone())).collect()
}

/// The instructions the rules in effect derive for block `b` as `built`
/// builds it (Task 21): every `design` rule of the organisation, the
/// libraries and the project that isn't `off` and asks where or how
/// something is drawn, never a person's, in layer then ID order; each
/// selected over what the input alone says (no layout: its regions are
/// the input's `region` instructions', and no item is on a sheet yet).
/// Where two rules say the same of one part, the first is kept; ryusch
/// gives way (`rule_overridden`) where one can't hold beside the written
/// instructions.
pub fn for_block(
    p: &crate::project::Project,
    b: &crate::design::BlockFiles,
    built: &crate::schem::Built,
) -> Vec<ryusch::input::Derived> {
    use super::rule::{Severity, When};
    let layers = super::cache::layers(p, None);
    let steering: Vec<&super::Effective> = layers
        .rules
        .iter()
        .filter(|e| {
            e.rule.when == When::Design
                && e.severity != Severity::Off
                && e.severity != Severity::Preference
                && e.rule.require.steers()
        })
        .collect();
    if steering.is_empty() {
        return Vec::new();
    }
    let _s = crate::profile::stage("rules.derive");
    // The input as a layout would see it before it is drawn: its idioms
    // found as no instruction chooses, and nothing placed.
    let laid = crate::schem::Laid {
        built: crate::schem::Built {
            input: built.input.clone(),
            of: built.of.clone(),
            stacks: built.stacks.clone(),
        },
        outcome: ryusch::engine::Outcome {
            layout: Default::default(),
            notes: Vec::new(),
            fallbacks: Default::default(),
            idioms: ryusch::idiom::find(&built.input, &Default::default()),
            flow: Default::default(),
            crowded: Default::default(),
            blocked: Default::default(),
        },
        stale: false,
        invalid: None,
    };
    let nl = super::design_of(p, &b.id).and_then(|d| crate::netlist::flattened(p, &d).ok());
    let empty = crate::netlist::Netlist {
        design: b.id.clone(),
        root: b.id.clone(),
        occurrences: Vec::new(),
        nets: Vec::new(),
        ties: Vec::new(),
    };
    let nl = nl.as_deref().unwrap_or(&empty);
    let mut s = Subjects::of(p, b, &laid, nl);
    // Regions as the written instructions title them.
    let mut titles: Vec<&str> = b
        .layout
        .as_ref()
        .and_then(|l| l.as_ref().ok())
        .map(|l| {
            l.instructions
                .values()
                .filter_map(|i| match i {
                    Instruction::Region { title, .. } => Some(title.as_str()),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    titles.sort();
    titles.dedup();
    for t in titles {
        s.items.push(Item {
            kind: Some(Kind::Region),
            key: format!("region:{t}"),
            name: t.to_owned(),
            ..Item::default()
        });
    }
    let mut taken = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for e in steering {
        for item in super::judge::selected(&s, e) {
            for ins in instructions(item, &e.rule.require, &s) {
                let slots = slots(&ins);
                if slots.iter().any(|x| taken.contains(x)) {
                    continue;
                }
                taken.extend(slots);
                out.push(ryusch::input::Derived {
                    rule: e.full.clone(),
                    instruction: ins,
                });
            }
        }
    }
    out
}
