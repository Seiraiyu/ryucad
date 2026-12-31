//! Board document layout (design 1357, ryucad's rules): a view with no
//! scale takes the largest standard scale its region holds with room for
//! dimensions, and one with no place the region's middle. A dimension
//! with no offset stacks past the view a slot at a time, as
//! `ryu_draw::dim` does for ryucad. Every place is rounded to the
//! micrometre and written back, so laying out a laid-out document changes
//! nothing.

use super::build::Inputs;
use super::{AnnType, Document, Key, Scale};
use ryu_draw::P;
use std::collections::BTreeMap;

/// Standard scales, largest first (sheet:board).
pub const SCALES: [(u32, u32); 13] = [
    (10, 1),
    (5, 1),
    (4, 1),
    (2, 1),
    (1, 1),
    (1, 2),
    (1, 4),
    (1, 5),
    (1, 10),
    (1, 20),
    (1, 50),
    (1, 100),
    (1, 200),
];
/// Room each side of a view for its dimensions, millimetres.
pub const DIM_ROOM: f64 = 24.0;
/// Between a column of tables or notes and the views.
pub const GAP: f64 = 8.0;

/// Sheet millimetres to sheet nanometres, to the micrometre.
pub fn nm(mm: f64) -> i64 {
    (mm * 1000.0).round() as i64 * 1000
}

/// The region of a sheet the views share: the area less the title block's
/// height at the bottom, and less what Tasks 18 and 19 reserve for
/// tables (right) and notes (bottom left).
pub fn view_region(doc: &Document, sk: Key, inp: &Inputs) -> [P; 2] {
    let sheet = &doc.sheets[&sk];
    let f = super::sheet::frame(
        sheet,
        doc.standard(inp.standard).draw(),
        &Default::default(),
    );
    let mut r = f.area;
    r[0][1] += super::sheet::TITLE[1] + GAP;
    let left = doc
        .annotations
        .values()
        .filter(|a| a.kind == AnnType::Table && doc.sheet_of(a) == Some(sk))
        .filter_map(|a| a.at)
        .map(|at| at[0] as f64 / 1e6)
        .fold(f64::INFINITY, f64::min);
    if left.is_finite() {
        r[1][0] = r[1][0].min(left - GAP);
    }
    let notes_top = doc
        .annotations
        .values()
        .filter(|a| a.kind == AnnType::Note && doc.sheet_of(a) == Some(sk))
        .filter_map(|a| a.at)
        .map(|at| at[1] as f64 / 1e6 + ryu_draw::dim::text_size(doc.standard(inp.standard).draw()))
        .fold(f64::NEG_INFINITY, f64::max);
    if notes_top.is_finite() {
        r[0][1] = r[0][1].max(notes_top + GAP);
    }
    r
}

/// The views' map once placed, for dimensions' offsets; `None` for a view
/// the document doesn't have, which `judge` refuses before a write.
fn map(doc: &Document, vk: Key, inp: &Inputs) -> Option<super::view::Map> {
    super::view::Map::of(doc.views.get(&vk)?, &inp.file)
}

