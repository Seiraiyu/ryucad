//! Forms through the protocol (ryucad 42.B): bridges and dimples on a
//! plate, patterned, in sheet.get, flat.get, DXF, render --flat and
//! forms.list; interference; edits and deletes.

mod common;

use common::{must, project};
use ryucad::session::Session;
use serde_json::{Value, json};

fn add(s: &mut Session, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

/// A 100 × 60 × 2 mm plate `plate`, and a sketch `t` on its top with
/// fixed points p1.. at `pts` (mm).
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

#[test]
fn a_dimple_and_a_bridge_build_and_the_plate_stays_sheet_metal() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0], [65.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm", "direction": "down"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["flanges"].as_array().unwrap().len(), 1, "{v}");
    let forms = v["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 2, "{v}");
    assert_eq!(forms[0]["ref"], "p/b/p2", "{v}");
    assert_eq!(forms[1]["ref"], "p/d/p1", "{v}");
}

#[test]
fn a_formed_plate_flanges_unfolds_and_flattens() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm"}),
    );
    let b = must(&mut s, "inspect", json!({"part": "p", "feature": "d"}))["bodies"][0].clone();
    let point = |name: &Value| {
        b["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| &v["name"] == name)
            .unwrap()["point"]
            .clone()
    };
    let near = |p: &Value, x: f64, z: f64| {
        (p[0].as_f64().unwrap() - x).abs() < 1e-9 && (p[2].as_f64().unwrap() - z).abs() < 1e-9
    };
    let rim = b["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            let (a, c) = (point(&e["start"]), point(&e["end"]));
            near(&a, 0.1, 0.002) && near(&c, 0.1, 0.002)
        })
        .map(|e| format!("p/plate/{}", e["name"].as_str().unwrap()))
        .unwrap();
    add(
        &mut s,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(
        (
            v["bends"].as_array().unwrap().len(),
            v["forms"].as_array().unwrap().len()
        ),
        (1, 1),
        "{v}"
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(f["loops"].as_array().unwrap().len(), 1, "{f}");
    add(
        &mut s,
        json!({"type": "unfold", "id": "u", "target": "plate"}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(f["loops"].as_array().unwrap().len(), 1, "{f}");
}

#[test]
fn a_bridge_patterned_is_a_form_an_instance() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[20.0, 10.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p1"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "row", "form": "linear", "features": ["b"],
               "direction": "y", "spacing": "10 mm", "count": 5}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    let refs: Vec<&str> = v["forms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["ref"].as_str().unwrap())
        .collect();
    assert_eq!(
        refs,
        [
            "p/b/p1",
            "p/row/b/p1/1",
            "p/row/b/p1/2",
            "p/row/b/p1/3",
            "p/row/b/p1/4"
        ],
        "{v}"
    );
    // A dimple can't seed a mirror pattern.
    let e = common::call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "pattern", "id": "m", "form": "mirror", "features": ["b"], "plane": "yz"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::InvalidParam, "{e:?}");
}

#[test]
fn a_flats_forms_are_notes_and_lances() {
    let (dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0], [65.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "12 mm", "depth": "2.5 mm", "hole_diameter": "3 mm", "direction": "down"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 2, "{f}");
    let bridge = forms
        .iter()
        .find(|x| x["shape"] == "lanced_bridge")
        .unwrap();
    assert_eq!(bridge["lances_mm"].as_array().unwrap().len(), 2);
    let dimple = forms.iter().find(|x| x["shape"] == "dimple").unwrap();
    // The flat's viewer looks at one side: the two forms stand opposite
    // ways from it.
    assert_ne!(bridge["direction"], dimple["direction"], "{f}");
    let words = |x: &Value| x["direction"].as_str().unwrap().to_uppercase();
    assert_eq!(bridge["note"], format!("BRIDGE 25×6×5 {}", words(bridge)));
    assert_eq!(
        dimple["note"],
        format!("DIMPLE ⌀12 ↧2.5 90° {} ⌀3 HOLE", words(dimple))
    );
    let c = dimple["centre_mm"].as_array().unwrap();
    assert!(c.len() == 2);
    // The plate's outline and the dimple's pierced hole; the rims aren't
    // holes.
    let loops = f["loops"].as_array().unwrap();
    assert_eq!(loops.len(), 2, "{f}");
    assert_eq!(loops[1]["form"], "p/d/p1");
    let out = dir.path().join("plate.dxf");
    let r = must(
        &mut s,
        "export",
        json!({"part": "p", "out": out, "format": "dxf"}),
    );
    assert_eq!(r["format"], "dxf", "{r}");
    let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(text.contains("LANCE") && text.contains("FORM_NOTES"));
}

#[test]
fn forms_list_gives_each_form_and_its_clearances() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0], [65.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    let rows = v["forms"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{v}");
    let d = rows.iter().find(|r| r["ref"] == "p/d/p1").unwrap();
    assert_eq!(d["shape"], "dimple");
    assert_eq!(d["feature"], "d");
    let c = &d["centre_mm"];
    assert!((c[0].as_f64().unwrap() - 25.0).abs() < 1e-6, "{d}");
    assert!((c[1].as_f64().unwrap() - 30.0).abs() < 1e-6, "{d}");
    // The rim: the mouth's 4 mm, the bend's trim at r + t = 3 mm, and a
    // thickness; the plate's nearest edge is 25 mm from the centre.
    let rim = 4.0 + 3.0 * ryukei::math::tan(core::f64::consts::PI / 8.0) + 2.0;
    let edge = d["clearances_mm"]["edge"].as_f64().unwrap();
    assert!((edge - (25.0 - rim)).abs() < 0.05, "{edge} {d}");
    assert!(d["clearances_mm"]["bend"].is_null(), "{d}");
    assert!(d["clearances_mm"]["hole"].is_null(), "{d}");
    assert!(d["clearances_mm"]["form"].as_f64().unwrap() > 0.0, "{d}");
    assert!(v["chord_mm"].as_f64().is_some());
    let csv = must(&mut s, "forms.list", json!({"part": "p", "csv": true}));
    let text = csv["csv"].as_str().unwrap();
    assert!(text.starts_with("ref,shape,"), "{text}");
    assert_eq!(text.lines().count(), 3, "{text}");
}

/// #1508 acceptance 1: on a 2 mm plate, a lanced bridge 25 × 6 × 5 mm at
/// a sketch point, patterned to 10, builds; sheet.get still reads one
/// sheet-metal solid; flat.get lists 20 lance lines and 10 form notes.
#[test]
fn acceptance_1_ten_bridges_and_twenty_lances() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[20.0, 8.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p1"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "row", "form": "linear", "features": ["b"],
               "direction": "x", "spacing": "45 mm", "count": 2,
               "direction2": "y", "spacing2": "11 mm", "count2": 5}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["flanges"].as_array().unwrap().len(), 1, "{v}");
    assert_eq!(v["forms"].as_array().unwrap().len(), 10, "{v}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 10, "{f}");
    let lances: usize = forms
        .iter()
        .map(|x| x["lances_mm"].as_array().unwrap().len())
        .sum();
    assert_eq!(lances, 20);
    assert!(forms.iter().all(|x| x["note"] == "BRIDGE 25×6×5 UP"), "{f}");
    // A two-way instance's reference holds a comma: CSV quotes it.
    let csv = must(&mut s, "forms.list", json!({"part": "p", "csv": true}));
    let text = csv["csv"].as_str().unwrap();
    assert!(text.contains("\"p/row/b/p1/1,4\","), "{text}");
}

/// #1508 acceptance 3: a lanced bridge pressed 5 mm down clashes with a
/// part 3 mm under the sheet; with no bridge, nothing does. `check
/// --interference` says so too.
#[test]
fn acceptance_3_a_bridge_pressed_down_clashes_with_what_is_under_it() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[50.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p1"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"},
               "direction": "down"}),
    );
    // A block 3 mm under the sheet's bottom face (z = 0): its top at z = -3 mm.
    must(&mut s, "part.create", json!({"part": "blk"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "blk", "type": "box", "id": "k", "params": {"x": 40, "y": 20, "z": 5}}),
    );
    must(
        &mut s,
        "part.create",
        json!({"part": "asm", "kind": "assembly"}),
    );
    for (id, of, origin) in [
        ("i1", "p", [0.0, 0.0, 0.0]),
        ("i2", "blk", [30.0, 20.0, -8.0]),
    ] {
        must(
            &mut s,
            "feature.add",
            json!({"part": "asm", "type": "instance", "id": id, "of": of,
                   "placement": {"origin": origin, "z": [0, 0, 1], "x": [1, 0, 0]}}),
        );
    }
    let v = must(&mut s, "interference", json!({"part": "asm"}));
    assert_eq!(v["interferences"].as_array().unwrap().len(), 1, "{v}");
    let c = must(
        &mut s,
        "check",
        json!({"part": "asm", "interference": true}),
    );
    let found = c.to_string().contains("instances_interfere");
    assert!(found, "{c}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "b"}));
    let v = must(&mut s, "interference", json!({"part": "asm"}));
    assert!(v["interferences"].as_array().unwrap().is_empty(), "{v}");
}

