//! Board documents on seeded boards (design 1357 phase 9, ryueda 20.E):
//! both default documents of each, every hole and part where it belongs,
//! nothing outside its sheet, the same bytes from two sessions.

#[path = "support/board_gen.rs"]
mod board_gen;

use ryu_draw::Item;
use ryu_draw::table::Cell;
use ryueda::board::document::{cmd, lint, output, tables};
use ryueda::error::Code;
use std::collections::BTreeMap;

fn text(c: &Cell) -> String {
    match c {
        Cell::Text(t) => t.clone(),
        other => format!("{other:?}"),
    }
}

fn inside(p: [f64; 2], b: &[[f64; 2]; 2]) -> bool {
    (b[0][0]..=b[1][0]).contains(&p[0]) && (b[0][1]..=b[1][1]).contains(&p[1])
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "release only: cargo test -p ryueda --release --test document_props"
)]
fn seeded_boards_documents_hold_every_hole_and_part_once() {
    let mut bottoms = 0;
    let mut dnps = 0;
    for seed in 0..24u64 {
        let mut spec = board_gen::seeded_multilayer(seed);
        spec.designators = true;
        let dir = tempfile::tempdir().unwrap();
        board_gen::write(dir.path(), &spec);
        // Every fifth of the block's components DNP, in every channel.
        for i in (0..spec.parts).step_by(5) {
            board_gen::tag_dnp(dir.path(), i);
        }
        let mut s = ryueda::session::Session::open(dir.path()).unwrap();
        let mut pdfs = BTreeMap::new();
        for kind in ["fabrication", "assembly"] {
            let made = cmd::create(
                &mut s,
                "main",
                &cmd::CreateAsk {
                    kind,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
            let id = made["document"].as_str().unwrap().to_owned();
            let (_, _, doc, inp, built) = cmd::built(&mut s, "main", &id).unwrap();
            let l = lint::run(&id, &doc, &inp, &built, &Default::default());
            for f in &l.findings {
                assert!(
                    !matches!(f.error.code, Code::DwgOutside | Code::DwgViewOverlap),
                    "seed {seed} {id}: {}",
                    f.error
                );
            }
            pdfs.insert(id.clone(), output::pdf(&built, &doc.name));
            if kind == "fabrication" {
                let rows = tables::drill_rows(&inp.shapes);
                let total: usize = rows.iter().map(|r| r.count).sum();
                assert_eq!(total, inp.shapes.holes.len(), "seed {seed}");
                // Each hole marked once, by its row's index (the table's
                // and the view's marks count from 0), and each row's count
                // the holes that take its mark.
                let mut taken = vec![0; rows.len()];
                for h in &inp.shapes.holes {
                    let m = tables::mark_of(&rows, &inp.shapes, h);
                    assert!(m < rows.len(), "seed {seed}: mark {m}");
                    taken[m] += 1;
                }
                let counts: Vec<usize> = rows.iter().map(|r| r.count).collect();
                assert_eq!(taken, counts, "seed {seed}");
                continue;
            }
            bottoms += usize::from(inp.parts.iter().any(|p| p.bottom));
            dnps += inp.parts.iter().filter(|p| p.dnp).count();
            // Each designator in the BOM's REFDES cells, with its row's QTY.
            let mut listed: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for r in &tables::bom_cells(&inp.bom).rows {
                for d in text(&r[2])
                    .split(',')
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                {
                    listed.entry(d.to_owned()).or_default().push(text(&r[1]));
                }
            }
            let dnp: Vec<String> = tables::dnp_cells(&inp.parts)
                .rows
                .iter()
                .map(|r| text(&r[0]))
                .collect();
            // The texts drawn inside the views: the designators.
            let drawn: Vec<String> = built
                .sheets
                .iter()
                .flat_map(|sh| {
                    sh.items.iter().filter_map(|i| match i {
                        Item::Text { text, at, .. }
                            if sh.views.iter().any(|(_, b)| inside(*at, b)) =>
                        {
                            Some(text.clone())
                        }
                        _ => None,
                    })
                })
                .collect();
            for p in &inp.parts {
                let qty = listed.get(&p.label).cloned().unwrap_or_default();
                if p.dnp {
                    // Left off: in no fitted line (a `DNP` line at most).
                    assert!(
                        qty.iter().all(|q| q == "DNP"),
                        "seed {seed}: {}: {qty:?}",
                        p.label
                    );
                } else {
                    assert_eq!(qty.len(), 1, "seed {seed}: {} once in the BOM", p.label);
                    assert_ne!(qty[0], "DNP", "seed {seed}: {}", p.label);
                }
                assert_eq!(dnp.contains(&p.label), p.dnp, "seed {seed}: {}", p.label);
                let shown = drawn.iter().filter(|t| **t == p.label).count();
                assert_eq!(shown, 1, "seed {seed}: {} drawn once", p.label);
            }
        }
        // A second session builds the same bytes.
        let mut again = ryueda::session::Session::open(dir.path()).unwrap();
        for (id, bytes) in &pdfs {
            let (_, _, doc, _, built) = cmd::built(&mut again, "main", id).unwrap();
            assert_eq!(&output::pdf(&built, &doc.name), bytes, "seed {seed} {id}");
        }
    }
    assert!(bottoms >= 3, "{bottoms} boards with bottom parts");
    assert!(dnps > 0, "some part DNP");
}
