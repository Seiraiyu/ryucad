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
                .map(|at| vec![moved(*k, at, [dx, dy])])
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

/// The board's rules, by document type.
pub(crate) fn board(_doc: &Document, _inp: &Inputs, _out: &mut Vec<Raw>) {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::document::build::tests::{doc, inputs};

    const CROWDED: &str = r#"{"kind":"ryueda.board-document","format":1,"name":"Fab","type":"custom",
      "sheets":{"s1":{"size":"ansi_b","scale":"2:1"}},
      "views":{"v1":{"sheet":"s1","at":[150000000,140000000],"content":"fabrication"},
               "v2":{"sheet":"s1","at":[170000000,140000000],"content":"fabrication"}},
      "annotations":{"n1":{"type":"note","sheet":"s1","at":[30000000,150000000],"text":"ONE"},
                     "n2":{"type":"note","sheet":"s1","at":[30000000,150000000],"text":"TWO"},
                     "n3":{"type":"note","sheet":"s1","at":[425000000,200000000],"text":"PAST THE EDGE"}}}"#;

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
                let k = Key::parse(op["id"].as_str().unwrap(), crate::board::document::LETTERS).unwrap();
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
            again.iter().map(|r| (r.code, &r.message)).collect::<Vec<_>>()
        );
    }
}