/// The shown solid's face names and its highest point in z (mm): what
/// `inspect` gives with no feature, the part's result.
fn shown(s: &mut Session) -> (Vec<String>, f64) {
    let b = must(s, "inspect", json!({"part": "p"}))["bodies"][0].clone();
    let mut names: Vec<String> = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["name"].as_str().unwrap().to_owned())
        .collect();
    names.sort();
    let top = b["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v["point"][2].as_f64().unwrap() * 1e3)
        .fold(f64::NEG_INFINITY, f64::max);
    (names, top)
}

/// #1508 acceptance 4: editing a form's sizes or its sketch rebuilds it
/// (the built dimple's floor at the new depth, its centre at the moved
/// point); deleting it gives back the plate as it was, face for face.
#[test]
fn acceptance_4_edits_rebuild_and_a_delete_restores_the_plate() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[30.0, 30.0]]);
    let (plain, plain_top) = shown(&mut s);
    assert!((plain_top - 2.0).abs() < 1e-9, "{plain_top}");
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "12 mm", "depth": "2.5 mm"}),
    );
    // Pressed up 2.5 mm from the top (z = 2 mm): its floor's mould line,
    // the highest point, at 4.5 mm.
    let (formed, top) = shown(&mut s);
    assert_ne!(formed, plain);
    assert!((top - 4.5).abs() < 1e-9, "{top}");
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "d", "depth": "3 mm"}),
    );
    let (_, top) = shown(&mut s);
    assert!((top - 5.0).abs() < 1e-9, "{top}");
    // The sketch's point moves: the form follows.
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [{"op": "move", "id": "p1", "at": [60, 30]}]}),
    );
    let three = must(&mut s, "forms.list", json!({"part": "p"}));
    let x = three["forms"][0]["centre_mm"][0].as_f64().unwrap();
    assert!((x - 60.0).abs() < 1e-6, "{three}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "d"}));
    let (after, top) = shown(&mut s);
    assert_eq!(after, plain);
    assert!((top - 2.0).abs() < 1e-9, "{top}");
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert!(v.get("forms").is_none(), "{v}");
}

/// Moving a point of a base flange's sketch rebuilds it: the sketch edit
/// once reached an `unreachable!` for base flanges (and forms).
#[test]
fn a_base_flanges_sketch_edits() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[30.0, 30.0]]);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [{"op": "move", "id": "q3", "at": [110, 60]}]}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["flanges"].as_array().unwrap().len(), 1, "{v}");
}

/// A mirror's copy of a formed plate holds the forms too, each under the
/// mirror: its sheet report, flat and forms list read them.
#[test]
fn a_mirror_copy_keeps_its_forms() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0], [65.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
               "length": "25 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    add(
        &mut s,
        json!({"type": "mirror", "id": "m", "solid": "plate", "plane": "yz", "operation": "new"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "m"}));
    let refs: Vec<&str> = v["forms"]
        .as_array()
        .unwrap_or_else(|| panic!("{v}"))
        .iter()
        .map(|f| f["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["p/m/b/p2", "p/m/d/p1"], "{v}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "m"}));
    let forms = f["forms"].as_array().unwrap_or_else(|| panic!("{f}"));
    assert_eq!(forms.len(), 2, "{f}");
    // The rims are no holes: the copy's outline alone.
    assert_eq!(f["loops"].as_array().unwrap().len(), 1, "{f}");
    let l = must(&mut s, "forms.list", json!({"part": "p", "solid": "m"}));
    let d = l["forms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["ref"] == "p/m/d/p1")
        .unwrap_or_else(|| panic!("{l}"));
    // Mirrored in yz: the dimple's centre at x = -25 mm.
    let x = d["centre_mm"][0].as_f64().unwrap();
    assert!((x + 25.0).abs() < 1e-6, "{d}");
    // The source keeps its own.
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 2, "{v}");
}

/// An extruded hole whose collar is taller than its plate can give
/// (its pilot closes up) is refused before pressing, as its height.
#[test]
fn an_extruded_hole_whose_pilot_closes_is_refused_as_its_height() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[50.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "h", "sketch": "t", "points": ["p1"],
               "shape": "extruded_hole", "diameter": "8 mm", "height": "12 mm"}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "h").unwrap();
    let e = out.as_ref().unwrap_err();
    assert_eq!(json!(e.code), "sheet_metal_failed", "{e:?}");
    assert_eq!(e.details["reason"], "bad_form_size", "{e:?}");
    assert_eq!(e.details["what"], "height", "{e:?}");
}

