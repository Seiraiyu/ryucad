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
