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

/// A drill row's sort key: see [`order`].
type DrillOrder = (
    std::cmp::Reverse<i64>,
    std::cmp::Reverse<Option<i64>>,
    bool,
    &'static str,
    Option<(usize, usize)>,
);

/// Largest first; then slots before round holes, plated first, by kind
/// and span.
fn order(k: &DrillKey) -> DrillOrder {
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

/// A copper thickness as its weight to the half ounce: 35 µm is `1 oz`.
pub fn weight(t_nm: i64) -> String {
    let halves = (t_nm * 2 + 17_500) / 35_000;
    if halves % 2 == 0 {
        format!("{} oz", halves / 2)
    } else {
        format!("{}.5 oz", halves / 2)
    }
}

/// The stackup table: each layer top down, its material, thickness (one
/// decimal more than the document's), εr and copper weight, and the
/// total. A value the board doesn't hold prints `—` (#1588's fields
/// arrive with stage 19).
pub fn stackup_cells(
    s: &crate::board::stackup::Stackup,
    unit: DocUnit,
    precision: u32,
    standard: Standard,
) -> Table {
    use crate::board::stackup::StackLayer;
    let t = |s: &str| Cell::Text(s.to_owned());
    let header = ["LAYER", "MATERIAL", "THICKNESS", "εr", "COPPER"]
        .map(t)
        .to_vec();
    let names = crate::board::stackup::names(s.copper());
    let (mut copper, mut dielectric) = (0, 0);
    let thick = |nm: i64| value(nm, unit, precision + 1, standard);
    let mut rows: Vec<Vec<Cell>> = s
        .layers
        .iter()
        .map(|l| match l {
            StackLayer::Copper { thickness_nm, .. } => {
                copper += 1;
                vec![
                    Cell::Text(names.get(copper - 1).cloned().unwrap_or_default()),
                    t("Cu"),
                    Cell::Text(thick(*thickness_nm)),
                    t(""),
                    Cell::Text(weight(*thickness_nm)),
                ]
            }
            StackLayer::Dielectric {
                thickness_nm,
                material,
                er_ppm,
                ..
            } => {
                dielectric += 1;
                vec![
                    Cell::Text(format!("dielectric {dielectric}")),
                    Cell::Text(material.clone().unwrap_or_else(|| "—".into())),
                    Cell::Text(thick(*thickness_nm)),
                    Cell::Text(er_ppm.map_or_else(
                        || "—".into(),
                        |e| ryu_draw::dim::decimal(e as f64 / 1e6, 2, false),
                    )),
                    t(""),
                ]
            }
        })
        .collect();
    rows.push(vec![
        t("TOTAL"),
        t(""),
        Cell::Text(thick(s.thickness())),
        t(""),
        t(""),
    ]);
    Table::new(header, rows)
}

/// One controlled-impedance row: a net or pair on one copper layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImpRow {
    pub name: String,
    pub target_mohm: i64,
    pub layer: String,
    pub width: Option<i64>,
    pub gap: Option<i64>,
}

/// Each target's rows from 8.C's solve: a pair once, as `P / N` by its
/// halves' nets, each layer the solve covered, the width (and gap) it
/// gave, or none.
pub fn impedance_rows(
    target_of: &std::collections::BTreeMap<String, i64>,
    pair_of: &std::collections::BTreeMap<String, (String, crate::conn::Polarity)>,
    solved: &std::collections::BTreeMap<(String, usize), crate::board::rules::Solved>,
    layers: &[String],
) -> Vec<ImpRow> {
    use crate::board::rules::Solved;
    let mut by: std::collections::BTreeMap<(String, usize), ImpRow> =
        std::collections::BTreeMap::new();
    for ((net, l), s) in solved {
        let Some(&target) = target_of.get(net) else {
            continue;
        };
        let name = match pair_of.get(net) {
            Some((other, crate::conn::Polarity::P)) => format!("{net} / {other}"),
            Some((other, crate::conn::Polarity::N)) => format!("{other} / {net}"),
            None => net.clone(),
        };
        let (width, gap) = match s {
            Solved::Single { width, .. } => (Some(*width), None),
            Solved::Pair { width, gap, .. } => (Some(width.value), Some(gap.value)),
            _ => (None, None),
        };
        by.entry((name.clone(), *l)).or_insert(ImpRow {
            name,
            target_mohm: target,
            layer: layers
                .get(*l)
                .cloned()
                .unwrap_or_else(|| format!("copper {l}")),
            width,
            gap,
        });
    }
    by.into_values().collect()
}