#[test]
fn a_louvres_and_an_extruded_holes_marks_and_the_pilot_cut() {
    let (dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0], [65.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "l", "sketch": "t", "points": ["p1"], "shape": "louvre",
               "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "left"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "h", "sketch": "t", "points": ["p2"], "shape": "extruded_hole",
               "diameter": "8 mm", "height": "4 mm"}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 2, "{f}");
    let words = |x: &Value| x["direction"].as_str().unwrap().to_uppercase();
    let l = forms.iter().find(|x| x["shape"] == "louvre").unwrap();
    assert_eq!(l["lances_mm"].as_array().unwrap().len(), 1, "{l}");
    assert_eq!(l["note"], format!("LOUVRE 20×6×3 {}", words(l)));
    let h = forms
        .iter()
        .find(|x| x["shape"] == "extruded_hole")
        .unwrap();
    assert_eq!(h["note"], format!("EXTRUDED HOLE ⌀8×4 {}", words(h)));
    // The outline and the collar's pilot: up, 4 + 2 + 1 mm to the bend's
    // root, less the bend (K 0.44) and the collar past it (4 − 1 mm).
    let loops = f["loops"].as_array().unwrap();
    assert_eq!(loops.len(), 2, "{f}");
    assert_eq!(loops[1]["form"], "p/h/p2");
    let ba = core::f64::consts::FRAC_PI_2 * (1.0 + 0.44 * 2.0);
    let pilot = 7.0 - ba - 3.0;
    // Its polyline's points lie on the pilot's circle about the centre.
    let c = &h["centre_mm"];
    let (cx, cy) = (c[0].as_f64().unwrap(), c[1].as_f64().unwrap());
    for q in loops[1]["polyline_mm"].as_array().unwrap() {
        let (x, y) = (q[0].as_f64().unwrap(), q[1].as_f64().unwrap());
        let r = ryukei::math::hypot(x - cx, y - cy);
        assert!((r - pilot).abs() < 1e-6, "{r} {pilot}");
    }
    let out = dir.path().join("plate.dxf");
    must(
        &mut s,
        "export",
        json!({"part": "p", "out": out, "format": "dxf"}),
    );
    let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(
        text.contains("LOUVRE 20×6×3") && text.contains("EXTRUDED HOLE"),
        "DXF notes"
    );
}

/// A louvre, a one-sided bridge and an extruded hole down: sheet.get
/// lists them; forms.list centres each on its point; a louvre patterned
/// three times is three forms.
#[test]
fn louvres_bridges_and_collars_list_and_pattern() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 15.0], [70.0, 15.0], [70.0, 45.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "l", "sketch": "t", "points": ["p1"], "shape": "louvre",
               "length": "20 mm", "width": "6 mm", "height": "3 mm", "open_side": "right",
               "direction": "down"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"], "shape": "lanced_bridge",
               "length": "20 mm", "width": "6 mm", "height": "4 mm", "ramp": {"angle": "45 deg"},
               "open_side": "left"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "h", "sketch": "t", "points": ["p3"], "shape": "extruded_hole",
               "diameter": "8 mm", "height": "4 mm", "direction": "down"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 3, "{v}");
    let list = must(&mut s, "forms.list", json!({"part": "p"}));
    for (r, at) in [
        ("p/l/p1", [25.0, 15.0]),
        ("p/b/p2", [70.0, 15.0]),
        ("p/h/p3", [70.0, 45.0]),
    ] {
        let row = list["forms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["ref"] == r)
            .unwrap_or_else(|| panic!("no {r} in {list}"));
        let c = &row["centre_mm"];
        assert!((c[0].as_f64().unwrap() - at[0]).abs() < 1e-6, "{row}");
        assert!((c[1].as_f64().unwrap() - at[1]).abs() < 1e-6, "{row}");
    }
    add(
        &mut s,
        json!({"type": "pattern", "id": "row", "form": "linear", "features": ["l"],
               "direction": "y", "spacing": "15 mm", "count": 3}),
    );
    let list = must(&mut s, "forms.list", json!({"part": "p"}));
    assert_eq!(list["forms"].as_array().unwrap().len(), 5, "{list}");
}

/// Sketch `t`'s chains (mm): a path `l1` (20, 15)-(50, 15), `a1` about
/// (50, 35) to (70, 35), `l2` to (70, 50); and a loop `r1`…`r8`, a
/// 26 × 16 rectangle about (25, 40) with 6 mm corners, counterclockwise.
fn chains(s: &mut Session) {
    let mut ops = Vec::new();
    // An arc's end isn't fixed: the arc holds it on its circle already.
    let pt = |ops: &mut Vec<Value>, id: &str, at: [f64; 2]| {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
        if !["e4", "k1", "k3", "k5", "k7"].contains(&id) {
            ops.push(json!({"op": "add", "type": "fix", "a": id}));
        }
    };
    for (id, at) in [
        ("e1", [20.0, 15.0]),
        ("e2", [50.0, 15.0]),
        ("e3", [50.0, 35.0]),
        ("e4", [70.0, 35.0]),
        ("e5", [70.0, 50.0]),
    ] {
        pt(&mut ops, id, at);
    }
    ops.push(json!({"op": "add", "id": "l1", "type": "line", "start": "e1", "end": "e2"}));
    ops.push(
        json!({"op": "add", "id": "a1", "type": "arc", "center": "e3", "start": "e2", "end": "e4"}),
    );
    ops.push(json!({"op": "add", "id": "l2", "type": "line", "start": "e4", "end": "e5"}));
    let (cx, cy, hw, hh, rc) = (25.0, 40.0, 13.0, 8.0, 6.0);
    let (x0, x1, y0, y1) = (cx - hw, cx + hw, cy - hh, cy + hh);
    let corners = [
        ("k1", [x0 + rc, y0]),
        ("k2", [x1 - rc, y0]),
        ("k3", [x1, y0 + rc]),
        ("k4", [x1, y1 - rc]),
        ("k5", [x1 - rc, y1]),
        ("k6", [x0 + rc, y1]),
        ("k7", [x0, y1 - rc]),
        ("k8", [x0, y0 + rc]),
        ("m1", [x1 - rc, y0 + rc]),
        ("m2", [x1 - rc, y1 - rc]),
        ("m3", [x0 + rc, y1 - rc]),
        ("m4", [x0 + rc, y0 + rc]),
    ];
    for (id, at) in corners {
        pt(&mut ops, id, at);
    }
    for (id, a, b) in [
        ("r1", "k1", "k2"),
        ("r3", "k3", "k4"),
        ("r5", "k5", "k6"),
        ("r7", "k7", "k8"),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "line", "start": a, "end": b}));
    }
    for (id, c, a, b) in [
        ("r2", "m1", "k2", "k3"),
        ("r4", "m2", "k4", "k5"),
        ("r6", "m3", "k6", "k7"),
        ("r8", "m4", "k8", "k1"),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "arc", "center": c, "start": a, "end": b}));
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
}

#[test]
fn a_bead_an_offset_and_a_flanged_cutout_build_and_list() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l1,a1,l2",
               "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["r1"],
               "shape": "offset", "height": "3 mm", "ramp": {"angle": "45 deg"}}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 2, "{v}");
}

/// An offset round a sketch's circle (one segment, a whole turn) builds,
/// up and down: its ramp's loops stay whole circles.
#[test]
fn an_offset_round_a_circle_builds() {
    for dir in ["up", "down"] {
        let (_dir, mut s) = project();
        plate_with_points(&mut s, &[]);
        must(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "t", "ops": [
                {"op": "add", "id": "g1", "type": "point", "at": [30.0, 30.0]},
                {"op": "add", "type": "fix", "a": "g1"},
                {"op": "add", "id": "o1", "type": "circle", "center": "g1", "r": "9 mm"}]}),
        );
        add(
            &mut s,
            json!({"type": "form", "id": "o", "sketch": "t", "loops": ["o1"], "shape": "offset",
                   "height": "3 mm", "ramp": {"angle": "45 deg"}, "direction": dir}),
        );
        let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
        let r = s.rebuilt(&part).unwrap();
        assert_eq!(r.failed(), 0, "{dir}: {:?}", r.features);
    }
}

