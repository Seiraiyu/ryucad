//! A board document's derived tables (design 1357), read from the board
//! each time and never stored: drills, stackup, controlled impedance and
//! the fabrication files. Drill marks follow the drill table's rows,
//! largest first, so the same board always gets the same marks.

use super::DocUnit;
use crate::board::shapes::{BoardShapes, HoleInfo, HoleOf};
use ryu_copper::layout::HoleShape;
use ryu_draw::Standard;
use ryu_draw::symbol::{Run, Symbol};
use ryu_draw::table::{Cell, Table};

/// One drill: its finished diameter, a slot's length, plating, what it
/// is, a blind or buried span, and how many.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrillRow {
    pub d: i64,
    pub slot: Option<i64>,
    pub plated: bool,
    pub kind: &'static str,
    /// Copper layers by index, for a blind or buried via only.
    pub span: Option<(usize, usize)>,
    pub count: usize,
}

type DrillKey = (i64, Option<i64>, bool, &'static str, Option<(usize, usize)>);

fn key(s: &BoardShapes, h: &HoleInfo) -> DrillKey {
    let (d, slot) = match h.shape {
        HoleShape::Round { d, .. } => (d, None),
        HoleShape::Slot { a, b, d } => {
            let len = ryu_math::hypot((b.x - a.x) as f64, (b.y - a.y) as f64).round() as i64 + d;
            (d, Some(len))
        }
    };
    let kind = match h.of {
        HoleOf::Via(_) => "VIA",
        HoleOf::Pad { .. } => "COMPONENT",
        HoleOf::Hole(_) => "MECHANICAL",
    };
    let n = s.n();
    let span = (h.span != (0, n.saturating_sub(1))).then_some(h.span);
    (d, slot, h.plated, kind, span)
}

/// Largest first; then slots before round holes, plated first, by kind
/// and span.
fn order(
    k: &DrillKey,
) -> (
    std::cmp::Reverse<i64>,
    std::cmp::Reverse<Option<i64>>,
    bool,
    &'static str,
    Option<(usize, usize)>,
) {
    (
        std::cmp::Reverse(k.0),
        std::cmp::Reverse(k.1),
        !k.2,
        k.3,
        k.4,
    )
}

/// The board's drills, one row each.
pub fn drill_rows(s: &BoardShapes) -> Vec<DrillRow> {
    let mut by: std::collections::BTreeMap<_, (DrillKey, usize)> =
        std::collections::BTreeMap::new();
    for h in &s.holes {
        let k = key(s, h);
        by.entry(order(&k)).or_insert((k, 0)).1 += 1;
    }
    by.into_values()
        .map(|((d, slot, plated, kind, span), count)| DrillRow {
            d,
            slot,
            plated,
            kind,
            span,
            count,
        })
        .collect()
}

/// The row (and so the mark) a hole takes.
pub fn mark_of(rows: &[DrillRow], s: &BoardShapes, h: &HoleInfo) -> usize {
    let (d, slot, plated, kind, span) = key(s, h);
    rows.iter()
        .position(|r| {
            r.d == d && r.slot == slot && r.plated == plated && r.kind == kind && r.span == span
        })
        .unwrap_or(0)
}

/// A mark's cell: its stroked symbol, or its letter.
fn mark_cell(i: usize) -> Cell {
    let n = u8::try_from(i).unwrap_or(u8::MAX);
    match ryu_draw::symbol::drill_letter(n) {
        Some(l) => Cell::Text(l),
        None => Cell::Runs(vec![Run::Symbol(Symbol::Drill(n))]),
    }
}

fn value(nm: i64, unit: DocUnit, precision: u32, standard: Standard) -> String {
    super::dims::text(nm as f64, unit, precision, standard)
}

/// The drill table: mark, finished size, plating, kind, span, count, and
/// the total.
pub fn drill_cells(rows: &[DrillRow], unit: DocUnit, precision: u32, standard: Standard) -> Table {
    let t = |s: &str| Cell::Text(s.to_owned());
    let header = ["MARK", "FINISHED SIZE", "PLATING", "KIND", "SPAN", "QTY"]
        .map(t)
        .to_vec();
    let mut body: Vec<Vec<Cell>> = rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let size = match r.slot {
                None => Cell::Runs(vec![
                    Run::Symbol(Symbol::Diameter),
                    Run::Text(value(r.d, unit, precision, standard)),
                ]),
                Some(len) => Cell::Text(format!(
                    "{} × {} SLOT",
                    value(r.d, unit, precision, standard),
                    value(len, unit, precision, standard)
                )),
            };
            vec![
                mark_cell(i),
                size,
                t(if r.plated { "PTH" } else { "NPTH" }),
                t(r.kind),
                Cell::Text(
                    r.span
                        .map(|(a, b)| format!("L{}–L{}", a + 1, b + 1))
                        .unwrap_or_default(),
                ),
                Cell::Text(r.count.to_string()),
            ]
        })
        .collect();
    let total: usize = rows.iter().map(|r| r.count).sum();
    body.push(vec![
        t(""),
        t(""),
        t(""),
        t(""),
        t("TOTAL"),
        Cell::Text(total.to_string()),
    ]);
    Table::new(header, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drills_group_by_size_largest_first_each_with_its_mark() {
        let (_, s) = crate::board::document::resolve::tests::fixture();
        let rows = drill_rows(&s);
        let summary: Vec<(i64, Option<i64>, bool, &str, usize)> = rows
            .iter()
            .map(|r| (r.d, r.slot, r.plated, r.kind, r.count))
            .collect();
        assert_eq!(
            summary,
            [
                (3_200_000, None, false, "MECHANICAL", 4),
                (1_000_000, None, true, "COMPONENT", 3),
                (800_000, Some(2_000_000), true, "COMPONENT", 1),
                (300_000, None, true, "VIA", 2),
            ]
        );
        let marks: Vec<usize> = s.holes.iter().map(|h| mark_of(&rows, &s, h)).collect();
        assert_eq!(marks, [0, 0, 0, 0, 3, 3, 1, 1, 1, 2]);
        let cells = drill_cells(
            &rows,
            crate::board::document::DocUnit::Mm,
            2,
            ryu_draw::Standard::Asme,
        );
        assert_eq!(cells.rows.len(), 5, "four drills and the total");
        assert_eq!(cells.rows[4][5], ryu_draw::table::Cell::Text("10".into()));
        assert_eq!(
            cells.rows[2][1],
            ryu_draw::table::Cell::Text("0.80 × 2.00 SLOT".into())
        );
    }
}
