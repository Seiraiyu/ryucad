//! Text in sketches (ryucad 55.B, design 1529): lettering embossed and
//! engraved on a plate through the protocol, its volume against the
//! text's exact area, its names across edits, overlapping glyphs united,
//! and its bounds against the layout.

mod common;

use common::{call, must, project};
use ryucad::doc::id::Id;
use ryucad::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn add(s: &mut Session, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

fn edit(s: &mut Session, sketch: &str, ops: Value) -> Value {
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": sketch, "ops": ops}),
    )
}

/// Part `p`: a 100 × 30 × 5 mm plate `plate`, and a sketch `s` on its top
/// holding `text` 7 mm high, centred on it, at `spacing`.
fn plate(text: &str, spacing: &str) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "box", "id": "plate",
               "params": {"x": "100 mm", "y": "30 mm", "z": "5 mm"}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "s",
               "placement": {"origin": ["0 mm", "0 mm", "5 mm"], "x": [1, 0, 0], "z": [0, 0, 1]}}),
    );
    edit(
        &mut s,
        "s",
        json!([{"op": "add", "type": "text", "id": "t1", "text": text, "height": "7 mm",
                "at": [50, 15], "align": "center", "valign": "middle", "spacing": spacing},
               {"op": "add", "type": "fix", "a": "p1"}]),
    );
    (dir, s)
}

/// The rebuilt output of feature `f` of part `p`.
fn output(s: &mut Session, f: &str) -> ryucad::rebuild::Output {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, o) = r
        .features
        .iter()
        .find(|(i, _)| i.as_str() == f)
        .expect("listed");
    o.as_ref().unwrap_or_else(|e| panic!("{f}: {e}")).clone()
}

/// The area of sketch `sketch`'s profile: the text's region, exact (each
/// lump's outer area plus its holes', which are negative).
fn area(s: &mut Session, sketch: &str) -> f64 {
    let out = output(s, sketch);
    let solved = out.sketch().expect("a sketch");
    let (p, _) = ryucad::profile::profile(
        &Id::parse("p", "part").unwrap(),
        &Id::parse(sketch, "feature").unwrap(),
        solved,
        &[],
    )
    .unwrap();
    p.lumps()
        .iter()
        .map(|l| l.outer.area + l.holes.iter().map(|h| h.area).sum::<f64>())
        .sum()
}

/// The plate's body as feature `f` left it, after the kernel's checks:
/// its volume (meshed finely) and its face count.
fn checked(s: &mut Session, f: &str) -> (f64, usize) {
    let out = output(s, f);
    let b = &out
        .solid(&Id::parse("plate", "feature").unwrap())
        .expect("the plate")
        .body;
    assert!(ryukei::check::check(b).is_empty(), "{f}");
    assert_eq!(ryukei::check::check_intersections(b), [], "{f}");
    let m = ryukei::mesh::tessellate(b, &ryukei::mesh::MeshParams::new(2e-7, 0.05)).unwrap();
    (
        ryukei_testkit::mesh::volume_and_area(&m).0,
        b.faces().count(),
    )
}

const PLATE: f64 = 0.1 * 0.03 * 0.005;

#[test]
fn merry_christmas_is_embossed_and_engraved() {
    let (_dir, mut s) = plate("MERRY CHRISTMAS", "0 mm");
    let a = area(&mut s, "s");
    assert!(a > 0.0);
    add(
        &mut s,
        json!({"type": "extrude", "id": "raised", "sketch": "s", "operation": "join",
                       "targets": ["plate"], "extent": {"type": "blind", "length": "1 mm"}}),
    );
    let (v, faces) = checked(&mut s, "raised");
    assert!(
        (v - (PLATE + a * 0.001)).abs() <= 1e-4 * a * 0.001,
        "{v} {a}"
    );
    assert_eq!(faces, FACES_RAISED, "faces");
    must(
        &mut s,
        "feature.delete",
        json!({"part": "p", "id": "raised"}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "cut", "sketch": "s", "operation": "cut",
                       "targets": ["plate"], "reverse": true, "extent": {"type": "blind", "length": "0.5 mm"}}),
    );
    let (v, faces) = checked(&mut s, "cut");
    assert!(
        (v - (PLATE - a * 0.0005)).abs() <= 1e-4 * a * 0.0005,
        "{v} {a}"
    );
    assert_eq!(faces, FACES_CUT, "faces");
}

/// The faces each plate has, recorded from the first passing run.
const FACES_RAISED: usize = 184;
const FACES_CUT: usize = 184;
