//! Text in sketches (ryucad 55.B, design 1529): lettering embossed and
//! engraved on a plate through the protocol, its volume against the
//! text's exact area, its names across edits, overlapping glyphs united,
//! and its bounds against the layout.

mod common;

use common::{must, project};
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

/// Where a face swept from text came from: its character, contour, run
/// and piece (none for a whole segment).
type Place = (u64, u64, u64, Option<u64>);

/// Each lateral face of feature `f` swept from text t1, by its origin
/// (char, contour, run, piece -- none for a whole segment): its name.
fn names(s: &mut Session, f: &str) -> BTreeMap<Place, String> {
    let i = must(s, "inspect", json!({"part": "p", "feature": f}));
    let mut out = BTreeMap::new();
    for face in i["bodies"][0]["faces"].as_array().unwrap() {
        let o = &face["origin"];
        if o["entity"] != "t1" {
            continue;
        }
        let n = |k: &str| o[k].as_u64().unwrap();
        out.insert(
            (n("char"), n("contour"), n("run"), o["piece"].as_u64()),
            face["name"].as_str().unwrap().to_owned(),
        );
    }
    out
}

#[test]
fn a_texts_names_survive_geometry_edits_and_follow_its_string() {
    let (_dir, mut s) = plate("MERRY", "0 mm");
    add(
        &mut s,
        json!({"type": "extrude", "id": "raised", "sketch": "s", "operation": "join",
                       "targets": ["plate"], "extent": {"type": "blind", "length": "1 mm"}}),
    );
    let first = names(&mut s, "raised");
    assert!(!first.is_empty());
    for op in [
        json!({"op": "set", "id": "t1", "height": "9 mm"}),
        json!({"op": "set", "id": "t1", "angle": "12 deg"}),
        json!({"op": "set", "id": "t1", "spacing": "0.4 mm"}),
        json!({"op": "move", "id": "t1", "at": [40, 12]}),
    ] {
        edit(&mut s, "s", json!([op.clone()]));
        assert_eq!(names(&mut s, "raised"), first, "after {op}");
    }
    // The string changed at its last character: the first four keep
    // their names. A segment is keyed by its place (character, contour,
    // run; design 1529), not its glyph, so the I's faces take the Y's
    // names where the two share a contour and run, and none of the first
    // four's.
    edit(
        &mut s,
        "s",
        json!([{"op": "set", "id": "t1", "text": "MERRI"}]),
    );
    let after = names(&mut s, "raised");
    for (k, n) in &first {
        if k.0 < 4 {
            assert_eq!(after.get(k), Some(n), "{k:?}");
        }
    }
    let last: Vec<(&Place, &String)> = after.iter().filter(|(k, _)| k.0 == 4).collect();
    assert!(!last.is_empty());
    for (k, n) in last {
        assert!(first.iter().all(|(j, m)| m != n || j == k), "{k:?}");
        if let Some(m) = first.get(k) {
            assert_eq!(m, n, "{k:?}: keyed by place");
        }
    }
}

#[test]
fn tight_tracking_unites_the_glyphs() {
    // At 7 mm, Inter's side bearings keep the glyphs apart to about
    // -1.3 mm (55.A's -1.8 mm at 10 mm, scaled); at -2 mm they overlap.
    let (_dir, mut s) = plate("MERRYCHRISTMAS", "-2 mm");
    add(
        &mut s,
        json!({"type": "extrude", "id": "raised", "sketch": "s", "operation": "join",
                       "targets": ["plate"], "extent": {"type": "blind", "length": "1 mm"}}),
    );
    let a = area(&mut s, "s");
    let (v, _) = checked(&mut s, "raised");
    assert!(
        (v - (PLATE + a * 0.001)).abs() <= 1e-4 * a * 0.001,
        "{v} {a}"
    );
    // Faces swept from pieces of split segments say so.
    let split = names(&mut s, "raised")
        .keys()
        .filter(|k| k.3.is_some())
        .count();
    assert!(split > 0, "the overlapping glyphs cut each other");
}

/// Text t1's ink box in sketch `s`, from sketch.get.
fn bounds(s: &mut Session) -> [[f64; 2]; 2] {
    let g = must(s, "sketch.get", json!({"part": "p", "sketch": "s"}));
    let b = &g["entities"]["t1"]["bounds"]["sketch"];
    let f = |c: usize, a: usize| b[c][a].as_f64().unwrap();
    [[f(0, 0), f(0, 1)], [f(1, 0), f(1, 1)]]
}

