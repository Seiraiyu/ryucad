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

/// Session state fix 4 keeps (ryueda 20.E): the board's check, shapes and
/// owners are keyed by its files but its documents. Each case's cached
/// check is held to one built from the files on disk.
mod kept {
    use super::board_gen;
    use serde_json::{Value, json};
    use std::path::Path;

    fn put(dir: &Path, rel: &str, kind: &str, mut v: Value) {
        v["format"] = json!(ryueda::conn::format_of(kind, &v));
        v["kind"] = json!(kind);
        std::fs::write(dir.join(rel), ryueda::canonical::to_string(&v)).unwrap();
    }

    fn edit_json(dir: &Path, rel: &str, f: impl FnOnce(&mut Value)) {
        let path = dir.join(rel);
        let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        f(&mut v);
        std::fs::write(&path, ryueda::canonical::to_string(&v)).unwrap();
    }

    fn first_file(dir: &Path, sub: &str) -> String {
        let mut names: Vec<String> = std::fs::read_dir(dir.join(sub))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        format!("{sub}/{}", names[0])
    }

    /// The session's check against one built from the files on disk.
    fn as_rebuilt(s: &mut ryueda::session::Session, dir: &Path, what: &str) {
        let b = ryueda::id::Id::parse("main", "board").unwrap();
        let cached = s.board_check(&b).unwrap();
        let p = ryueda::project::Project::load(dir).unwrap();
        let full = ryueda::board::drc::check(&p, &p.boards[&b]).unwrap();
        assert_eq!(
            serde_json::to_value(&cached.findings).unwrap(),
            serde_json::to_value(&full.findings).unwrap(),
            "{what}: the kept check's findings"
        );
        assert_eq!(cached.shapes.pads.len(), full.shapes.pads.len(), "{what}");
        assert_eq!(
            cached.shapes.tracks.len(),
            full.shapes.tracks.len(),
            "{what}"
        );
    }

    #[test]
    fn a_board_files_edit_checks_the_board_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        board_gen::write(root, &board_gen::seeded_multilayer(1));
        board_gen::age(root);
        let mut s = ryueda::session::Session::open(root).unwrap();
        let b = ryueda::id::Id::parse("main", "board").unwrap();
        let placement = first_file(root, "boards/main/placements");
        let track = first_file(root, "boards/main/tracks");
        type Edit = Box<dyn Fn(&Path)>;
        let edits: Vec<(&str, Edit)> = vec![
            (
                "a placement",
                Box::new(move |d: &Path| {
                    edit_json(d, &placement, |v| {
                        v["at"][0] = json!(v["at"][0].as_i64().unwrap() + 1_000_000);
                    })
                }),
            ),
            (
                "a track",
                Box::new(move |d: &Path| {
                    let mut v: Value =
                        serde_json::from_str(&std::fs::read_to_string(d.join(&track)).unwrap())
                            .unwrap();
                    v["points"][1][1] = json!(v["points"][1][1].as_i64().unwrap() + 500_000);
                    std::fs::write(
                        d.join("boards/main/tracks/zz_added.json"),
                        ryueda::canonical::to_string(&v),
                    )
                    .unwrap();
                }),
            ),
            (
                "a rule",
                Box::new(|d: &Path| {
                    put(
                        d,
                        "boards/main/rules.json",
                        "ryueda.board-rules",
                        json!({"defaults": {"clearance_nm": 200_000}}),
                    )
                }),
            ),
            (
                "a net class",
                Box::new(|d: &Path| {
                    std::fs::create_dir_all(d.join("classes")).unwrap();
                    put(
                        d,
                        "classes/wide.json",
                        "ryueda.class",
                        json!({"name": "WIDE"}),
                    );
                    put(
                        d,
                        "boards/main/rules.json",
                        "ryueda.board-rules",
                        json!({"defaults": {"clearance_nm": 200_000},
                               "classes": {"wide": {"clearance_nm": 300_000}}}),
                    );
                    edit_json(d, "blocks/ch/nets/n1.json", |v| v["class"] = json!("wide"));
                }),
            ),
        ];
        for (what, edit) in edits {
            let before = s.board_check(&b).unwrap();
            let revision = s.project().boards[&b].revision.clone();
            edit(root);
            s.refresh_changes().unwrap();
            if what != "a net class" {
                assert_ne!(s.project().boards[&b].revision, revision, "{what}: read");
            }
            let after = s.board_check(&b).unwrap();
            assert!(
                !std::sync::Arc::ptr_eq(&before, &after),
                "{what}: the kept check was answered"
            );
            as_rebuilt(&mut s, root, what);
        }
    }

    #[test]
    fn a_kept_check_after_document_and_board_writes_is_a_rebuilt_one() {
        for seed in 0..4u64 {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path();
            board_gen::write(root, &board_gen::seeded_multilayer(seed));
            board_gen::age(root);
            let mut s = ryueda::session::Session::open(root).unwrap();
            let placements = std::fs::read_dir(root.join("boards/main/placements"))
                .unwrap()
                .flatten()
                .map(|e| format!("boards/main/placements/{}", e.file_name().to_string_lossy()))
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            let mut r = seed ^ 0x6b65_7074;
            let mut made = false;
            for step in 0..10 {
                let what = format!("seed {seed} step {step}");
                match board_gen::next(&mut r) % 3 {
                    0 if !made => {
                        ryueda::board::document::cmd::create(
                            &mut s,
                            "main",
                            &ryueda::board::document::cmd::CreateAsk {
                                kind: "fabrication",
                                ..Default::default()
                            },
                            None,
                        )
                        .unwrap();
                        made = true;
                    }
                    0 | 1 if made => {
                        let finish = format!("F{}", board_gen::next(&mut r) % 100);
                        let ops = [json!({"op": "set", "fields": {"fields": {"finish": finish}}})];
                        ryueda::board::document::cmd::edit(&mut s, "main", "fab", &ops, None)
                            .unwrap();
                    }
                    _ => {
                        let at = &placements[(board_gen::next(&mut r) as usize) % placements.len()];
                        let dx = (board_gen::next(&mut r) % 5) as i64 * 100_000;
                        edit_json(root, at, |v| {
                            v["at"][0] = json!(v["at"][0].as_i64().unwrap() + dx);
                        });
                        s.refresh_changes().unwrap();
                    }
                }
                as_rebuilt(&mut s, root, &what);
            }
        }
    }
}
