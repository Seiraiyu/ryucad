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
    r
}

/// The views' map once placed, for dimensions' offsets.
fn map(doc: &Document, vk: Key, inp: &Inputs) -> Option<super::view::Map> {
    super::view::Map::of(&doc.views[&vk], &inp.file)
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
    let mut slots: BTreeMap<(Key, i64, i64), usize> = BTreeMap::new();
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
        let slot_of = |slots: &mut BTreeMap<(Key, i64, i64), usize>, n: P| {
            let e = slots
                .entry((vk, n[0].round() as i64, n[1].round() as i64))
                .or_insert(0);
            *e += 1;
            *e - 1
        };
        let w = d.annotations.get_mut(&ak).expect("listed");
        match g {
            super::dims::Geom::Linear { feet, normal, .. } if a.offset.is_none() => {
                let side = ryu_draw::dim::linear_side(&pv, feet, normal);
                let s = slot_of(&mut slots, [normal[0] * side, normal[1] * side]);
                w.offset = Some(nm(ryu_draw::dim::linear_offset(&pv, feet, normal, side, s)));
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
}