/// A bead whose path names what isn't a line or arc of its sketch (an
/// entity it doesn't hold, or a point) is refused, never a panic.
#[test]
fn a_beads_path_of_no_curve_is_refused() {
    for path in ["zz", "e1", "l1,zz"] {
        let (_dir, mut s) = project();
        plate_with_points(&mut s, &[]);
        chains(&mut s);
        add(
            &mut s,
            json!({"type": "form", "id": "b", "sketch": "t", "path": path,
                   "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
        );
        let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
        let r = s.rebuilt(&part).unwrap();
        let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "b").unwrap();
        let e = out.as_ref().unwrap_err();
        assert_eq!(e.code, ryucad::error::Code::ProfileInvalid, "{path}: {e:?}");
        assert_eq!(e.details["pointer"], "/path", "{path}: {e:?}");
        assert_eq!(e.details["feature"], "b", "{path}: {e:?}");
    }
}

/// An offset whose loop names an entity on no closed loop of its sketch
/// (an open line, or one it doesn't hold) is refused at `/loops`.
#[test]
fn an_offsets_loop_of_no_closed_loop_is_refused() {
    for lp in ["l1", "zz"] {
        let (_dir, mut s) = project();
        plate_with_points(&mut s, &[]);
        chains(&mut s);
        add(
            &mut s,
            json!({"type": "form", "id": "o", "sketch": "t", "loops": [lp], "shape": "offset",
                   "height": "3 mm", "ramp": {"angle": "45 deg"}}),
        );
        let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
        let r = s.rebuilt(&part).unwrap();
        let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "o").unwrap();
        let e = out.as_ref().unwrap_err();
        assert_eq!(e.code, ryucad::error::Code::ProfileInvalid, "{lp}: {e:?}");
        assert_eq!(e.details["pointer"], "/loops", "{lp}: {e:?}");
        assert_eq!(e.details["feature"], "o", "{lp}: {e:?}");
    }
}

/// A bead whose path turns a sharp corner is refused with a hint to round
/// it.
#[test]
fn a_bead_round_a_sharp_corner_is_refused_with_a_hint() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    chains(&mut s);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "id": "e6", "type": "point", "at": [65.0, 5.0]},
            {"op": "add", "type": "fix", "a": "e6"},
            {"op": "add", "id": "l3", "type": "line", "start": "e2", "end": "e6"}]}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l1,l3",
               "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "b").unwrap();
    let e = out.as_ref().unwrap_err();
    assert_eq!(e.details["reason"], "path_not_g1", "{e:?}");
    assert!(e.details["hint"].as_str().unwrap().contains("arc"), "{e:?}");
}

/// A straight bead and a flanged cut-out, each patterned three times
/// 19 mm apart in y, are three forms each.
#[test]
fn beads_and_offsets_pattern() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "id": "g1", "type": "point", "at": [55.0, 11.0]},
            {"op": "add", "type": "fix", "a": "g1"},
            {"op": "add", "id": "g2", "type": "point", "at": [90.0, 11.0]},
            {"op": "add", "type": "fix", "a": "g2"},
            {"op": "add", "id": "s1", "type": "line", "start": "g1", "end": "g2"},
            {"op": "add", "id": "g3", "type": "point", "at": [20.0, 11.0]},
            {"op": "add", "type": "fix", "a": "g3"},
            {"op": "add", "id": "o1", "type": "circle", "center": "g3", "r": "4 mm"}]}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "s1",
               "shape": "bead", "width": "8 mm", "depth": "1.5 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["o1"],
               "shape": "flanged_cutout", "height": "3 mm"}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "row", "form": "linear", "features": ["b", "o"],
               "direction": "y", "spacing": "19 mm", "count": 3}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    for (id, o) in &r.features {
        if let Err(e) = o {
            panic!("{id}: {e:?}");
        }
    }
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 6, "{v}");
}

/// A bead's and an offset's marks: their notes, the bead's path in the
/// flat, as long as the sketch's (30 + 10π + 15 mm).
#[test]
fn a_beads_and_an_offsets_marks() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l1,a1,l2",
               "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["r1"],
               "shape": "offset", "height": "3 mm", "ramp": {"angle": "45 deg"}}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 2, "{f}");
    let words = |x: &Value| x["direction"].as_str().unwrap().to_uppercase();
    let b = forms.iter().find(|x| x["shape"] == "bead").unwrap();
    assert_eq!(b["note"], format!("BEAD 6×2 R {}", words(b)));
    let path = b["path_mm"].as_array().unwrap();
    let len: f64 = path
        .windows(2)
        .map(|w| {
            let (p, q) = (&w[0], &w[1]);
            ryukei::math::hypot(
                q[0].as_f64().unwrap() - p[0].as_f64().unwrap(),
                q[1].as_f64().unwrap() - p[1].as_f64().unwrap(),
            )
        })
        .sum();
    let want = 30.0 + 10.0 * core::f64::consts::PI + 15.0;
    assert!((len - want).abs() < 0.05, "{len} {want}");
    let o = forms.iter().find(|x| x["shape"] == "offset").unwrap();
    assert_eq!(o["note"], format!("OFFSET 3 {}", words(o)));
    assert!(o["outline_mm"].as_array().unwrap().len() > 8, "{o}");
}

