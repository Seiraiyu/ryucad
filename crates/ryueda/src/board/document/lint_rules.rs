//! The lint's rules (ryueda 20.E): ryucad's four shared ones over the
//! built sheets' boxes and lines, and the board's six over the document
//! and its inputs.

use super::Document;
use super::Key;
use super::build::{Built, Inputs};
use super::lint::Raw;
use ryu_draw::P;
use ryu_draw::place::{cross, inside, overlap};
use serde_json::{Value, json};

/// Sheet millimetres to the file's nanometres, to the micrometre.
fn nm(mm: f64) -> i64 {
    (mm * 1000.0).round() as i64 * 1000
}

/// The box holding `boxes`.
fn union(boxes: impl Iterator<Item = [P; 2]>) -> Option<[P; 2]> {
    boxes.reduce(|a, b| {
        [
            [a[0][0].min(b[0][0]), a[0][1].min(b[0][1])],
            [a[1][0].max(b[1][0]), a[1][1].max(b[1][1])],
        ]
    })
}

/// Where a key is in the laid-out file: a view's centre, an annotation's
/// corner.
fn at_of(doc: &Document, k: Key) -> Option<[i64; 2]> {
    doc.views
        .get(&k)
        .and_then(|v| v.at)
        .or_else(|| doc.annotations.get(&k).and_then(|a| a.at))
}

/// `mm` away from zero to the micrometre a place is written to: a move
/// back inside rounded short would leave its box outside still. What
/// `inside` allows is no step.
fn whole(mm: f64) -> f64 {
    (mm.abs() * 1000.0 - 1e-3).ceil().max(0.0).copysign(mm) / 1000.0
}

fn moved(k: Key, at: [i64; 2], by: [f64; 2]) -> Value {
    json!([{"op": "move", "id": k.to_string(), "at": [at[0] + nm(by[0]), at[1] + nm(by[1])]}])
}

/// ryucad's shared rules: views overlapping, texts overlapping, what is
/// outside the drawing area or in the title block, dimensions crossing.
/// The fixes start from the places the build drew: the laid-out ones.
pub(crate) fn shared(doc: &Document, inp: &Inputs, built: &Built, out: &mut Vec<Raw>) {
    let laid = super::layout::place(doc, inp);
    let doc = &laid;
    for s in &built.sheets {
        for (i, (a, ba)) in s.views.iter().enumerate() {
            for (b, bb) in &s.views[i + 1..] {
                if overlap(*ba, *bb) {
                    let fixes = at_of(doc, *b)
                        .map(|at| vec![moved(*b, at, [ba[1][0] - bb[0][0] + 10.0, 0.0])])
                        .unwrap_or_default();
                    out.push(Raw {
                        code: "dwg_view_overlap",
                        sheet: s.key,
                        message: format!("views {a} and {b} overlap"),
                        details: vec![("views", json!([a.to_string(), b.to_string()]))],
                        fixes,
                    });
                }
            }
        }
        // Each annotation's boxes as one.
        let mut keys: Vec<Key> = s.boxes.iter().map(|(k, _)| *k).collect();
        keys.sort();
        keys.dedup();
        let boxes: Vec<(Key, [P; 2])> = keys
            .iter()
            .filter_map(|k| {
                union(s.boxes.iter().filter(|(j, _)| j == k).map(|(_, b)| *b)).map(|b| (*k, b))
            })
            .collect();
        for (i, (a, ba)) in boxes.iter().enumerate() {
            for (b, bb) in &boxes[i + 1..] {
                if overlap(*ba, *bb) {
                    let fixes = at_of(doc, *b)
                        .map(|at| vec![moved(*b, at, [0.0, -(bb[1][1] - ba[0][1]) - 2.0])])
                        .unwrap_or_default();
                    out.push(Raw {
                        code: "dwg_text_overlap",
                        sheet: s.key,
                        message: format!("{a} and {b} overlap"),
                        details: vec![("annotations", json!([a.to_string(), b.to_string()]))],
                        fixes,
                    });
                }
            }
        }
        for (k, bx) in s.views.iter().chain(boxes.iter()) {
            let into = s.keep_out.iter().any(|ko| overlap(*bx, *ko));
            if inside(*bx, s.area) && !into {
                continue;
            }
            let dx = (s.area[0][0] - bx[0][0]).max(0.0) - (bx[1][0] - s.area[1][0]).max(0.0);
            let mut dy = (s.area[0][1] - bx[0][1]).max(0.0) - (bx[1][1] - s.area[1][1]).max(0.0);
            if into && dx == 0.0 && dy == 0.0 {
                // Above the title block.
                let top = s
                    .keep_out
                    .iter()
                    .filter(|ko| overlap(*bx, **ko))
                    .map(|ko| ko[1][1])
                    .fold(f64::MIN, f64::max);
                dy = top - bx[0][1] + 2.0;
            }
            let fixes = at_of(doc, *k)
                .map(|at| vec![moved(*k, at, [whole(dx), whole(dy)])])
                .unwrap_or_default();
            out.push(Raw {
                code: "dwg_outside",
                sheet: s.key,
                message: format!("{k} is outside sheet {}'s drawing area", s.key),
                details: vec![("annotation", json!(k.to_string()))],
                fixes,
            });
        }
        let mut crossed: Vec<(Key, Key)> = Vec::new();
        for (i, (a, la)) in s.lines.iter().enumerate() {
            for (b, lb) in &s.lines[i + 1..] {
                if a != b && !crossed.contains(&(*a, *b)) && cross(*la, *lb) {
                    crossed.push((*a, *b));
                    let off = doc.annotations.get(b).and_then(|x| x.offset).unwrap_or(0);
                    out.push(Raw {
                        code: "dwg_dimension_crossing",
                        sheet: s.key,
                        message: format!("dimensions {a} and {b} cross"),
                        details: vec![("annotations", json!([a.to_string(), b.to_string()]))],
                        fixes: vec![json!([{"op": "set", "id": b.to_string(), "fields": {"offset": off * 2}}])],
                    });
                }
            }
        }
    }
}

