//! Pin-1 and polarity marks on an assembly view (ryueda 20.E, design 1357
//! phase 8), found from what the board and the design already hold: a
//! pad's number and its symbol pin's name. A part that says neither gets
//! no mark: a missing mark is better than a wrong one.

use crate::board::shapes::BoardShapes;
use crate::error::Result;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    /// A dot beside this pad.
    Pin1(String),
    /// A bar across this pad's outer side: the cathode, the minus.
    Cathode(String),
    /// A `+` beside this pad.
    Plus(String),
}

/// A part's mark and its marked pad's centre, board nanometres.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub mark: Mark,
    pub pad: Option<[i64; 2]>,
}

/// Whole pin names, compared case-insensitively. `C` and `A` are left
/// out: a fuse's, a switch's or a crystal's two pins may be named so, and
/// a diode named `K`/`A` is found by its `K`.
const CATHODE: [&str; 4] = ["K", "CATHODE", "-", "NEG"];
const PLUS: [&str; 3] = ["+", "ANODE", "POS"];

/// The mark of a part with `pads` (numbers) whose symbol pins are `pins`
/// (pad number, pin name).
pub fn rule(pads: &[&str], pins: &[(String, Option<String>)]) -> Mark {
    if pads.len() >= 3 {
        for first in ["1", "A1"] {
            if pads.contains(&first) {
                return Mark::Pin1(first.into());
            }
        }
        return Mark::None;
    }
    if pads.len() != 2 {
        return Mark::None;
    }
    // The one pad whose pin is named in `set`; none when both or neither are.
    let named = |set: &[&str]| {
        let hits: Vec<&String> = pins
            .iter()
            .filter(|(_, name)| {
                name.as_deref()
                    .is_some_and(|n| set.contains(&n.to_uppercase().as_str()))
            })
            .map(|(pad, _)| pad)
            .collect();
        (hits.len() == 1).then(|| hits[0].clone())
    };
    if let Some(p) = named(&CATHODE) {
        Mark::Cathode(p)
    } else if let Some(p) = named(&PLUS) {
        Mark::Plus(p)
    } else {
        Mark::None
    }
}

/// A design's parts' marks by occurrence, kept in the project's memo while
/// it holds the design and its netlist, as the occurrences are.
pub(crate) struct Held {
    token: crate::project::DesignToken,
    netlist: std::sync::Arc<crate::netlist::Netlist>,
    pub(crate) by: std::sync::Arc<OfDesign>,
}

/// Each occurrence with a mark (`None` left out), by local reference, and
/// how near its marked pad its footprint's own art marks it, where it does
/// (`lint::silk::marked`).
#[derive(Debug, Default)]
pub(crate) struct OfDesign {
    pub(crate) by: std::collections::BTreeMap<String, Mark>,
    pub(crate) drawn: std::collections::BTreeMap<String, i64>,
}

/// [`OfDesign`], each from its footprint's pad numbers and its
/// symbol's pins (ryueda 16.H's placement lint).
pub(crate) fn of_design(
    p: &crate::project::Project,
    n: &std::sync::Arc<crate::netlist::Netlist>,
    occs: &[crate::board::occ::Occ],
) -> std::sync::Arc<OfDesign> {
    if let Some(h) = p.memo.marks(&n.design)
        && h.token.holds(p)
        && std::sync::Arc::ptr_eq(&h.netlist, n)
    {
        return h.by.clone();
    }
    let mut made = OfDesign::default();
    // One footprint marks one pad alike wherever it is used.
    let mut art: std::collections::HashMap<
        (*const crate::footprint::Footprint, String),
        Option<i64>,
    > = Default::default();
    for o in &n.occurrences {
        let local = crate::board::occ::local(&n.design, &o.reference);
        let Some(fp) = occs
            .binary_search_by(|x| x.reference.as_str().cmp(&local))
            .ok()
            .and_then(|i| occs[i].footprint)
        else {
            continue;
        };
        let mut numbers: Vec<&str> = Vec::new();
        for x in fp.pads.values().filter_map(|x| x.number.as_deref()) {
            if !numbers.contains(&x) {
                numbers.push(x);
            }
        }
        let pins: Vec<(String, Option<String>)> = o
            .pins
            .iter()
            .flat_map(|pin| {
                let name = pin.text.clone().or_else(|| pin.name.clone());
                pin.pads.iter().map(move |pad| (pad.clone(), name.clone()))
            })
            .collect();
        let m = rule(&numbers, &pins);
        if let Mark::Pin1(pad) | Mark::Cathode(pad) | Mark::Plus(pad) = &m {
            let near = *art
                .entry((std::ptr::from_ref(fp), pad.clone()))
                .or_insert_with(|| crate::board::lint::silk::marked(fp, pad));
            if let Some(d) = near {
                made.drawn.insert(local.clone(), d);
            }
            made.by.insert(local, m);
        }
    }
    let by = std::sync::Arc::new(made);
    p.memo.put_marks(
        &n.design,
        std::sync::Arc::new(Held {
            token: crate::project::DesignToken::of(p),
            netlist: n.clone(),
            by: by.clone(),
        }),
    );
    by
}