/// Milliohms as ohms, to a tenth where one is held.
fn ohms(mohm: i64) -> String {
    if mohm % 1000 == 0 {
        format!("{} Ω", mohm / 1000)
    } else {
        format!(
            "{} Ω",
            ryu_draw::dim::decimal(mohm as f64 / 1000.0, 1, false)
        )
    }
}

pub fn impedance_cells(
    rows: &[ImpRow],
    unit: DocUnit,
    precision: u32,
    standard: Standard,
) -> Table {
    let t = |s: &str| Cell::Text(s.to_owned());
    let header = ["NET", "TARGET", "LAYER", "WIDTH", "GAP"].map(t).to_vec();
    let or_dash = |v: Option<i64>| {
        Cell::Text(v.map_or_else(|| "—".into(), |v| value(v, unit, precision, standard)))
    };
    let body = rows
        .iter()
        .map(|r| {
            vec![
                Cell::Text(r.name.clone()),
                Cell::Text(ohms(r.target_mohm)),
                Cell::Text(r.layer.clone()),
                or_dash(r.width),
                Cell::Text(
                    r.gap
                        .map_or_else(String::new, |g| value(g, unit, precision, standard)),
                ),
            ]
        })
        .collect();
    Table::new(header, body)
}

/// What a fabrication file holds, from its name's function part.
fn content(function: &str) -> String {
    match function {
        "profile" => "BOARD OUTLINE".into(),
        "pth" => "PLATED DRILL".into(),
        "npth" => "NON-PLATED DRILL".into(),
        f if f.starts_with("pth-l") => {
            let span = f
                .trim_start_matches("pth-")
                .to_uppercase()
                .replace('-', "–");
            format!("PLATED DRILL {span}")
        }
        f => f.replace('-', " ").to_uppercase(),
    }
}

/// The files `board export` writes for fabrication, named as it names
/// them (`<stem>-<function>.<ext>`, drills `.drl`), with their content.
pub fn files_of(stem: &str, layers: &[(&str, &str)], drills: &[&str]) -> Vec<(String, String)> {
    layers
        .iter()
        .map(|(f, ext)| (format!("{stem}-{f}.{ext}"), content(f)))
        .chain(
            drills
                .iter()
                .map(|f| (format!("{stem}-{f}.drl"), content(f))),
        )
        .collect()
}

pub fn files_cells(files: &[(String, String)]) -> Table {
    let header = vec![Cell::Text("FILE".into()), Cell::Text("CONTENT".into())];
    Table::new(
        header,
        files
            .iter()
            .map(|(n, c)| vec![Cell::Text(n.clone()), Cell::Text(c.clone())])
            .collect(),
    )
}

/// The board's BOM, one row a line (ryueda 20.E): a line of DNP parts
/// alone counts none and says DNP.
pub fn bom_cells(lines: &[ryupdm::lines::Line]) -> Table {
    let header = ["ITEM", "QTY", "REFDES", "VALUE", "FOOTPRINT", "MPN"]
        .map(|h| Cell::Text(h.into()))
        .to_vec();
    let col = |l: &ryupdm::lines::Line, k: &str| {
        Cell::Text(l.columns.get(k).cloned().unwrap_or_default())
    };
    Table::new(
        header,
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                vec![
                    Cell::Text((i + 1).to_string()),
                    Cell::Text(if l.quantity == 0 {
                        "DNP".into()
                    } else {
                        l.quantity.to_string()
                    }),
                    col(l, "refdes"),
                    col(l, "value"),
                    col(l, "footprint"),
                    col(l, "mpn"),
                ]
            })
            .collect(),
    )
}