/// The board's rules, by document type: a custom document is held to none.
pub(crate) fn board(doc: &Document, inp: &Inputs, out: &mut Vec<Raw>) {
    use super::{AnnType, Axis, Content, DocType, Side, TableKind};
    let Some(s1) = doc.sheets.keys().next().copied() else {
        return;
    };
    let has_table = |t: TableKind| doc.annotations.values().any(|a| a.table == Some(t));
    let add = |value: Value| vec![json!([{"op": "add", "kind": "annotation", "value": value}])];
    match doc.kind {
        DocType::Fabrication => {
            let view = doc
                .views
                .iter()
                .find(|(_, v)| v.content == Content::Fabrication)
                .map(|(k, v)| (*k, v.sheet));
            for (axis, name) in [(Axis::X, "x"), (Axis::Y, "y")] {
                let done = doc.annotations.values().any(|a| {
                    a.kind == AnnType::Linear
                        && a.a.as_deref() == Some("outline")
                        && a.extent == Some(axis)
                });
                if !done {
                    out.push(Raw {
                        code: "dwg_overall_undimensioned",
                        sheet: view.map_or(s1, |(_, s)| s),
                        message: format!("the outline has no overall dimension in {name}"),
                        details: vec![("extent", json!(name))],
                        fixes: view
                            .map(|(v, _)| {
                                add(json!({"type": "linear", "view": v.to_string(), "a": "outline", "extent": name}))
                            })
                            .unwrap_or_default(),
                    });
                }
            }
            if !inp.shapes.holes.is_empty() && !has_table(TableKind::Drill) {
                out.push(Raw {
                    code: "dwg_drill_table_missing",
                    sheet: s1,
                    message: "the board is drilled and the document has no drill table".into(),
                    details: vec![],
                    fixes: add(json!({"type": "table", "sheet": s1.to_string(), "table": "drill"})),
                });
            }
            let layers = inp.stackup.copper();
            if layers > 2 && !has_table(TableKind::Stackup) {
                out.push(Raw {
                    code: "dwg_stackup_missing",
                    sheet: s1,
                    message: format!(
                        "the board has {layers} layers and the document no stackup table"
                    ),
                    details: vec![("layers", json!(layers))],
                    fixes: add(
                        json!({"type": "table", "sheet": s1.to_string(), "table": "stackup"}),
                    ),
                });
            }
        }
        DocType::Assembly => {
            let bottom = inp.parts.iter().filter(|p| p.bottom).count();
            let shown = doc
                .views
                .values()
                .any(|v| v.content == Content::Assembly && v.side == Side::Bottom);
            if bottom > 0 && !shown {
                out.push(Raw {
                    code: "dwg_bottom_view_missing",
                    sheet: s1,
                    message: format!("{bottom} part(s) are on the bottom and no view shows it"),
                    details: vec![("parts", json!(bottom))],
                    fixes: vec![json!([{"op": "add", "kind": "view", "value": {"sheet": s1.to_string(), "side": "bottom", "content": "assembly"}}])],
                });
            }
            if !has_table(TableKind::Bom) {
                out.push(Raw {
                    code: "dwg_bom_missing",
                    sheet: s1,
                    message: "the assembly document has no BOM table".into(),
                    details: vec![],
                    fixes: add(json!({"type": "table", "sheet": s1.to_string(), "table": "bom"})),
                });
            }
            // #1905: one finding a document, not one a part.
            let bom = doc
                .annotations
                .values()
                .find(|a| a.kind == AnnType::Table && a.table == Some(TableKind::Bom));
            let mut unnumbered: Vec<&str> = inp
                .bom
                .iter()
                .filter(|l| l.quantity > 0)
                .filter(|l| l.columns.get("mpn").is_none_or(|m| m.trim().is_empty()))
                .filter_map(|l| l.columns.get("refdes"))
                .flat_map(|r| r.split(','))
                .map(str::trim)
                .filter(|r| !r.is_empty())
                .collect();
            unnumbered.sort_by_cached_key(|r| crate::pdm::bom::designator_key(r));
            if let Some(t) = bom
                && !unnumbered.is_empty()
            {
                let named = unnumbered[..unnumbered.len().min(10)].join(", ");
                let more = match unnumbered.len().saturating_sub(10) {
                    0 => String::new(),
                    n => format!(" and {n} more"),
                };
                out.push(Raw {
                    code: "dwg_part_number_missing",
                    sheet: doc.sheet_of(t).unwrap_or(s1),
                    message: format!(
                        "{} part(s) in the BOM table have no part number: {named}{more}",
                        unnumbered.len()
                    ),
                    details: vec![("parts", json!(unnumbered))],
                    fixes: vec![],
                });
            }
        }
        DocType::Custom => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::TableKind;
    use crate::board::document::build::tests::{doc, inputs};

    const CROWDED: &str = r#"{"kind":"ryueda.board-document","format":1,"name":"Fab","type":"custom",
      "sheets":{"s1":{"size":"ansi_b","scale":"2:1"}},
      "views":{"v1":{"sheet":"s1","at":[150000000,140000000],"content":"fabrication"},
               "v2":{"sheet":"s1","at":[170000000,140000000],"content":"fabrication"}},
      "annotations":{"n1":{"type":"note","sheet":"s1","at":[30000000,150000000],"text":"ONE"},
                     "n2":{"type":"note","sheet":"s1","at":[30000000,150000000],"text":"TWO"},
                     "n3":{"type":"note","sheet":"s1","at":[425000000,200000000],"text":"PAST THE EDGE"}}}"#;

    #[test]
    fn the_board_rules_find_what_a_document_of_its_type_lacks() {
        let mut i = inputs();
        assert!(!i.shapes.holes.is_empty(), "the fixture is drilled");
        let bare = doc(
            r#"{"kind":"ryueda.board-document","format":1,"name":"Fab","type":"fabrication",
          "sheets":{"s1":{"size":"ansi_b"}},
          "views":{"v1":{"sheet":"s1","content":"fabrication"}}}"#,
        );
        let mut raw = Vec::new();
        board(&bare, &i, &mut raw);
        let codes: Vec<&str> = raw.iter().map(|r| r.code).collect();
        assert_eq!(
            codes,
            [
                "dwg_overall_undimensioned",
                "dwg_overall_undimensioned",
                "dwg_drill_table_missing"
            ]
        );
        assert_eq!(raw[0].details[0].1, json!("x"));
        assert_eq!(
            raw[0].fixes[0],
            json!([{"op": "add", "kind": "annotation", "value": {"type": "linear", "view": "v1", "a": "outline", "extent": "x"}}])
        );
        assert_eq!(
            raw[2].fixes[0],
            json!([{"op": "add", "kind": "annotation", "value": {"type": "table", "sheet": "s1", "table": "drill"}}])
        );
        // Four layers: the stackup too.
        i.stackup = crate::board::stackup::even(&crate::board::preset::JLC_2L, 4).unwrap();
        let mut raw = Vec::new();
        board(&bare, &i, &mut raw);
        assert!(raw.iter().any(|r| r.code == "dwg_stackup_missing"));
        // An assembly document of a board with bottom parts.
        i.parts = vec![crate::board::document::parts::Part {
            occurrence: "s1/c1".into(),
            label: "C1".into(),
            value: None,
            bottom: true,
            at: [0, 0],
            rotation_mdeg: 0,
            dnp: false,
            owner: "b:C1".into(),
            marks: Default::default(),
        }];
        let asm = doc(
            r#"{"kind":"ryueda.board-document","format":1,"name":"Asm","type":"assembly",
          "sheets":{"s1":{"size":"ansi_b"}},
          "views":{"v1":{"sheet":"s1","content":"assembly"}}}"#,
        );
        let mut raw = Vec::new();
        board(&asm, &i, &mut raw);
        let codes: Vec<&str> = raw.iter().map(|r| r.code).collect();
        assert_eq!(codes, ["dwg_bottom_view_missing", "dwg_bom_missing"]);
        assert_eq!(
            raw[0].fixes[0],
            json!([{"op": "add", "kind": "view", "value": {"sheet": "s1", "side": "bottom", "content": "assembly"}}])
        );
        // A custom document is held to nothing.
        let custom = doc(
            r#"{"kind":"ryueda.board-document","format":1,"name":"C","type":"custom",
          "sheets":{"s1":{"size":"ansi_b"}}}"#,
        );
        let mut raw = Vec::new();
        board(&custom, &i, &mut raw);
        assert!(raw.is_empty());
    }

    /// #1905: every fitted part with no part number is one finding.
    #[test]
    fn parts_without_a_number_are_one_warning() {
        let mut i = inputs();
        let line =
            |refdes: &str, dnp: &str, quantity: u64, mpn: Option<&str>| ryupdm::lines::Line {
                key: refdes.into(),
                part: refdes.into(),
                project: None,
                revision: "working".into(),
                quantity,
                properties: Default::default(),
                defaulted: Vec::new(),
                columns: [("refdes", Some(refdes)), ("dnp", Some(dnp)), ("mpn", mpn)]
                    .into_iter()
                    .filter_map(|(k, v)| Some((k.to_owned(), v?.to_owned())))
                    .collect(),
            };
        i.bom = vec![
            line("C2, C10", "C9", 2, None),
            line("C1", "", 1, None),
            line("U1", "", 1, Some("RP2040")),
            line("", "R7", 0, None),
        ];
        let asm = |kind: &str, table: &str| {
            doc(&format!(
                r#"{{"kind":"ryueda.board-document","format":1,"name":"Asm","type":"{kind}",
              "sheets":{{"s1":{{"size":"ansi_b"}},"s2":{{"size":"ansi_b"}}}},
              "views":{{"v1":{{"sheet":"s1","content":"assembly"}}}},
              "annotations":{{"t1":{{"type":"table","sheet":"s2","table":"{table}"}}}}}}"#
            ))
        };
        let found = |d: &Document, i: &Inputs| -> Vec<Raw> {
            let mut raw = Vec::new();
            board(d, i, &mut raw);
            raw.retain(|r| r.code == "dwg_part_number_missing");
            raw
        };
        let raw = found(&asm("assembly", "bom"), &i);
        assert_eq!(raw.len(), 1);
        assert_eq!(raw[0].sheet.to_string(), "s2", "the BOM table's sheet");
        assert_eq!(
            raw[0].message,
            "3 part(s) in the BOM table have no part number: C1, C2, C10"
        );
        assert_eq!(raw[0].details, [("parts", json!(["C1", "C2", "C10"]))]);
        assert!(raw[0].fixes.is_empty(), "only the designer knows it");
        assert!(
            found(&asm("assembly", "dnp"), &i).is_empty(),
            "no BOM table"
        );
        assert!(found(&asm("fabrication", "bom"), &i).is_empty());
        // Ten are named; all are in the details.
        i.bom = (1..=12)
            .map(|n| line(&format!("R{n}"), "", 1, Some("")))
            .collect();
        let raw = found(&asm("assembly", "bom"), &i);
        assert!(
            raw[0].message.ends_with("R10 and 2 more"),
            "{}",
            raw[0].message
        );
        assert_eq!(raw[0].details[0].1.as_array().unwrap().len(), 12);
        i.bom.truncate(0);
        assert!(found(&asm("assembly", "bom"), &i).is_empty());
    }

    /// #1905: a DNP table placed by its columns alone ran its title past
    /// the frame, and nothing said so.
    #[test]
    fn a_tables_title_past_the_frame_is_outside() {
        let d = doc(
            r#"{"kind":"ryueda.board-document","format":1,"name":"Asm","type":"custom",
          "sheets":{"s1":{"size":"ansi_b"}},
          "annotations":{"t1":{"type":"table","sheet":"s1","at":[100000000,200000000],"table":"dnp"}}}"#,
        );
        let i = inputs();
        let kind = TableKind::Dnp;
        let t = crate::board::document::tables::table_of(kind, &d, &i);
        let columns: f64 = t.widths().iter().sum();
        let right = crate::board::document::build::build(&d, &i).sheets[0].area[1][0];
        let mut d = d;
        let k = Key::parse("t1", crate::board::document::LETTERS).unwrap();
        // Its columns end 1 mm inside the frame.
        d.annotations.get_mut(&k).unwrap().at =
            Some([((right - columns - 1.0) * 1e6) as i64, 200_000_000]);
        let outside = |d: &Document| {
            let mut raw = Vec::new();
            shared(
                d,
                &i,
                &crate::board::document::build::build(d, &i),
                &mut raw,
            );
            raw.retain(|r| r.code == "dwg_outside");
            raw
        };
        let raw = outside(&d);
        assert_eq!(raw.len(), 1);
        let at = &raw[0].fixes[0][0]["at"];
        d.annotations.get_mut(&k).unwrap().at =
            Some([at[0].as_i64().unwrap(), at[1].as_i64().unwrap()]);
        assert!(outside(&d).is_empty(), "the fix brings it in");
    }

    #[test]
    fn overlapping_views_texts_and_what_is_outside_are_found_with_fixes() {
        let d = doc(CROWDED);
        let i = inputs();
        let b = crate::board::document::build::build(&d, &i);
        let mut raw = Vec::new();
        shared(&d, &i, &b, &mut raw);
        let codes: Vec<&str> = raw.iter().map(|r| r.code).collect();
        for c in ["dwg_view_overlap", "dwg_text_overlap", "dwg_outside"] {
            assert!(codes.contains(&c), "{c}: {codes:?}");
        }
        let v = raw.iter().find(|r| r.code == "dwg_view_overlap").unwrap();
        assert_eq!(v.fixes[0][0]["op"], "move");
        assert_eq!(v.fixes[0][0]["id"], "v2");
        let t = raw.iter().find(|r| r.code == "dwg_text_overlap").unwrap();
        assert_eq!(t.fixes[0][0]["id"], "n2");
        // Applying the fixes leaves none.
        let mut fixed = d.clone();
        for r in &raw {
            for op in r.fixes[0].as_array().unwrap() {
                let k = Key::parse(op["id"].as_str().unwrap(), crate::board::document::LETTERS)
                    .unwrap();
                let at = [op["at"][0].as_i64().unwrap(), op["at"][1].as_i64().unwrap()];
                if let Some(v) = fixed.views.get_mut(&k) {
                    v.at = Some(at);
                } else if let Some(a) = fixed.annotations.get_mut(&k) {
                    a.at = Some(at);
                }
            }
        }
        let b = crate::board::document::build::build(&fixed, &i);
        let mut again = Vec::new();
        shared(&fixed, &i, &b, &mut again);
        assert!(
            again.is_empty(),
            "{:?}",
            again
                .iter()
                .map(|r| (r.code, &r.message))
                .collect::<Vec<_>>()
        );
    }
}