/// #1508 acceptance 2: on a 400 × 100 × 2 mm plate, a bead 300 mm long (a
/// 200 mm line, a 30 mm-radius half turn, a 100 - 30π mm line) builds;
/// flat.get lists it as one form whose note is the bead's and whose path
/// is 300 mm long; the DXF holds its note once; a flanged cut-out beside
/// it lists its pilot as a loop.
#[test]
fn acceptance_2_a_300_mm_bead_is_one_note_with_its_path() {
    let (dir, mut s) = project();
    add(&mut s, json!({"type": "sketch", "id": "s", "plane": "xy"}));
    let mut ops = Vec::new();
    for (i, at) in [[0.0, 0.0], [400.0, 0.0], [400.0, 100.0], [0.0, 100.0]]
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
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": ops}),
    );
    add(
        &mut s,
        json!({"type": "base_flange", "id": "plate", "sketch": "s", "thickness": "2 mm",
               "radius": "1 mm", "allowance": {"k_factor": "0.44"}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 2]}}),
    );
    let last = 100.0 - 30.0 * core::f64::consts::PI;
    let mut ops = Vec::new();
    for (id, at, fixed) in [
        ("e1", [50.0, 20.0], true),
        ("e2", [250.0, 20.0], true),
        ("e3", [250.0, 50.0], true),
        ("e4", [250.0, 80.0], false),
        ("e5", [250.0 - last, 80.0], true),
        ("e6", [350.0, 50.0], true),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
        if fixed {
            ops.push(json!({"op": "add", "type": "fix", "a": id}));
        }
    }
    ops.push(json!({"op": "add", "id": "b1", "type": "line", "start": "e1", "end": "e2"}));
    ops.push(
        json!({"op": "add", "id": "b2", "type": "arc", "center": "e3", "start": "e2", "end": "e4"}),
    );
    ops.push(json!({"op": "add", "id": "b3", "type": "line", "start": "e4", "end": "e5"}));
    ops.push(json!({"op": "add", "id": "o1", "type": "circle", "center": "e6", "r": "8 mm"}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "bead", "sketch": "t", "path": "b1,b2,b3",
               "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "cut", "sketch": "t", "loops": ["o1"],
               "shape": "flanged_cutout", "height": "3 mm"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["flanges"].as_array().unwrap().len(), 1, "{v}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 2, "{f}");
    let b = forms.iter().find(|x| x["shape"] == "bead").unwrap();
    assert!(b["note"].as_str().unwrap().starts_with("BEAD 6×2 R"), "{b}");
    let path = b["path_mm"].as_array().unwrap();
    let len: f64 = path
        .windows(2)
        .map(|w| {
            ryukei::math::hypot(
                w[1][0].as_f64().unwrap() - w[0][0].as_f64().unwrap(),
                w[1][1].as_f64().unwrap() - w[0][1].as_f64().unwrap(),
            )
        })
        .sum();
    assert!((len - 300.0).abs() < 0.1, "{len}");
    let loops = f["loops"].as_array().unwrap();
    assert!(loops.iter().any(|l| l["form"] == "p/cut/o1"), "{f}");
    let list = must(&mut s, "forms.list", json!({"part": "p"}));
    assert_eq!(list["forms"].as_array().unwrap().len(), 2, "{list}");
    let out = dir.path().join("plate.dxf");
    must(
        &mut s,
        "export",
        json!({"part": "p", "out": out, "format": "dxf"}),
    );
    let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert_eq!(text.matches("BEAD 6").count(), 1, "one bead note");
}

/// forms.list centres an offset on its region and a bead on its path's
/// middle (by length), round its turn too.
#[test]
fn forms_list_centres_path_and_region_forms() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l1,a1,l2",
               "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["r1"],
               "shape": "offset", "height": "3 mm", "ramp": {"angle": "45 deg"}}),
    );
    let list = must(&mut s, "forms.list", json!({"part": "p"}));
    // The path's middle: 30 + 10π + 15 mm long, its half 8.2 mm into the
    // arc about (50, 35) from (50, 15).
    let into = (0.5 * (30.0 + 10.0 * core::f64::consts::PI + 15.0) - 30.0) / 20.0;
    let (sn, cs) = ryukei::math::sin_cos(into);
    let middle = [50.0 + 20.0 * sn, 35.0 - 20.0 * cs];
    for (r, at) in [("p/o/r1", [25.0, 40.0]), ("p/b/l1", middle)] {
        let row = list["forms"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["ref"] == r)
            .unwrap_or_else(|| panic!("no {r} in {list}"));
        let c = &row["centre_mm"];
        assert!((c[0].as_f64().unwrap() - at[0]).abs() < 1e-6, "{row}");
        assert!((c[1].as_f64().unwrap() - at[1]).abs() < 1e-6, "{row}");
    }
}

/// Sketch `t`'s edge chains (mm) on the 100 × 60 plate: a path `l1` from
/// (0, 30) on the x = 0 edge to (30, 30); a line `l9` across from (0, 45)
/// to (100, 45); and a strip `s1`…`s6` along the y = 0 edge, `s1` from
/// (40, 0) to (80, 0) on the edge, up to 8 mm corners at y = 25 (the
/// raised plate's corners inside a 2 mm sheet's 5 mm lead keep 3 mm).
fn edge_chains(s: &mut Session) {
    let mut ops = Vec::new();
    let pt = |ops: &mut Vec<Value>, id: &str, at: [f64; 2], fix: bool| {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
        if fix {
            ops.push(json!({"op": "add", "type": "fix", "a": id}));
        }
    };
    for (id, at) in [
        ("e1", [0.0, 30.0]),
        ("e2", [30.0, 30.0]),
        ("e8", [0.0, 45.0]),
        ("e9", [100.0, 45.0]),
    ] {
        pt(&mut ops, id, at, true);
    }
    ops.push(json!({"op": "add", "id": "l1", "type": "line", "start": "e1", "end": "e2"}));
    ops.push(json!({"op": "add", "id": "l9", "type": "line", "start": "e8", "end": "e9"}));
    for (id, at, fix) in [
        ("g1", [40.0, 0.0], true),
        ("g2", [80.0, 0.0], true),
        ("g3", [80.0, 17.0], true),
        ("g4", [72.0, 25.0], false),
        ("g5", [48.0, 25.0], true),
        ("g6", [40.0, 17.0], false),
        ("k1", [72.0, 17.0], true),
        ("k2", [48.0, 17.0], true),
    ] {
        pt(&mut ops, id, at, fix);
    }
    for (id, a, b) in [
        ("s1", "g1", "g2"),
        ("s2", "g2", "g3"),
        ("s4", "g4", "g5"),
        ("s6", "g6", "g1"),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "line", "start": a, "end": b}));
    }
    for (id, c, a, b) in [("s3", "k1", "g3", "g4"), ("s5", "k2", "g5", "g6")] {
        ops.push(json!({"op": "add", "id": id, "type": "arc", "center": c, "start": a, "end": b}));
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
}

#[test]
fn an_open_along_entity_off_the_loops_is_refused_at_its_pointer() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1", "l9"]}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "o").unwrap();
    let e = out.as_ref().unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::InvalidParam, "{e:?}");
    assert_eq!(e.details["pointer"], "/open_along/1");
}

#[test]
fn a_strip_open_along_the_plates_edge_builds() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1"]}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
}

/// The plate as its last feature leaves it.
fn plate_built(s: &mut Session) -> ryucad::rebuild::Built {
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    let plate = ryucad::doc::id::Id::parse("plate", "feature").unwrap();
    r.features
        .iter()
        .rev()
        .find_map(|(_, b)| b.as_ref().ok()?.solid(&plate).cloned())
        .unwrap()
}

#[test]
fn an_open_face_is_its_forms_with_the_part_open_end() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1"]}),
    );
    let b = plate_built(&mut s);
    let sites = ryucad::form::site_refs(&b);
    assert_eq!(sites.len(), 1);
    let (key, site) = &sites[0];
    assert_eq!(key, "o/s1");
    assert_eq!(site.open.len(), 1, "{site:?}");
    assert_eq!(
        b.origins.get(&site.open[0].to_string()),
        Some(&json!({"feature": "o", "form_at": "s1", "part": "open_end"}))
    );
}

#[test]
fn a_strips_mark_is_open_on_the_edge_and_flat_get_names_its_open_along() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1"]}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(
        f["loops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["outer"] == true)
            .count(),
        1,
        "{f}"
    );
    let o = &f["forms"][0];
    assert_eq!(
        o["note"],
        format!(
            "OFFSET 3 {}",
            o["direction"].as_str().unwrap().to_uppercase()
        )
    );
    assert_eq!(o["open_along"], json!(["s1"]));
    let sides = o["open_sides"].as_array().unwrap();
    assert_eq!(sides.len(), 1, "{o}");
    // The open side lies on the blank's edge (y = 0 in the flat).
    let pts = o["outline_mm"].as_array().unwrap();
    let k = sides[0].as_u64().unwrap() as usize;
    for p in [&pts[k], &pts[(k + 1) % pts.len()]] {
        assert!(p[1].as_f64().unwrap().abs() < 1e-6, "{p}");
    }
    assert!(o.get("ends").is_none());
}