/// The parts left off, by designator: exactly the board's DNP parts, and
/// one row `NONE` when there are none.
pub fn dnp_cells(parts: &[super::parts::Part]) -> Table {
    let header = vec![Cell::Text("REFDES".into()), Cell::Text("VALUE".into())];
    let mut rows: Vec<Vec<Cell>> = parts
        .iter()
        .filter(|p| p.dnp)
        .map(|p| {
            vec![
                Cell::Text(p.label.clone()),
                Cell::Text(p.value.clone().unwrap_or_default()),
            ]
        })
        .collect();
    if rows.is_empty() {
        rows.push(vec![Cell::Text("NONE".into()), Cell::Text(String::new())]);
    }
    Table::new(header, rows)
}

/// Above a table to its title's baseline, and the title's size.
pub const TITLE_GAP: f64 = 2.0;
pub const TITLE_SIZE: f64 = 3.5;

/// `kind`'s cells for `doc` on the board `inp` read.
pub fn table_of(
    kind: super::TableKind,
    doc: &super::Document,
    inp: &super::build::Inputs,
) -> Table {
    let (u, p, st) = (
        doc.unit(),
        doc.precision(),
        doc.standard(inp.standard).draw(),
    );
    match kind {
        super::TableKind::Drill => drill_cells(&drill_rows(&inp.shapes), u, p, st),
        super::TableKind::Stackup => stackup_cells(&inp.stackup, u, p, st),
        super::TableKind::Impedance => impedance_cells(&inp.impedance, u, p, st),
        super::TableKind::Layers => files_cells(&inp.files),
        super::TableKind::Bom => bom_cells(&inp.bom),
        super::TableKind::Dnp => dnp_cells(&inp.parts),
    }
}

/// `kind`'s table's size on the sheet, its title included: width, the
/// wider of its columns and its title (#1905), and height.
pub fn size(kind: super::TableKind, t: &Table) -> [f64; 2] {
    [
        t.widths()
            .iter()
            .sum::<f64>()
            .max(ryu_draw::font::width(kind.title(), TITLE_SIZE)),
        t.row * (t.rows.len() + 1) as f64 + TITLE_GAP + TITLE_SIZE,
    ]
}