#[test]
fn lines_sit_where_align_and_valign_say() {
    use ryu_draw::font::layout::{Align, Spec, VAlign, layout};
    use ryu_draw::font::outline::{Bundled, Font};
    let font = Font::from_bytes(Bundled::InterRegular.bytes()).unwrap();
    let (_dir, mut s) = project();
    add(&mut s, json!({"type": "sketch", "id": "s"}));
    edit(
        &mut s,
        "s",
        json!([{"op": "add", "type": "text", "id": "t1", "text": "HH\nH", "height": "4 mm",
                "at": [20, 30]}]),
    );
    for (a, v, align, valign) in [
        ("start", "baseline", Align::Start, VAlign::Baseline),
        ("center", "middle", Align::Center, VAlign::Middle),
        ("end", "top", Align::End, VAlign::Top),
        ("center", "bottom", Align::Center, VAlign::Bottom),
    ] {
        edit(
            &mut s,
            "s",
            json!([{"op": "set", "id": "t1", "align": a, "valign": v}]),
        );
        let got = bounds(&mut s);
        let want = layout(
            &font,
            &Spec {
                text: "HH\nH",
                height: Some(0.004),
                width: None,
                align,
                valign,
                at: [0.02, 0.03],
                angle: 0.0,
                spacing: 0.0,
                line_spacing: None,
            },
        )
        .unwrap()
        .ink_bounds()
        .unwrap();
        assert_eq!(got, [want.0, want.1], "{a} {v}");
        // An H's ink runs from its baseline to its cap height exactly:
        // a top text's ink ends at the anchor, a bottom one's (its last
        // line an H) starts there.
        match v {
            "top" => assert!((got[1][1] - 0.03).abs() <= 1e-15, "{got:?}"),
            "bottom" => assert!((got[0][1] - 0.03).abs() <= 1e-15, "{got:?}"),
            _ => {}
        }
    }
}

#[test]
fn a_width_fits_the_widest_line() {
    let (_dir, mut s) = project();
    add(&mut s, json!({"type": "sketch", "id": "s"}));
    edit(
        &mut s,
        "s",
        json!([{"op": "add", "type": "text", "id": "t1", "text": "WIDE\nW", "width": "40 mm",
                "at": [0, 0]}]),
    );
    let g = must(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"}));
    let adv = g["entities"]["t1"]["advance"].as_f64().unwrap();
    assert!((adv - 0.04).abs() <= 1e-12, "{adv}");
    // With a height too, the smaller size wins: 40 mm wide is under 50 mm caps.
    edit(
        &mut s,
        "s",
        json!([{"op": "set", "id": "t1", "height": "50 mm"}]),
    );
    let g = must(&mut s, "sketch.get", json!({"part": "p", "sketch": "s"}));
    assert!((g["entities"]["t1"]["advance"].as_f64().unwrap() - 0.04).abs() <= 1e-12);
    assert!(g["entities"]["t1"]["height"].as_f64().unwrap() < 0.05);
}

/// The warnings of part `p`'s rebuild.
fn warnings(s: &mut Session) -> Vec<Value> {
    let part = Id::parse("p", "part").unwrap();
    s.rebuilt(&part).unwrap().warnings(&part)
}

/// Solids of the plate's body as feature `f` left it.
fn lumps(s: &mut Session, f: &str) -> usize {
    let out = output(s, f);
    ryucad::body::lumps(
        &out.solid(&Id::parse("plate", "feature").unwrap())
            .expect("the plate")
            .body,
    )
}

#[test]
fn a_cut_through_leaves_counters_as_islands_and_says_so() {
    let (_dir, mut s) = plate("ROAD", "0 mm");
    add(
        &mut s,
        json!({"type": "extrude", "id": "cut", "sketch": "s", "operation": "cut",
                       "targets": ["plate"], "reverse": true, "extent": {"type": "through_all"}}),
    );
    // R, O, A and D each have one counter: four islands beside the plate.
    assert_eq!(lumps(&mut s, "cut"), 5);
    let w = warnings(&mut s);
    let w = w
        .iter()
        .find(|w| w["code"] == "text_islands")
        .expect("text_islands");
    assert_eq!(w["feature"], "cut");
    assert_eq!(w["entities"], json!(["t1"]));
    assert_eq!(
        (w["lumps_before"].as_u64(), w["lumps_after"].as_u64()),
        (Some(1), Some(5))
    );
    // check reports it as a warning.
    let c = must(&mut s, "check", json!({"part": "p"}));
    assert!(
        c["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["code"] == "text_islands" && f["severity"] == "warning"),
        "{c}"
    );
    // A blind engrave leaves one lump and no warning.
    must(&mut s, "feature.delete", json!({"part": "p", "id": "cut"}));
    add(
        &mut s,
        json!({"type": "extrude", "id": "cut", "sketch": "s", "operation": "cut",
                       "targets": ["plate"], "reverse": true, "extent": {"type": "blind", "length": "1 mm"}}),
    );
    assert_eq!(lumps(&mut s, "cut"), 1);
    assert!(warnings(&mut s).iter().all(|w| w["code"] != "text_islands"));
}

/// Writes `bytes` into the project as `rel`, and has the session read it.
fn put(dir: &tempfile::TempDir, s: &mut Session, rel: &str, bytes: &[u8]) {
    let path = dir.path().join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
    s.refresh().unwrap();
}

const OTF: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../ryu-draw/tests/data/Inter-Regular.otf"
);

#[test]
fn a_cff_project_font_is_set_united_and_embossed() {
    let (dir, mut s) = plate("A", "0 mm");
    let otf = std::fs::read(OTF).unwrap();
    put(&dir, &mut s, "fonts/inter.otf", &otf);
    edit(
        &mut s,
        "s",
        json!([{"op": "set", "id": "t1", "text": "MERRY CHRISTMAS", "font": "fonts/inter.otf"}]),
    );
    let file: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("parts/p/features/s.json")).unwrap(),
    )
    .unwrap();
    let hash = blake3::hash(&otf).to_hex().to_string();
    assert_eq!(
        file["entities"]["t1"]["font"],
        json!({"file": "fonts/inter.otf", "blake3": hash})
    );
    let a = area(&mut s, "s");
    add(
        &mut s,
        json!({"type": "extrude", "id": "raised", "sketch": "s", "operation": "join",
               "targets": ["plate"], "extent": {"type": "blind", "length": "1 mm"}}),
    );
    let (v, _) = checked(&mut s, "raised");
    assert!(
        (v - (PLATE + a * 0.001)).abs() <= 1e-4 * a * 0.001,
        "{v} {a}"
    );
}

