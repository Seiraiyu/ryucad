//! Forms in drawings (ryucad 42.C): callouts, the lint, flat views.

mod common;

use common::{call, must, project};
use ryucad::session::Session;
use serde_json::{Value, json};

fn add(s: &mut Session, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

fn plate_with_points(s: &mut Session, pts: &[[f64; 2]]) {
    add(s, json!({"type": "sketch", "id": "s", "plane": "xy"}));
    let mut ops = Vec::new();
    for (i, at) in [[0.0, 0.0], [100.0, 0.0], [100.0, 60.0], [0.0, 60.0]]
        .iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "id": format!("q{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("q{}", i + 1)}));
    }
    for i in 1..=4 {
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line",
                        "start": format!("q{i}"), "end": format!("q{}", i % 4 + 1)}));
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": ops}),
    );
    add(
        s,
        json!({"type": "base_flange", "id": "plate", "sketch": "s", "thickness": "2 mm",
               "radius": "1 mm", "allowance": {"k_factor": "0.44"}}),
    );
    add(
        s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 2]}}),
    );
    let mut ops = Vec::new();
    for (i, at) in pts.iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
}

/// The plate with dimples `d` at three points of sketch `t` and a louvre
/// `l`, and drawing `d` with a top view `v1` at 1:1.
fn formed() -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    plate_with_points(
        &mut s,
        &[[20.0, 15.0], [20.0, 30.0], [20.0, 45.0], [65.0, 30.0]],
    );
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1", "p2", "p3"],
               "shape": "dimple", "diameter": "8 mm", "depth": "2.5 mm", "direction": "down"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "l", "sketch": "t", "points": ["p4"], "shape": "louvre",
               "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "left"}),
    );
    must(
        &mut s,
        "drawing.create",
        json!({"part": "p", "drawing": "d", "name": "Plate"}),
    );
    must(
        &mut s,
        "drawing.edit",
        json!({"part": "p", "drawing": "d", "ops": [
            {"op": "set", "id": "s1", "fields": {"scale": "1:1"}},
            {"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "top"}}]}),
    );
    (dir, s)
}

/// The faces of form `r` (`p/<feature>/<point>`) as an annotation names
/// them: `plate/<name>`.
fn faces_of(s: &mut Session, r: &str) -> Vec<String> {
    let v = must(s, "forms.list", json!({"part": "p"}));
    let row = v["forms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["ref"] == r)
        .unwrap()
        .clone();
    row["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().split_once('/').unwrap().1.to_owned())
        .collect()
}

/// A form callout `key` on the first face of form `r` that view `v1`
/// draws.
fn call_out(s: &mut Session, key: &str, r: &str) -> Value {
    for f in faces_of(s, r) {
        if let Ok(v) = callout(s, key, &f) {
            return v;
        }
    }
    panic!("view v1 draws no face of {r}");
}

/// The built annotation `key` of drawing `d`.
fn ann(s: &mut Session, key: &str) -> Value {
    let g = must(s, "drawing.get", json!({"part": "p", "drawing": "d"}));
    g["sheets"][0]["annotations"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["annotation"] == key)
        .cloned()
        .unwrap_or_else(|| panic!("no {key} in {g}"))
}

fn callout(s: &mut Session, key: &str, of: &str) -> ryucad::error::Result<Value> {
    call(
        s,
        "drawing.edit",
        json!({"part": "p", "drawing": "d", "ops": [{"op": "add", "kind": "annotation", "id": key,
                "value": {"type": "form_callout", "view": "v1", "of": of}}]}),
    )
}

#[test]
fn a_form_callout_counts_its_features_places() {
    let (_d, mut s) = formed();
    call_out(&mut s, "d1", "p/d/p1");
    let a = ann(&mut s, "d1");
    assert_eq!(a["value"]["count"], 3, "{a}");
    assert_eq!(a["value"]["shape"], "dimple", "{a}");
    let text = a["value"]["text"].as_str().unwrap();
    assert!(
        text.starts_with('3') && text.contains("DIMPLE") && text.ends_with("DOWN"),
        "{text}"
    );
}

#[test]
fn a_flat_view_draws_forms_outlines_lances_and_notes() {
    let (_d, mut s) = formed();
    must(
        &mut s,
        "drawing.edit",
        json!({"part": "p", "drawing": "d", "ops": [
            {"op": "add", "kind": "view", "id": "v2", "value": {"type": "flat", "sheet": "s1"}}]}),
    );
    let g = must(
        &mut s,
        "drawing.get",
        json!({"part": "p", "drawing": "d", "items": true}),
    );
    let texts: Vec<&str> = g["sheets"][0]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["text"].as_str())
        .collect();
    assert!(
        texts.iter().any(|t| t.starts_with("LOUVRE 20×6×3")),
        "{texts:?}"
    );
    assert_eq!(
        texts.iter().filter(|t| t.starts_with("DIMPLE")).count(),
        3,
        "{texts:?}"
    );
}

fn codes(get: &Value, code: &str) -> usize {
    get["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == code)
        .count()
}

#[test]
fn a_part_whose_forms_no_callout_names_is_linted_once() {
    let (_d, mut s) = formed();
    let g = must(&mut s, "drawing.get", json!({"part": "p", "drawing": "d"}));
    assert_eq!(codes(&g, "dwg_form_uncalled"), 1, "{}", g["findings"]);
    let fix = g["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "dwg_form_uncalled")
        .unwrap()["fixes"][0]
        .clone();
    must(
        &mut s,
        "drawing.edit",
        json!({"part": "p", "drawing": "d", "ops": fix}),
    );
    let g = must(&mut s, "drawing.get", json!({"part": "p", "drawing": "d"}));
    assert_eq!(codes(&g, "dwg_form_uncalled"), 0, "{}", g["findings"]);
}

#[test]
fn a_callout_on_a_face_no_form_made_is_refused() {
    let (_d, mut s) = formed();
    // The plate's sides: the base flange's faces, no form's. Whichever the
    // top view draws is refused as no form's face.
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    let mut reasons = Vec::new();
    for side in v["flanges"][0]["sides"].as_array().unwrap() {
        for f in side.as_array().unwrap() {
            let of = f.as_str().unwrap().split_once('/').unwrap().1.to_owned();
            let e = callout(&mut s, "d1", &of).unwrap_err();
            reasons.push(e.details["reason"].clone());
        }
    }
    assert!(reasons.iter().any(|r| r == "not_a_form"), "{reasons:?}");
}

#[test]
fn a_louvres_callout_reads_its_sizes() {
    let (_d, mut s) = formed();
    call_out(&mut s, "d1", "p/l/p4");
    let a = ann(&mut s, "d1");
    assert_eq!(a["value"]["count"], 1, "{a}");
    assert_eq!(a["value"]["shape"], "louvre", "{a}");
    let text = a["value"]["text"].as_str().unwrap();
    assert!(
        text.starts_with("LOUVRE 20") && text.ends_with("UP"),
        "{text}"
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "a bead: minutes in debug (#1541)")]
fn a_beads_callout_reads_its_sizes() {
    let (_d, mut s) = formed();
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "id": "g1", "type": "point", "at": [45.0, 50.0]},
            {"op": "add", "type": "fix", "a": "g1"},
            {"op": "add", "id": "g2", "type": "point", "at": [85.0, 50.0]},
            {"op": "add", "type": "fix", "a": "g2"},
            {"op": "add", "id": "s1", "type": "line", "start": "g1", "end": "g2"}]}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "s1",
               "shape": "bead", "width": "8 mm", "depth": "1.5 mm"}),
    );
    call_out(&mut s, "d1", "p/b/s1");
    let a = ann(&mut s, "d1");
    assert_eq!(a["value"]["shape"], "bead", "{a}");
    let text = a["value"]["text"].as_str().unwrap();
    assert!(text.starts_with("BEAD 8") && text.contains(" R "), "{text}");
}