/// `doc` with every missing scale, place and offset chosen.
pub fn place(doc: &Document, inp: &Inputs) -> Document {
    let mut d = doc.clone();
    let Some(outline) = crate::board::outline::contour(&inp.file.outline)
        .ok()
        .map(|c| c.bounds())
    else {
        return d;
    };
    let (bw, bh) = (
        (outline.max.x - outline.min.x) as f64 / 1e6,
        (outline.max.y - outline.min.y) as f64 / 1e6,
    );
    for sk in doc.sheets.keys() {
        let std = d.standard(inp.standard).draw();
        let f = super::sheet::frame(&d.sheets[sk], std, &Default::default());
        let floor = f.area[0][1] + super::sheet::TITLE[1] + GAP;
        let (mut x_right, mut y) = (f.area[1][0] - 4.0, f.area[1][1] - 4.0);
        let mut col_w: f64 = 0.0;
        let tables: Vec<Key> = d
            .annotations
            .iter()
            .filter(|(_, a)| {
                a.kind == AnnType::Table && d.sheet_of(a) == Some(*sk) && a.at.is_none()
            })
            .map(|(k, _)| *k)
            .collect();
        for tk in tables {
            let Some(kind) = d.annotations[&tk].table else {
                continue;
            };
            let sz = super::tables::size(kind, &super::tables::table_of(kind, &d, inp));
            if y - sz[1] < floor && col_w > 0.0 {
                x_right -= col_w + GAP;
                y = f.area[1][1] - 4.0;
                col_w = 0.0;
            }
            col_w = col_w.max(sz[0]);
            d.annotations.get_mut(&tk).expect("listed").at = Some([nm(x_right - sz[0]), nm(y)]);
            y -= sz[1] + GAP;
        }
        let mut y_note = f.area[0][1] + 4.0;
        let notes: Vec<Key> = d
            .annotations
            .iter()
            .filter(|(_, a)| {
                a.kind == AnnType::Note && d.sheet_of(a) == Some(*sk) && a.at.is_none()
            })
            .map(|(k, _)| *k)
            .collect();
        for nk in notes {
            let a = &d.annotations[&nk];
            let text = a
                .text
                .clone()
                .or_else(|| {
                    a.template
                        .as_deref()
                        .and_then(super::notes::template)
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            let n = text.split('\n').count();
            let h = super::notes::height(n, std);
            let at = [
                f.area[0][0] + 4.0,
                y_note + h - ryu_draw::dim::text_size(std),
            ];
            d.annotations.get_mut(&nk).expect("listed").at = Some([nm(at[0]), nm(at[1])]);
            y_note += h + GAP;
        }
        let region = view_region(&d, *sk, inp);
        let views: Vec<Key> = d
            .views
            .iter()
            .filter(|(_, v)| v.sheet == *sk)
            .map(|(k, _)| *k)
            .collect();
        let n = views.len().max(1) as f64;
        let w = (region[1][0] - region[0][0]) / n;
        let h = region[1][1] - region[0][1];
        for (i, vk) in views.iter().enumerate() {
            let slot = [region[0][0] + w * i as f64, region[0][1]];
            let sheet_scale = d.sheets[sk].scale;
            let v = d.views.get_mut(vk).expect("listed");
            if v.scale.is_none() && sheet_scale.is_none() {
                let fits = |k: f64| bw * k + 2.0 * DIM_ROOM <= w && bh * k + 2.0 * DIM_ROOM <= h;
                let (s, b) = SCALES
                    .iter()
                    .copied()
                    .find(|(s, b)| fits(f64::from(*s) / f64::from(*b)))
                    .unwrap_or(SCALES[SCALES.len() - 1]);
                v.scale = Some(Scale { sheet: s, board: b });
            } else if v.scale.is_none() {
                v.scale = sheet_scale;
            }
            if v.at.is_none() {
                v.at = Some([nm(slot[0] + w / 2.0), nm(slot[1] + h / 2.0)]);
            }
        }
    }
    // Dimensions: each view's stacked slots by side.
    let datums: BTreeMap<Key, [i64; 2]> = d
        .annotations
        .iter()
        .filter(|(_, a)| a.kind == AnnType::Datum)
        .map(|(k, a)| (*k, a.origin.unwrap_or([0, 0])))
        .collect();
    let board = super::resolve::Board {
        id: &inp.board,
        file: &inp.file,
        shapes: &inp.shapes,
        placements: &inp.placements,
        datums,
    };
    // Each view's linear dimensions stack a slot apart on each side (by
    // the side's outward normal). The slots placed ones hold are taken
    // first, so one added later stands past them, not on them.
    type Side = (Key, i64, i64);
    let mut slots: BTreeMap<Side, std::collections::BTreeSet<usize>> = BTreeMap::new();
    let side_key = |vk: Key, n: P| -> Side { (vk, n[0].round() as i64, n[1].round() as i64) };
    // A dimension standing left or right reads horizontally, so its slots
    // are as far apart as the view's widest value is wide, at least.
    let std = doc.standard(inp.standard).draw();
    let sz = ryu_draw::dim::text_size(std);
    let mut widest: BTreeMap<Key, f64> = BTreeMap::new();
    for a in d.annotations.values() {
        let (AnnType::Linear, Some(vk)) = (a.kind, a.view) else {
            continue;
        };
        let Some(m) = map(&d, vk, inp) else { continue };
        if let Ok(super::dims::Geom::Linear { value, .. }) = super::dims::geometry(a, &board, &m) {
            let p = a.precision.unwrap_or(d.precision());
            // What it says, its text and tolerance too (ryueda 20.F).
            let says = super::dims::says(a, value, Vec::new(), d.unit(), p, std);
            let mut t: String = says
                .runs
                .iter()
                .filter_map(|r| match r {
                    ryu_draw::symbol::Run::Text(t) => Some(t.as_str()),
                    _ => None,
                })
                .collect();
            if let Some((u, l)) = &says.stack {
                t.push_str(&format!(" {}", if u.len() > l.len() { u } else { l }));
            }
            let w = widest.entry(vk).or_default();
            *w = w.max(ryu_draw::font::width(&t, sz));
        }
    }
    // The offset of the `slot`th linear dimension on a side: the first
    // as `ryu_draw::dim` stands it, then a step a slot.
    let offset =
        |vk: Key, pv: &ryu_draw::place::View, feet: [P; 2], normal: P, side: f64, slot: usize| {
            let first = ryu_draw::dim::linear_offset(pv, feet, normal, side, 0).abs();
            let gap = ryu_draw::dim::linear_offset(pv, feet, normal, side, 1).abs() - first;
            let across = if normal[0].abs() > 0.5 {
                widest.get(&vk).copied().unwrap_or(0.0) + 2.0
            } else {
                0.0
            };
            (
                first,
                gap.max(across),
                side * (first + gap.max(across) * slot as f64),
            )
        };
    for a in d.annotations.values() {
        let (AnnType::Linear, Some(vk), Some(o)) = (a.kind, a.view, a.offset) else {
            continue;
        };
        let Some(m) = map(&d, vk, inp) else { continue };
        let Ok(super::dims::Geom::Linear { feet, normal, .. }) =
            super::dims::geometry(a, &board, &m)
        else {
            continue;
        };
        let pv = m.place();
        let side = if o < 0 { -1.0 } else { 1.0 };
        let (first, step, _) = offset(vk, &pv, feet, normal, side, 0);
        let at = ((o.abs() as f64 / 1e6 - first) / step).round();
        if at >= 0.0 {
            slots
                .entry(side_key(vk, [normal[0] * side, normal[1] * side]))
                .or_default()
                .insert(at as usize);
        }
    }
    let keys: Vec<Key> = d.annotations.keys().copied().collect();
    for ak in keys {
        let a = d.annotations[&ak].clone();
        let Some(vk) = a.view else { continue };
        let Some(m) = map(&d, vk, inp) else { continue };
        let pv = m.place();
        let Ok(g) = (match a.kind {
            AnnType::Linear | AnnType::Ordinate | AnnType::Radius | AnnType::Diameter => {
                super::dims::geometry(&a, &board, &m)
            }
            _ => continue,
        }) else {
            continue;
        };
        let slot_of = |slots: &mut BTreeMap<Side, std::collections::BTreeSet<usize>>, n: P| {
            let taken = slots.entry(side_key(vk, n)).or_default();
            let free = (0..).find(|s| !taken.contains(s)).expect("a free slot");
            taken.insert(free);
            free
        };
        let w = d.annotations.get_mut(&ak).expect("listed");
        match g {
            super::dims::Geom::Linear { feet, normal, .. } if a.offset.is_none() => {
                let side = ryu_draw::dim::linear_side(&pv, feet, normal);
                let s = slot_of(&mut slots, [normal[0] * side, normal[1] * side]);
                w.offset = Some(nm(offset(vk, &pv, feet, normal, side, s).2));
            }
            super::dims::Geom::Ordinate {
                foot, horizontal, ..
            } if a.offset.is_none() => {
                w.offset = Some(nm(ryu_draw::dim::ordinate_offset(&pv, foot, horizontal)));
            }
            super::dims::Geom::Radial { centre, r, .. } if a.at.is_none() => {
                let room = || {
                    ryu_draw::place::Clearance::new(
                        std::iter::empty(),
                        Vec::new(),
                        [[f64::MIN, f64::MIN], [f64::MAX, f64::MAX]],
                        &[],
                    )
                };
                let std = doc.standard(inp.standard).draw();
                let (_, shoulder) = ryu_draw::dim::radial(
                    std,
                    &room,
                    &pv,
                    &[ryu_draw::symbol::Run::Text("0".into())],
                    centre,
                    r,
                    None,
                );
                w.at = Some([nm(shoulder[0]), nm(shoulder[1])]);
            }
            _ => {}
        }
    }
    d
}

/// `doc` with every place, offset and chosen scale taken out, as `layout`
/// starts from. A sheet's own scale is the author's and stays.
pub fn strip(doc: &Document) -> Document {
    let mut d = doc.clone();
    for v in d.views.values_mut() {
        v.at = None;
        v.scale = None;
    }
    for a in d.annotations.values_mut() {
        a.offset = None;
        if a.kind != AnnType::Datum {
            a.at = None;
        }
    }
    d
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::build::tests::{doc, inputs};
    use crate::board::document::{AnnType, TableKind};

    const BARE: &str = r#"{"kind":"ryueda.board-document","format":1,"name":"Fab","type":"fabrication",
      "sheets":{"s1":{"size":"ansi_b"}},
      "views":{"v1":{"sheet":"s1","content":"fabrication"}},
      "annotations":{"d1":{"type":"linear","view":"v1","a":"outline","extent":"x"},
                     "d2":{"type":"linear","view":"v1","a":"outline","extent":"y"},
                     "d3":{"type":"linear","view":"v1","a":"hole/m1","b":"hole/m2"},
                     "d4":{"type":"diameter","view":"v1","of":"hole/m1"}}}"#;

    #[test]
    fn layout_writes_a_scale_a_place_and_each_offset_and_holds_them() {
        let k = |s: &str| crate::board::document::Key::parse(s, "svd").unwrap();
        let placed = place(&doc(BARE), &inputs());
        let v = &placed.views[&k("v1")];
        // The largest standard scale the region takes: a 40 × 30 mm board
        // on ANSI B is 5:1.
        assert_eq!(v.scale.map(|s| s.to_string()).as_deref(), Some("5:1"));
        let at = v.at.unwrap();
        assert_eq!((at[0] % 1000, at[1] % 1000), (0, 0));
        let off = |s: &str| placed.annotations[&k(s)].offset;
        // Two below the outline stack a slot apart; the y extent stands right.
        assert!(off("d1").unwrap() < 0 && off("d3").unwrap() < off("d1").unwrap());
        assert!(off("d2").unwrap() > 0);
        assert!(placed.annotations[&k("d4")].at.is_some());
        // Laying out what is placed changes nothing.
        assert_eq!(place(&placed, &inputs()), placed);
        // And stripping it gives the same places again.
        assert_eq!(place(&strip(&placed), &inputs()), placed);
    }
    #[test]
    fn tables_stand_in_a_column_right_of_the_views_and_draw_with_their_titles() {
        let mut d = doc(BARE);
        let k = |s: &str| crate::board::document::Key::parse(s, "svdt").unwrap();
        for (key, kind) in [("t1", TableKind::Drill), ("t2", TableKind::Stackup)] {
            let mut a = crate::board::document::Annotation::of(AnnType::Table);
            a.sheet = Some(k("s1"));
            a.table = Some(kind);
            d.annotations.insert(k(key), a);
        }
        let placed = place(&d, &inputs());
        let t1 = placed.annotations[&k("t1")].at.unwrap();
        let t2 = placed.annotations[&k("t2")].at.unwrap();
        assert!(t2[1] < t1[1], "the second table stands under the first");
        let v = placed.views[&k("v1")].at.unwrap();
        assert!(v[0] < t1[0].min(t2[0]), "views stay left of the column");
        let b = crate::board::document::build::build(&placed, &inputs());
        let s = &b.sheets[0];
        for title in ["DRILL TABLE", "STACKUP"] {
            assert!(
                s.items
                    .iter()
                    .any(|i| matches!(i, ryu_draw::Item::Text { text, .. } if text == title))
            );
        }
        // No table box crosses the frame's area or the title block.
        for (key, bx) in s.boxes.iter().filter(|(key, _)| key.kind == 't') {
            assert!(ryu_draw::place::inside(*bx, s.area), "{key}");
            assert!(
                !s.keep_out
                    .iter()
                    .any(|ko| ryu_draw::place::overlap(*bx, *ko)),
                "{key}"
            );
        }
        assert_eq!(place(&placed, &inputs()), placed);
    }

    #[test]
    fn a_dimension_added_later_takes_a_free_slot() {
        let k = |s: &str| crate::board::document::Key::parse(s, "svd").unwrap();
        let mut placed = place(&doc(BARE), &inputs());
        // Between the outline's bottom and top edges: vertical, its feet
        // on the view's middle, standing right as the y extent does.
        let mut a = crate::board::document::Annotation::of(AnnType::Linear);
        a.view = Some(k("v1"));
        a.a = Some("outline/e1".into());
        a.b = Some("outline/e3".into());
        placed.annotations.insert(k("d5"), a);
        let again = place(&placed, &inputs());
        let b = crate::board::document::build::build(&again, &inputs());
        let boxes = |key: &str| -> Vec<[ryu_draw::P; 2]> {
            b.sheets[0]
                .boxes
                .iter()
                .filter(|(x, _)| *x == k(key))
                .map(|(_, b)| *b)
                .collect()
        };
        for x in boxes("d5") {
            for y in boxes("d2") {
                assert!(!ryu_draw::place::overlap(x, y), "d5 {x:?} on d2 {y:?}");
            }
        }
        assert_eq!(place(&again, &inputs()), again);
    }
}