#[test]
fn forms_list_gives_open_and_leaves_the_open_edge_out_of_its_clearance() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1"]}),
    );
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    let row = &v["forms"][0];
    assert_eq!(row["open"], json!(["s1"]), "{row}");
    assert!(row.get("ends").is_none());
    // The strip is open through y = 0; its nearest other edge is x = 100,
    // 20 mm past its outline at x = 80 + 3 + 5 = 88 mm: 12 mm.
    let edge = row["clearances_mm"]["edge"].as_f64().unwrap();
    assert!((edge - 12.0).abs() < 0.05, "{edge}");
}

#[test]
fn a_closed_end_on_a_wall_is_refused_with_the_flag_that_opens_it() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l1", "shape": "bead",
               "width": "6 mm", "depth": "2 mm"}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "b").unwrap();
    let e = out.as_ref().unwrap_err();
    assert_eq!(e.details["reason"], "form_off_flange", "{e:?}");
    assert!(
        e.details["hint"]
            .as_str()
            .unwrap()
            .contains("--ends open,round"),
        "{e:?}"
    );
}

#[test]
fn a_strip_with_a_ramp_off_the_edge_is_refused_with_open_along() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "o").unwrap();
    let e = out.as_ref().unwrap_err();
    // Its square corners on the edge stop the ramp before the edge does.
    assert!(
        ["form_off_flange", "path_not_g1"].contains(&e.details["reason"].as_str().unwrap()),
        "{e:?}"
    );
    assert!(
        e.details["hint"]
            .as_str()
            .unwrap()
            .contains("--open-along s1"),
        "{e:?}"
    );
}

/// The plate's body hash, for a delete back to it.
fn plate_hash(s: &mut Session) -> String {
    plate_built(s).hash
}

fn outer_loops(f: &Value) -> usize {
    f["loops"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|l| l["outer"] == true)
        .count()
}

#[test]
fn issue_1538_a_bead_across_and_a_strip_along_the_edge_flatten_to_the_blank() {
    let (dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    let before = plate_hash(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l9", "shape": "bead",
               "width": "6 mm", "depth": "2 mm", "ends": ["open", "open"]}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["s1"], "shape": "offset",
               "height": "3 mm", "ramp": {"length": "3 mm"}, "open_along": ["s1"]}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 2);
    let b = forms.iter().find(|x| x["shape"] == "bead").unwrap();
    assert_eq!(b["ends"], json!(["open", "open"]));
    assert_eq!(b["open_sides"].as_array().unwrap().len(), 2);
    // The DXF carries the bead's note.
    let out = dir.path().join("plate.dxf");
    let r = must(
        &mut s,
        "export",
        json!({"part": "p", "out": out, "format": "dxf"}),
    );
    assert_eq!(r["format"], "dxf", "{r}");
    let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(text.contains("BEAD 6×2 R"), "{text}");
    // forms.list: both open.
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    let rows = v["forms"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["ends"] == json!(["open", "open"])));
    assert!(rows.iter().any(|r| r["open"] == json!(["s1"])));
    // A delete of both restores the plate, bit for bit.
    must(&mut s, "feature.delete", json!({"part": "p", "id": "o"}));
    must(&mut s, "feature.delete", json!({"part": "p", "id": "b"}));
    assert_eq!(plate_hash(&mut s), before);
}

#[test]
fn an_open_bead_patterned_along_the_edge_and_mirrored() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    // The across bead l9 (y = 45), open at both ends, patterned three
    // times 18 mm apart down y (each footprint 7.6 mm either side of its
    // path): each instance open on both walls, the walls' faces shared
    // by all three.
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l9", "shape": "bead",
               "width": "4 mm", "depth": "1.5 mm", "ends": "open"}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "pb", "form": "linear", "features": ["b"],
               "direction": "y", "spacing": "18 mm", "count": 3, "reverse": true}),
    );
    let sites = ryucad::form::site_refs(&plate_built(&mut s));
    assert_eq!(sites.len(), 3, "{sites:?}");
    assert!(sites.iter().all(|(_, f)| f.open.len() == 2), "{sites:?}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    assert_eq!(f["forms"].as_array().unwrap().len(), 3);
}

#[test]
fn a_bead_open_at_the_edge_and_round_inside_lists_and_marks() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "l1", "shape": "bead",
               "width": "6 mm", "depth": "2 mm", "ends": ["open", "round"]}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let b = &f["forms"][0];
    assert_eq!(b["ends"], json!(["open", "round"]));
    assert_eq!(
        b["note"],
        format!(
            "BEAD 6×2 R {}",
            b["direction"].as_str().unwrap().to_uppercase()
        )
    );
    // The mark's path runs to the edge.
    let path = b["path_mm"].as_array().unwrap();
    assert!(
        path.iter().any(|p| p[0].as_f64().unwrap().abs() < 1e-6),
        "{b}"
    );
    // A mirror copy (a new solid `m`, as `a_mirror_copy_keeps_its_forms`
    // makes) carries it, open on its own copy of the wall, and flattens
    // to its blank.
    add(
        &mut s,
        json!({"type": "mirror", "id": "m", "solid": "plate", "plane": "yz", "operation": "new"}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "m"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    assert_eq!(f["forms"][0]["ends"], json!(["open", "round"]), "{f}");
}

/// A fixed line `m1` from (30, 30) to (70, 30) mm in sketch `t`, inside
/// the plate (ryucad 45.B).
fn inner_path(s: &mut Session) {
    let mut ops = Vec::new();
    for (id, at) in [("k5", [30.0, 30.0]), ("k6", [70.0, 30.0])] {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": id}));
    }
    ops.push(json!({"op": "add", "id": "m1", "type": "line", "start": "k5", "end": "k6"}));
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
}

#[test]
fn a_square_and_ramp_ended_bead_lists_marks_and_flattens_square() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    inner_path(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "m1", "shape": "bead",
               "profile": "flat", "width": "10 mm", "depth": "3 mm",
               "ends": ["square", "ramp"], "ramp": {"angle": "45 deg"}}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let b = &f["forms"][0];
    assert_eq!(b["ends"], json!(["square", "ramp"]), "{b}");
    // Its outline is square across both ends: two corners at its far x,
    // two at its near.
    let fp = b["outline_mm"].as_array().unwrap();
    let xs: Vec<f64> = fp.iter().map(|p| p[0].as_f64().unwrap()).collect();
    let (lo, hi) = xs
        .iter()
        .fold((f64::MAX, f64::MIN), |(l, h), &x| (l.min(x), h.max(x)));
    assert_eq!(
        xs.iter().filter(|x| (*x - hi).abs() < 1e-6).count(),
        2,
        "{b}"
    );
    assert_eq!(
        xs.iter().filter(|x| (*x - lo).abs() < 1e-6).count(),
        2,
        "{b}"
    );
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    assert_eq!(v["forms"][0]["ends"], json!(["square", "ramp"]), "{v}");
}