#[test]
fn font_faults_come_back_from_writes() {
    use ryucad::error::Code;
    let (dir, mut s) = plate("A", "0 mm");
    let set = |s: &mut Session, op: Value| {
        common::call(
            s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": [op]}),
        )
    };
    let e = set(
        &mut s,
        json!({"op": "set", "id": "t1", "font": "Comic Sans"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::FontMissing, "{e}");
    let e = set(
        &mut s,
        json!({"op": "set", "id": "t1", "font": "fonts/absent.ttf"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::FontMissing, "{e}");
    put(&dir, &mut s, "fonts/bad.ttf", b"not a font at all");
    let e = set(
        &mut s,
        json!({"op": "set", "id": "t1", "font": "fonts/bad.ttf"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::FontUnsupported, "{e}");
    assert!(e.details["reason"].is_string(), "{e:?}");
    let e = set(
        &mut s,
        json!({"op": "set", "id": "t1", "text": "A\u{F0000}B"}),
    )
    .unwrap_err();
    assert_eq!(e.code, Code::GlyphMissing, "{e}");
    assert_eq!(e.details["chars"], json!(["\u{F0000}"]));
    // A font replaced behind its hash: refused by the next write and by
    // the rebuild, until doctor re-records it.
    let otf = std::fs::read(OTF).unwrap();
    put(&dir, &mut s, "fonts/inter.otf", &otf);
    set(
        &mut s,
        json!({"op": "set", "id": "t1", "font": "fonts/inter.otf"}),
    )
    .unwrap();
    put(
        &dir,
        &mut s,
        "fonts/inter.otf",
        ryu_draw::font::outline::Bundled::InterRegular.bytes(),
    );
    let e = set(&mut s, json!({"op": "set", "id": "t1", "height": "6 mm"})).unwrap_err();
    assert_eq!(e.code, Code::FontMismatch, "{e}");
    assert_eq!(
        e.details["recorded"],
        blake3::hash(&otf).to_hex().to_string()
    );
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, sketch) = r.features.iter().find(|(i, _)| i.as_str() == "s").unwrap();
    assert_eq!(sketch.as_ref().unwrap_err().code, Code::FontMismatch);
    let d = must(&mut s, "doctor", json!({}));
    let id = d["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "font_file_changed")
        .and_then(|i| i["repairs"][0]["id"].as_str())
        .expect("a rehash")
        .to_owned();
    must(&mut s, "doctor.repair", json!({"repairs": [id]}));
    set(&mut s, json!({"op": "set", "id": "t1", "height": "6 mm"})).unwrap();
}