/// Each of `parts`' marks, from the board's pads and the design's pins.
pub fn fill(
    parts: &mut [super::parts::Part],
    shapes: &BoardShapes,
    p: &crate::project::Project,
    board: &crate::id::Id,
) -> Result<()> {
    let b = crate::board::cmd::find(p, board.as_str())?;
    let design = b.board.item.as_ref().map_err(Clone::clone)?.design.clone();
    let n = crate::netlist::flattened(p, &design)?;
    fill_from(parts, shapes, &design, &n);
    Ok(())
}

/// [`fill`] from the design's netlist, flattened once by the caller.
pub fn fill_from(
    parts: &mut [super::parts::Part],
    shapes: &BoardShapes,
    design: &crate::id::Id,
    n: &crate::netlist::Netlist,
) {
    let pins: std::collections::BTreeMap<String, Vec<(String, Option<String>)>> = n
        .occurrences
        .iter()
        .map(|o| {
            let v = o
                .pins
                .iter()
                .flat_map(|pin| {
                    let name = pin.text.clone().or_else(|| pin.name.clone());
                    pin.pads.iter().map(move |pad| (pad.clone(), name.clone()))
                })
                .collect();
            (crate::board::occ::local(design, &o.reference), v)
        })
        .collect();
    // Each occurrence's numbered pads, in the board's order, found once
    // rather than a scan of every pad a part (ryueda 20.E: 4.4 s on a
    // 10,000-part board).
    let mut by: std::collections::HashMap<&str, Vec<(&str, [i64; 2])>> =
        std::collections::HashMap::new();
    for pi in &shapes.pads {
        if let Some(n) = pi.number.as_deref() {
            by.entry(pi.occurrence.as_str())
                .or_default()
                .push((n, [pi.at.x, pi.at.y]));
        }
    }
    for part in parts.iter_mut() {
        let pads = by
            .get(part.occurrence.as_str())
            .map_or(&[][..], Vec::as_slice);
        let mut numbers: Vec<&str> = pads.iter().map(|(n, _)| *n).collect();
        numbers.dedup();
        let mark = rule(
            &numbers,
            pins.get(&part.occurrence).map_or(&[][..], Vec::as_slice),
        );
        let pad = match &mark {
            Mark::Pin1(n) | Mark::Cathode(n) | Mark::Plus(n) => {
                pads.iter().find(|(m, _)| m == n).map(|(_, at)| *at)
            }
            Mark::None => None,
        };
        part.marks = Marks { mark, pad };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pins(names: &[(&str, &str)]) -> Vec<(String, Option<String>)> {
        names
            .iter()
            .map(|(pad, name)| ((*pad).into(), Some((*name).into())))
            .collect()
    }

    #[test]
    fn pin_one_and_polarity_are_found_by_pad_number_and_pin_name() {
        // Three pads or more: pad 1, else A1.
        assert_eq!(rule(&["1", "2", "3"], &[]), Mark::Pin1("1".into()));
        assert_eq!(rule(&["A1", "A2", "B1"], &[]), Mark::Pin1("A1".into()));
        assert_eq!(rule(&["G", "D", "S"], &[]), Mark::None);
        // Two pads: the cathode first, else the plus.
        assert_eq!(
            rule(&["1", "2"], &pins(&[("1", "K"), ("2", "A")])),
            Mark::Cathode("1".into())
        );
        assert_eq!(
            rule(&["1", "2"], &pins(&[("1", "-"), ("2", "+")])),
            Mark::Cathode("1".into())
        );
        assert_eq!(
            rule(&["1", "2"], &pins(&[("1", "+"), ("2", "~")])),
            Mark::Plus("1".into())
        );
        // Exact whole names only: C, A/B, C1/C2, K1/K2 and 1/2 are no polarity.
        for names in [
            [("1", "C"), ("2", "C")],
            [("1", "A"), ("2", "B")],
            [("1", "C1"), ("2", "C2")],
            [("1", "K1"), ("2", "K2")],
            [("1", "1"), ("2", "2")],
            [("1", "~"), ("2", "~")],
        ] {
            assert_eq!(rule(&["1", "2"], &pins(&names)), Mark::None, "{names:?}");
        }
        // Both pins in one set is no mark; case doesn't matter.
        assert_eq!(
            rule(&["1", "2"], &pins(&[("1", "-"), ("2", "NEG")])),
            Mark::None
        );
        assert_eq!(
            rule(&["1", "2"], &pins(&[("1", "~"), ("2", "cathode")])),
            Mark::Cathode("2".into())
        );
        assert_eq!(rule(&["1"], &[]), Mark::None);
    }

    #[test]
    fn a_placed_boards_parts_get_their_marks_pads() {
        let (_dir, p, board) = crate::board::shapes::tests::placed();
        let mut parts = super::super::parts::of(&p, &board).unwrap();
        let shapes = crate::board::shapes::build(&p, &p.boards[&board]).unwrap();
        fill(&mut parts, &shapes, &p, &board).unwrap();
        for part in &parts {
            assert_eq!(
                part.marks.pad.is_some(),
                part.marks.mark != Mark::None,
                "{part:?}"
            );
        }
    }
}