/// A fixed line `id` from `a` to `b` (mm) in sketch `t`, its points
/// `{id}a` and `{id}b`.
fn fixed_line(s: &mut Session, id: &str, a: [f64; 2], b: [f64; 2]) {
    let (pa, pb) = (format!("{id}a"), format!("{id}b"));
    let ops = json!([
        {"op": "add", "id": pa, "type": "point", "at": a},
        {"op": "add", "type": "fix", "a": pa},
        {"op": "add", "id": pb, "type": "point", "at": b},
        {"op": "add", "type": "fix", "a": pb},
        {"op": "add", "id": id, "type": "line", "start": pa, "end": pb},
    ]);
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
}

/// #1509: a flat bead ramped at 30 deg at its start and square at its
/// end, and a round bead square at both, given as the CLI gives them
/// (`--ends ramp,square --ramp-angle 30deg`); the plate flattens to one
/// outline with no hole, its DXF carries both notes, forms.list gives
/// their ends, and deleting both restores the plate bit for bit.
#[test]
fn issue_1509_ramped_and_square_beads_flatten_to_the_blank() {
    let (dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    fixed_line(&mut s, "m1", [30.0, 40.0], [70.0, 40.0]);
    fixed_line(&mut s, "m2", [30.0, 15.0], [70.0, 15.0]);
    let before = plate_hash(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "m1", "shape": "bead",
               "profile": "flat", "width": "10mm", "depth": "3mm",
               "ends": "ramp,square", "ramp": {"angle": "30deg"}}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "c", "sketch": "t", "path": "m2", "shape": "bead",
               "width": "6mm", "depth": "2mm", "ends": "square"}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let out = dir.path().join("plate.dxf");
    must(
        &mut s,
        "export",
        json!({"part": "p", "out": out, "format": "dxf"}),
    );
    let text = String::from_utf8_lossy(&std::fs::read(&out).unwrap()).into_owned();
    assert!(text.contains("BEAD 6×2 R"), "{text}");
    assert!(text.contains("BEAD 10×3"), "{text}");
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    let ends: Vec<Value> = v["forms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["ends"].clone())
        .collect();
    assert!(ends.contains(&json!(["ramp", "square"])), "{v}");
    assert!(ends.contains(&json!(["square", "square"])), "{v}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "c"}));
    must(&mut s, "feature.delete", json!({"part": "p", "id": "b"}));
    assert_eq!(plate_hash(&mut s), before);
}

/// A square- and ramp-ended bead patterned three times down the plate,
/// each instance closed, the flat one outline with three such marks;
/// a mirror copy keeps its ends, start and end in place (ryucad 45.B).
#[test]
fn a_square_and_ramp_ended_bead_patterned_and_mirrored() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    fixed_line(&mut s, "m3", [30.0, 48.0], [70.0, 48.0]);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "m3", "shape": "bead",
               "profile": "flat", "width": "8 mm", "depth": "2.5 mm",
               "ends": ["square", "ramp"], "ramp": {"angle": "45 deg"}}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "pb", "form": "linear", "features": ["b"],
               "direction": "y", "spacing": "19 mm", "count": 3, "reverse": true}),
    );
    let sites = ryucad::form::site_refs(&plate_built(&mut s));
    assert_eq!(sites.len(), 3, "{sites:?}");
    assert!(sites.iter().all(|(_, f)| f.open.is_empty()), "{sites:?}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 3, "{f}");
    assert!(
        forms.iter().all(|x| x["ends"] == json!(["square", "ramp"])),
        "{f}"
    );
    add(
        &mut s,
        json!({"type": "mirror", "id": "m", "solid": "plate", "plane": "yz", "operation": "new"}),
    );
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "m"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let forms = f["forms"].as_array().unwrap();
    assert_eq!(forms.len(), 3, "{f}");
    assert!(
        forms.iter().all(|x| x["ends"] == json!(["square", "ramp"])),
        "{f}"
    );
}

/// A square or ramp end after an arc is led out straight along the arc's
/// tangent and warned `bead_end_led_out` (ryucad 52.F, #1715): here a
/// square end, led out the sheet's thickness, said in the project's unit.
/// (`a_ramp_end_after_an_arc_is_led_out_and_flattens` covers a ramp's
/// longer lead-out: this sketch's 8 mm arc is too tight for a flat bead
/// deep enough to ramp.)
#[test]
fn a_square_end_after_an_arc_is_led_out_and_warned() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    edge_chains(&mut s);
    // s2 up from the y = 0 edge, then the arc s3: open at the edge,
    // square after the arc.
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "s2,s3", "shape": "bead",
               "width": "4 mm", "depth": "1.5 mm", "ends": ["open", "square"]}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "b").unwrap();
    assert!(out.is_ok(), "{out:?}");
    let led = |v: &Value| -> Vec<Value> {
        v["warnings"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|w| w["code"] == "bead_end_led_out")
            .cloned()
            .collect()
    };
    let v = must(&mut s, "rebuild", json!({"part": "p"}));
    let w = led(&v);
    assert_eq!(w.len(), 1, "{v}");
    assert_eq!(w[0]["feature"], "b", "{v}");
    assert_eq!(w[0]["end"], "end", "{v}");
    // The plate's 2 mm.
    assert!(
        (w[0]["length_m"].as_f64().unwrap() - 0.002).abs() < 1e-12,
        "{v}"
    );
    assert_eq!(w[0]["length"], "2 mm", "{v}");
}

/// A flat bead's ramp end after an arc of 20 mm radius (#2011): led out by
/// the sheet's thickness and the ramp's back, warned once, its outline in
/// the flat reaching past the path's end by the lead-out and the ramp.
#[test]
fn a_ramp_end_after_an_arc_is_led_out_and_flattens() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[]);
    fixed_line(&mut s, "n", [15.0, 15.0], [40.0, 15.0]);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "id": "nc", "type": "point", "at": [40, 35]},
            {"op": "add", "type": "fix", "a": "nc"},
            {"op": "add", "id": "nd", "type": "point", "at": [60, 35]},
            {"op": "add", "id": "na1", "type": "arc", "center": "nc",
             "start": "nb", "end": "nd"}]}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "n,na1", "shape": "bead",
               "profile": "flat", "width": "10 mm", "depth": "3 mm",
               "ends": ["square", "ramp"], "ramp": {"angle": "45 deg"}}),
    );
    let v = must(&mut s, "rebuild", json!({"part": "p"}));
    let led: Vec<&Value> = v["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["code"] == "bead_end_led_out")
        .collect();
    assert_eq!(led.len(), 1, "{v}");
    assert_eq!(led[0]["end"], "end", "{v}");
    let length = led[0]["length_m"].as_f64().unwrap();
    assert!(length > 0.002 + 1e-9, "{v}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(outer_loops(&f), 1, "{f}");
    let b = &f["forms"][0];
    assert_eq!(b["ends"], json!(["square", "ramp"]), "{b}");
    // The flat has the sketch's y the other way round. The path ends at
    // y = 35 mm, going up; past the lead-out the ramp runs 3 mm at 45 deg.
    let ys = |of: &str| -> Vec<f64> {
        let points = b[of].as_array().unwrap().iter();
        points.map(|p| -p[1].as_f64().unwrap()).collect()
    };
    let end = *ys("path_mm").last().unwrap();
    assert!((end - 35.0).abs() < 1e-6, "{end} {b}");
    let top = ys("outline_mm").into_iter().fold(f64::MIN, f64::max);
    assert!(top > end + length * 1e3 + 3.0 - 1e-6, "{top} {b}");
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 1, "{v}");
}