/// `kind` drawn with its upper left corner (its title's) at `corner`, in
/// one block.
pub fn draw(
    kind: super::TableKind,
    t: &Table,
    corner: ryu_draw::P,
    standard: Standard,
) -> ryu_draw::dim::Drawn {
    let top = [corner[0], corner[1] - TITLE_SIZE - TITLE_GAP];
    let mut laid = ryu_draw::table::draw(
        standard,
        t,
        top,
        ryu_draw::table::Grow::Down,
        t.row * (t.rows.len() + 2) as f64,
    );
    laid.drawn.items.push(ryu_draw::Item::Text {
        text: kind.title().into(),
        at: [corner[0], corner[1] - TITLE_SIZE],
        size: TITLE_SIZE,
        angle: 0.0,
        anchor: ryu_draw::Anchor::Start,
        colour: ryu_draw::Colour::BLACK,
    });
    let [w, h] = size(kind, t);
    laid.drawn.boxes = vec![[[corner[0], corner[1] - h], [corner[0] + w, corner[1]]]];
    laid.drawn
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bom_table_is_the_boards_lines_and_the_dnp_table_its_parts_left_off() {
        use ryupdm::lines::Line;
        let line = |refdes: &str, dnp: &str, quantity: u64, value: &str| Line {
            key: value.into(),
            part: value.into(),
            project: None,
            revision: "working".into(),
            quantity,
            properties: Default::default(),
            defaulted: Vec::new(),
            columns: [
                ("refdes", refdes),
                ("dnp", dnp),
                ("value", value),
                ("footprint", "R_0402"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
        };
        let text = |c: &Cell| match c {
            Cell::Text(t) => t.clone(),
            other => format!("{other:?}"),
        };
        let rows = |t: &Table| -> Vec<Vec<String>> {
            t.rows
                .iter()
                .map(|r| r.iter().map(text).collect())
                .collect()
        };
        let t = bom_cells(&[line("R1, R2", "R3", 2, "10k"), line("", "C9", 0, "1u")]);
        let r = rows(&t);
        assert_eq!(r[0], ["1", "2", "R1, R2", "10k", "R_0402", ""]);
        assert_eq!(r[1], ["2", "DNP", "", "1u", "R_0402", ""]);
        let part = |label: &str, dnp: bool| crate::board::document::parts::Part {
            occurrence: label.to_lowercase(),
            label: label.into(),
            value: Some("1u".into()),
            bottom: false,
            at: [0, 0],
            rotation_mdeg: 0,
            dnp,
            owner: format!("b:{label}"),
            marks: Default::default(),
        };
        assert_eq!(
            rows(&dnp_cells(&[part("C1", false), part("C9", true)])),
            [["C9", "1u"]]
        );
        assert_eq!(rows(&dnp_cells(&[part("C1", false)]))[0][0], "NONE");
        assert_eq!(super::super::TableKind::Bom.title(), "BILL OF MATERIALS");
        assert_eq!(super::super::TableKind::Dnp.title(), "DO NOT POPULATE");
    }

    /// #1905: a narrow table is as wide as the title drawn over it, in
    /// what layout keeps clear and in the box the lint judges.
    #[test]
    fn a_title_wider_than_its_columns_counts() {
        let kind = super::super::TableKind::Dnp;
        let t = dnp_cells(&[]);
        let columns: f64 = t.widths().iter().sum();
        let title = ryu_draw::font::width("DO NOT POPULATE", TITLE_SIZE);
        assert!(title > columns, "{title} {columns}");
        assert_eq!(size(kind, &t)[0], title);
        let d = draw(kind, &t, [100.0, 200.0], ryu_draw::Standard::Asme);
        assert_eq!(
            d.boxes,
            [[[100.0, 200.0 - size(kind, &t)[1]], [100.0 + title, 200.0]]]
        );
        // One wider than its title keeps its columns' width.
        let bom = bom_cells(&[]);
        let columns: f64 = bom.widths().iter().sum();
        assert_eq!(size(super::super::TableKind::Bom, &bom)[0], columns);
    }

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
    #[test]
    fn a_stackup_reads_by_layer_with_copper_weights_and_its_total() {
        use crate::board::stackup::{StackLayer, Stackup};
        let s = Stackup {
            layers: vec![
                StackLayer::copper(35_000),
                StackLayer::Dielectric {
                    thickness_nm: 1_530_000,
                    material: Some("FR-4".into()),
                    er_ppm: Some(4_500_000),
                    loss_ppm: None,
                    er_at_hz: None,
                    form: None,
                },
                StackLayer::copper(17_500),
            ],
            ..Stackup::default()
        };
        let t = stackup_cells(
            &s,
            crate::board::document::DocUnit::Mm,
            2,
            ryu_draw::Standard::Asme,
        );
        let text = |r: usize, c: usize| match &t.rows[r][c] {
            Cell::Text(s) => s.clone(),
            _ => panic!(),
        };
        assert_eq!(text(0, 0), "copper.top");
        assert_eq!(text(0, 4), "1 oz");
        assert_eq!(text(1, 1), "FR-4");
        assert_eq!(text(1, 2), "1.530");
        assert_eq!(text(1, 3), "4.50");
        assert_eq!(text(2, 4), "0.5 oz");
        assert_eq!(text(3, 0), "TOTAL");
        // 1.5825 mm, rounded half to even by `dim::decimal`.
        assert_eq!(text(3, 2), "1.582");
        assert_eq!(weight(70_000), "2 oz");
        assert_eq!(weight(52_500), "1.5 oz");
    }
    #[test]
    fn a_pair_is_one_row_a_layer_with_its_width_and_gap() {
        use crate::board::rules::{Resolved, Solved};
        use std::collections::BTreeMap;
        let mut target = BTreeMap::new();
        target.insert("usb_p".to_owned(), 90_000);
        target.insert("usb_n".to_owned(), 90_000);
        target.insert("rf".to_owned(), 50_000);
        let mut pair = BTreeMap::new();
        // Each half names its partner and its own polarity.
        pair.insert(
            "usb_p".to_owned(),
            ("usb_n".to_owned(), crate::conn::Polarity::P),
        );
        pair.insert(
            "usb_n".to_owned(),
            ("usb_p".to_owned(), crate::conn::Polarity::N),
        );
        let mut solved = BTreeMap::new();
        let r = |v: i64| Resolved {
            value: v,
            source: "solved".into(),
        };
        solved.insert(
            ("usb_p".to_owned(), 0),
            Solved::Pair {
                width: r(150_000),
                gap: r(160_000),
                model: "edge",
            },
        );
        solved.insert(
            ("usb_n".to_owned(), 0),
            Solved::Pair {
                width: r(150_000),
                gap: r(160_000),
                model: "edge",
            },
        );
        solved.insert(
            ("rf".to_owned(), 0),
            Solved::Single {
                width: 300_000,
                model: "micro",
            },
        );
        solved.insert(("rf".to_owned(), 1), Solved::NoData { entry: 1 });
        let names = crate::board::stackup::names(2);
        let rows = impedance_rows(&target, &pair, &solved, &names);
        assert_eq!(
            rows,
            [
                ImpRow {
                    name: "rf".into(),
                    target_mohm: 50_000,
                    layer: "copper.top".into(),
                    width: Some(300_000),
                    gap: None
                },
                ImpRow {
                    name: "rf".into(),
                    target_mohm: 50_000,
                    layer: "copper.bottom".into(),
                    width: None,
                    gap: None
                },
                ImpRow {
                    name: "usb_p / usb_n".into(),
                    target_mohm: 90_000,
                    layer: "copper.top".into(),
                    width: Some(150_000),
                    gap: Some(160_000)
                },
            ]
        );
        let t = impedance_cells(
            &rows,
            crate::board::document::DocUnit::Mm,
            2,
            ryu_draw::Standard::Asme,
        );
        assert_eq!(t.rows[0][1], Cell::Text("50 Ω".into()));
        assert_eq!(t.rows[1][3], Cell::Text("—".into()));
    }
    #[test]
    fn the_files_table_names_each_file_as_the_package_does() {
        let files = files_of(
            "buck",
            &[
                ("copper-top", "gtl"),
                ("copper-bottom", "gbl"),
                ("profile", "gm1"),
            ],
            &["pth", "pth-l1-l2", "npth"],
        );
        assert_eq!(
            files,
            [
                ("buck-copper-top.gtl".to_owned(), "COPPER TOP".to_owned()),
                ("buck-copper-bottom.gbl".into(), "COPPER BOTTOM".into()),
                ("buck-profile.gm1".into(), "BOARD OUTLINE".into()),
                ("buck-pth.drl".into(), "PLATED DRILL".into()),
                ("buck-pth-l1-l2.drl".into(), "PLATED DRILL L1–L2".into()),
                ("buck-npth.drl".into(), "NON-PLATED DRILL".into()),
            ]
        );
        let t = files_cells(&files);
        assert_eq!(t.header.len(), 2);
        assert_eq!(t.rows.len(), 6);
    }
}