/// No `length` refusal tells a path to end in a line now that a bead's
/// square or ramp end after an arc is led out (ryucad 52.F): other forms'
/// `length` refusals, and a bead's ramp on a line too short for it, are
/// still refused, with no such hint (review of PR #1719).
#[test]
fn a_length_refusal_away_from_an_arc_has_no_line_hint() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[70.0, 30.0]]);
    fixed_line(&mut s, "m1", [40.0, 30.0], [42.0, 30.0]);
    add(
        &mut s,
        json!({"type": "form", "id": "b", "sketch": "t", "path": "m1", "shape": "bead",
               "profile": "flat", "width": "10mm", "depth": "3mm",
               "ends": "ramp", "ramp": {"angle": "30deg"}}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let no_hint = |s: &mut Session, id: &str| {
        let r = s.rebuilt(&part).unwrap();
        let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == id).unwrap();
        let e = out.as_ref().unwrap_err();
        assert_eq!(e.details["what"], "length", "{id}: {e:?}");
        assert!(
            !e.details["hint"]
                .as_str()
                .unwrap_or("")
                .contains("end the path in a line"),
            "{id}: {e:?}"
        );
    };
    no_hint(&mut s, "b");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "b"}));
    add(
        &mut s,
        json!({"type": "form", "id": "g", "sketch": "t", "points": ["p1"], "shape": "lanced_bridge",
               "length": "4 mm", "width": "6 mm", "height": "5 mm", "ramp": {"angle": "45 deg"}}),
    );
    no_hint(&mut s, "g");
}

#[test]
fn a_forms_show_gives_the_founders_radius_until_it_has_its_own() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[25.0, 30.0]]);
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm"}),
    );
    let v = must(&mut s, "feature.show", json!({"part": "p", "id": "d"}));
    assert_eq!(
        (v["radius"].clone(), v["inherited"].clone()),
        (json!("1 mm"), json!(["radius"])),
        "{v}"
    );
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "d", "radius": "2 mm"}),
    );
    let v = must(&mut s, "feature.show", json!({"part": "p", "id": "d"}));
    assert_eq!(
        (v["radius"].clone(), v["inherited"].clone()),
        (json!("2 mm"), json!([])),
        "{v}"
    );
}

/// #2639: an offset pressed over a hole and a square already in the plate
/// takes them up with it, and the flat draws both. One its ramp reaches is
/// refused, and the hint names what cut it.
#[test]
fn issue_2639_an_offset_pressed_over_holes_keeps_them() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[22.0, 40.0], [80.0, 20.0]]);
    chains(&mut s);
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "t", "points": ["p1"], "diameter": 3,
               "depth": "through_all", "targets": ["plate"]}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "k", "operation": "cut", "targets": ["plate"],
               "params": {"x": 4, "y": 4, "z": 10},
               "placement": {"origin": ["27 mm", "38 mm", "-1 mm"]}}),
    );
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["r1"], "shape": "offset",
               "height": "3 mm", "ramp": {"angle": "45 deg"}}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 1, "{v}");
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 1, "{v}");
    let f = must(&mut s, "flat.get", json!({"part": "p", "solid": "plate"}));
    let loops = f["loops"].as_array().unwrap().iter();
    let holes = loops.filter(|l| l["outer"] == false);
    let mut got: Vec<f64> = holes.map(|l| -l["area_mm2"].as_f64().unwrap()).collect();
    got.sort_by(f64::total_cmp);
    assert_eq!(got.len(), 2, "{f}");
    for (g, w) in got.iter().zip([core::f64::consts::PI * 2.25, 16.0]) {
        assert!((g - w).abs() < 1e-6, "{got:?}");
    }
    // The square moved out under the ramp.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "feature": "k",
               "placement": {"origin": ["10 mm", "38 mm", "-1 mm"]}}),
    );
    let part = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r.features.iter().find(|(i, _)| i.as_str() == "o").unwrap();
    let e = out.as_ref().unwrap_err();
    assert_eq!(e.details["reason"], "form_off_flange", "{e:?}");
    let hint = e.details["hint"].as_str().unwrap_or_default();
    assert!(hint.contains("`k`") && hint.contains("`o`"), "{e:?}");
}

/// #2244: a hole and a square cut through an offset's flat floor leave the
/// part a sheet: `sheet.get`, `forms.list` and `flat.get` read it, and the
/// flat draws both cuts. A second form still presses in after them.
#[test]
fn issue_2244_cuts_through_an_offsets_floor_are_read_and_drawn() {
    let (_dir, mut s) = project();
    plate_with_points(&mut s, &[[22.0, 40.0], [80.0, 20.0]]);
    chains(&mut s);
    add(
        &mut s,
        json!({"type": "form", "id": "o", "sketch": "t", "loops": ["r1"], "shape": "offset",
               "height": "3 mm", "ramp": {"angle": "45 deg"}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "u", "placement": {"origin": [0, 0, 6]}}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "u", "ops": [
            {"op": "add", "id": "c", "type": "point", "at": [22, 40]},
            {"op": "add", "type": "fix", "a": "c"}]}),
    );
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "u", "points": ["c"], "diameter": 3,
               "depth": "through_all", "targets": ["plate"]}),
    );
    add(
        &mut s,
        json!({"type": "box", "id": "k", "operation": "cut", "targets": ["plate"],
               "params": {"x": 4, "y": 4, "z": 10},
               "placement": {"origin": ["27 mm", "38 mm", "-1 mm"]}}),
    );
    let holes = |s: &mut Session| {
        let f = must(s, "flat.get", json!({"part": "p", "solid": "plate"}));
        let mut a: Vec<f64> = f["loops"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|l| l["outer"] == false)
            .map(|l| -l["area_mm2"].as_f64().unwrap())
            .collect();
        a.sort_by(f64::total_cmp);
        a
    };
    let near = |got: &[f64]| {
        let want = [core::f64::consts::PI * 2.25, 16.0];
        assert_eq!(got.len(), 2, "{got:?}");
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-6, "{got:?}");
        }
    };
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 1, "{v}");
    near(&holes(&mut s));
    let v = must(&mut s, "forms.list", json!({"part": "p"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 1, "{v}");
    add(
        &mut s,
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p2"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm"}),
    );
    let v = must(&mut s, "sheet.get", json!({"part": "p", "solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 2, "{v}");
    near(&holes(&mut s));
    // The flat laid out in the part draws them too.
    add(
        &mut s,
        json!({"type": "unfold", "id": "w", "target": "plate"}),
    );
    near(&holes(&mut s));
}
