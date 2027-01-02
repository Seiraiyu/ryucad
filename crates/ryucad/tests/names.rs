//! Stable names across edits of solids, through the protocol: edits that
//! must rename nothing (moving and resizing cuts, fillets, chamfers and
//! holes, a pattern's spacing), edits that must rename exactly what they
//! say (a hole's form, a pattern's count, skips and second direction),
//! and the freecad-spike's two cases: a notch in the sketch under a
//! fillet keeps the fillet on its corner, and the sketch drawn again from
//! scratch fails the fillet loudly, naming what it lost.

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

fn edit(s: &mut Session, id: &str, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    f["id"] = json!(id);
    must(s, "feature.edit", f)
}

/// Part `p` with a plate `b` 40 × 30 × 10 mm and a sketch `t` on its top
/// with a fixed point at each of `points` (mm).
fn plate(points: &[[f64; 2]]) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    add(
        &mut s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 10]}}),
    );
    let mut ops = Vec::new();
    for (i, at) in points.iter().enumerate() {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": ops}),
    );
    (dir, s)
}

/// The body of `inspect`'s answer (`feature`'s state, or the model's one
/// solid).
fn body(s: &mut Session, feature: Option<&str>) -> Value {
    let mut q = json!({"part": "p"});
    if let Some(f) = feature {
        q["feature"] = json!(f);
    }
    let v = must(s, "inspect", q);
    assert_eq!(v["bodies"].as_array().unwrap().len(), 1, "{v}");
    v["bodies"][0].clone()
}

/// Every face, edge and vertex name of the model's one solid, with its
/// origin.
fn names(s: &mut Session) -> BTreeMap<String, Value> {
    let b = body(s, None);
    let mut out = BTreeMap::new();
    for list in ["faces", "edges", "vertices"] {
        for e in b[list].as_array().unwrap() {
            out.insert(e["name"].as_str().unwrap().to_owned(), e["origin"].clone());
        }
    }
    out
}

/// The names `after` has that `before` hasn't, and those it lost, each
/// with its origin.
fn changed(
    before: &BTreeMap<String, Value>,
    after: &BTreeMap<String, Value>,
) -> (Vec<Value>, Vec<Value>) {
    let only = |a: &BTreeMap<String, Value>, b: &BTreeMap<String, Value>| {
        a.iter()
            .filter(|(n, _)| !b.contains_key(*n))
            .map(|(_, o)| o.clone())
            .collect()
    };
    (only(after, before), only(before, after))
}

/// The name of the vertex of `body` at `p` (meters).
fn vertex(body: &Value, p: [f64; 3]) -> String {
    body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k]).abs() < 1e-9))
        .map(|v| v["name"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| panic!("no vertex at {p:?}"))
}

/// The name of the edge of `body` from `a` to `b` (meters).
fn edge(body: &Value, a: [f64; 3], b: [f64; 3]) -> String {
    let (a, b) = (vertex(body, a), vertex(body, b));
    body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .map(|e| e["name"].as_str().unwrap().to_owned())
        .expect("an edge from a to b")
}

/// The part's rebuild has no failures.
fn builds(s: &mut Session) {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
}

#[test]
fn moving_and_resizing_a_cut_renames_nothing() {
    let (_dir, mut s) = plate(&[]);
    add(
        &mut s,
        json!({"type": "box", "id": "c", "operation": "cut", "targets": ["b"],
               "params": {"x": 6, "y": 4, "z": 3}, "placement": {"origin": [5, 5, 8]}}),
    );
    let before = names(&mut s);
    edit(
        &mut s,
        "c",
        json!({"params": {"x": 9, "y": 5, "z": 4}, "placement": {"origin": [7, 4, 7]}}),
    );
    builds(&mut s);
    assert_eq!(names(&mut s), before);
}

#[test]
fn resizing_a_fillet_or_a_chamfer_renames_nothing() {
    let (_dir, mut s) = plate(&[]);
    let b = body(&mut s, Some("b"));
    let front = edge(&b, [0.0, 0.0, 0.01], [0.04, 0.0, 0.01]);
    let side = edge(&b, [0.0, 0.03, 0.0], [0.0, 0.03, 0.01]);
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 2, "edges": [format!("p/b/{front}")],
               "propagate": false}),
    );
    add(
        &mut s,
        json!({"type": "chamfer", "id": "k", "form": "equal", "d": 1,
               "edges": [format!("p/b/{side}")], "propagate": false}),
    );
    let before = names(&mut s);
    edit(&mut s, "f", json!({"radius": 3}));
    edit(&mut s, "k", json!({"d": "1.5 mm"}));
    builds(&mut s);
    assert_eq!(names(&mut s), before);
}

#[test]
fn moving_and_resizing_a_hole_renames_nothing() {
    let (_dir, mut s) = plate(&[[10.0, 10.0]]);
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "t", "diameter": 4, "depth": {"blind": 6},
               "bottom": {"drill": 118}}),
    );
    let before = names(&mut s);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "remove", "id": "c1"},
            {"op": "move", "id": "p1", "at": [25, 18]},
            {"op": "add", "type": "fix", "a": "p1"}
        ]}),
    );
    edit(
        &mut s,
        "h",
        json!({"diameter": 5, "depth": {"blind": 7}, "bottom": {"drill": 120}}),
    );
    builds(&mut s);
    assert_eq!(names(&mut s), before);
}

#[test]
fn a_holes_new_form_renames_only_its_new_segments() {
    let (_dir, mut s) = plate(&[[10.0, 10.0]]);
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "t", "diameter": 4, "depth": "through_all"}),
    );
    let before = names(&mut s);
    edit(
        &mut s,
        "h",
        json!({"form": "counterbore", "counterbore": {"diameter": 8, "depth": 3}}),
    );
    builds(&mut s);
    let after = names(&mut s);
    let (new, gone) = changed(&before, &after);
    // The counterbore's wall and floor are new faces; what is gone or new
    // besides is where the bore met the plate's top, now its floor.
    assert!(!new.is_empty());
    for o in new.iter().chain(&gone) {
        assert_eq!(o["feature"], "h", "{o}");
    }
    let faces = |b: &Value| -> Vec<Value> {
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["origin"]["feature"] == "h")
            .map(|f| f["origin"]["segment"].clone())
            .collect()
    };
    let mut segments = faces(&body(&mut s, None));
    segments.sort_by_key(|v| v.to_string());
    assert_eq!(
        segments,
        [
            json!("counterbore_floor"),
            json!("counterbore_wall"),
            json!("wall")
        ]
    );
    // The bore's own wall kept its name.
    let wall = |m: &BTreeMap<String, Value>| {
        m.iter()
            .find(|(_, o)| o["segment"] == "wall" && o.get("point").is_some())
            .map(|(n, _)| n.clone())
    };
    assert_eq!(wall(&before), wall(&after));
    assert!(wall(&before).is_some());
}

#[test]
fn tapping_a_blind_hole_renames_only_where_its_wall_met_its_bottom() {
    let (_dir, mut s) = plate(&[[10.0, 10.0]]);
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "t", "diameter": 5, "depth": {"blind": 8}}),
    );
    let before = names(&mut s);
    // M6's drill by the rule is the 5 mm it had; its thread stops 2 mm
    // short of the bottom.
    edit(&mut s, "h", json!({"spec": "M6 6 DEEP, DRILL 8 DEEP"}));
    builds(&mut s);
    let after = names(&mut s);
    let (new, gone) = changed(&before, &after);
    // An edge or vertex is named by the segments either side of it, so
    // the circle where the wall met the bottom (and its vertex) is now
    // the drill wall's: those two, and nothing else, go (a departure from
    // the plan, which said nothing would).
    let wall_bottom = json!({"feature": "h", "point": "p1", "segments": ["wall", "bottom"]});
    assert_eq!(gone, [wall_bottom.clone(), wall_bottom]);
    // What is new is the drill wall's: its face, the circle where the
    // thread ends, the circle at the bottom, and their vertices.
    assert!(!new.is_empty());
    for o in &new {
        let of_drill = o["segment"] == "drill_wall"
            || o["segments"]
                .as_array()
                .is_some_and(|s| s.contains(&json!("drill_wall")));
        assert!(of_drill && o["feature"] == "h", "{o}");
    }
    // The wall's face keeps its name.
    let face = |m: &BTreeMap<String, Value>| {
        m.iter()
            .find(|(_, o)| o["segment"] == "wall")
            .map(|(n, _)| n.clone())
    };
    assert!(face(&before).is_some());
    assert_eq!(face(&before), face(&after));
}

/// Instances that `origins` came from, sorted.
fn instances(origins: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = origins.iter().map(|o| o["instance"].clone()).collect();
    out.sort_by_key(|v| v.to_string());
    out.dedup();
    out
}

#[test]
fn a_patterns_spacing_renames_nothing_and_its_count_and_skips_only_their_instances() {
    let (_dir, mut s) = plate(&[[5.0, 5.0]]);
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "t", "diameter": 2, "depth": {"blind": 4}}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "row", "features": ["h"], "direction": "x",
               "spacing": 6, "count": 3}),
    );
    let first = names(&mut s);
    // A wider spacing: nothing renamed.
    edit(&mut s, "row", json!({"spacing": 7}));
    builds(&mut s);
    assert_eq!(names(&mut s), first);
    // A fourth instance: only its own names are new.
    edit(&mut s, "row", json!({"count": 4}));
    builds(&mut s);
    let four = names(&mut s);
    let (new, gone) = changed(&first, &four);
    assert!(gone.is_empty(), "{gone:?}");
    assert_eq!(instances(&new), [json!([3])]);
    // Skipping the second: only its names go.
    edit(&mut s, "row", json!({"skip": [1]}));
    builds(&mut s);
    let skipped = names(&mut s);
    let (new, gone) = changed(&four, &skipped);
    assert!(new.is_empty(), "{new:?}");
    assert_eq!(instances(&gone), [json!([1])]);
    // A second direction, the same instance skipped as `[1, 0]`: the
    // first row keeps every name.
    edit(
        &mut s,
        "row",
        json!({"direction2": "y", "spacing2": 8, "count2": 2, "skip": [[1, 0]]}),
    );
    builds(&mut s);
    let grid = names(&mut s);
    let (new, gone) = changed(&skipped, &grid);
    assert!(gone.is_empty(), "{gone:?}");
    assert!(!new.is_empty());
    for o in &new {
        assert_eq!(o["instance"][1], 1, "{o}");
    }
}

/// The ops for a 20 × 10 mm rectangle `p1`..`p4`, `l1`..`l4` with its
/// corner at the origin, every point fixed.
fn rectangle() -> Value {
    rectangle_with(["p1", "p2", "p3", "p4"], ["l1", "l2", "l3", "l4"])
}

fn rectangle_with(p: [&str; 4], l: [&str; 4]) -> Value {
    let at = [[0, 0], [20, 0], [20, 10], [0, 10]];
    let mut ops = Vec::new();
    for (id, at) in p.iter().zip(at) {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": id}));
    }
    for k in 0..4 {
        ops.push(json!({"op": "add", "id": l[k], "type": "line",
                        "start": p[k], "end": p[(k + 1) % 4]}));
    }
    json!(ops)
}

/// The spike's part: the rectangle `s` extruded 5 mm as `e`, a hole `h`
/// through it from a sketch `t` on its top, and a fillet `f` of 1 mm on
/// the vertical edge at the rectangle's corner `p3`. Returns that edge's
/// name.
fn spike(s: &mut Session) -> String {
    add(s, json!({"type": "sketch", "id": "s"}));
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": rectangle()}),
    );
    add(
        s,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": 5}}),
    );
    add(
        s,
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 5]}}),
    );
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "type": "point", "at": [4, 6]},
            {"op": "add", "type": "fix", "a": "p1"}
        ]}),
    );
    add(
        s,
        json!({"type": "hole", "id": "h", "sketch": "t", "diameter": 3, "depth": "through_all"}),
    );
    let corner = edge(&body(s, Some("e")), [0.02, 0.01, 0.0], [0.02, 0.01, 0.005]);
    add(
        s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": [format!("p/e/{corner}")]}),
    );
    corner
}

/// The ops that notch the rectangle's bottom: `l1` now runs from `p1` to
/// `p5`, and `l5` to `l8` go up, across and down to `p2`.
fn notch() -> Value {
    let mut ops = vec![json!({"op": "remove", "id": "l1"})];
    for (id, at) in [
        ("p5", [6, 0]),
        ("p6", [6, 3]),
        ("p7", [12, 3]),
        ("p8", [12, 0]),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": id}));
    }
    for (id, a, b) in [
        ("l1", "p1", "p5"),
        ("l5", "p5", "p6"),
        ("l6", "p6", "p7"),
        ("l7", "p7", "p8"),
        ("l8", "p8", "p2"),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "line", "start": a, "end": b}));
    }
    json!(ops)
}

/// The ops that draw the rectangle again from scratch, as `p5`..`p8` and
/// `l5`..`l8`, where it was.
fn redraw() -> Value {
    let mut ops: Vec<Value> = ["l1", "l2", "l3", "l4", "p1", "p2", "p3", "p4"]
        .iter()
        .map(|id| json!({"op": "remove", "id": id}))
        .collect();
    ops.extend(
        rectangle_with(["p5", "p6", "p7", "p8"], ["l5", "l6", "l7", "l8"])
            .as_array()
            .unwrap()
            .iter()
            .cloned(),
    );
    json!(ops)
}

/// The fillet's face in the model, and the edges it replaces.
fn fillet_face(s: &mut Session) -> (Value, Value) {
    let b = body(s, None);
    let f = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["origin"]["feature"] == "f")
        .cloned()
        .expect("the fillet's face");
    let replaces = f["origin"]["replaces"].clone();
    (f, replaces)
}

#[test]
fn a_notch_keeps_the_fillet_on_its_corner() {
    let (_dir, mut s) = project();
    let corner = spike(&mut s);
    let (face, replaces) = fillet_face(&mut s);
    // The edge, and the corner vertices the fillet's ends took away.
    assert!(replaces.as_array().unwrap().contains(&json!(corner)));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": notch()}),
    );
    builds(&mut s);
    // The edge at the corner keeps its name, and the fillet is still on it:
    // the same face, a cylinder about the corner's axis 1 mm in.
    let e = body(&mut s, Some("e"));
    assert_eq!(edge(&e, [0.02, 0.01, 0.0], [0.02, 0.01, 0.005]), corner);
    let (after, again) = fillet_face(&mut s);
    assert_eq!(again, replaces);
    assert_eq!(after["name"], face["name"]);
    let axis = &after["surface"]["frame"]["origin"];
    assert!((axis[0].as_f64().unwrap() - 0.019).abs() < 1e-9, "{after}");
    assert!((axis[1].as_f64().unwrap() - 0.009).abs() < 1e-9, "{after}");
}

#[test]
fn a_redrawn_sketch_fails_the_fillet_naming_what_it_lost() {
    let (_dir, mut s) = project();
    let corner = spike(&mut s);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": redraw()}),
    );
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    // The extrude and the hole build; the fillet fails, and nothing lands
    // on another edge.
    let by: BTreeMap<&str, &ryucad::error::Result<_>> =
        r.features.iter().map(|(i, o)| (i.as_str(), o)).collect();
    assert!(by["e"].is_ok() && by["h"].is_ok());
    let e = by["f"].as_ref().unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::ReferenceUnresolved, "{e}");
    assert_eq!(e.details["role"], "groups.0.edges.0");
    assert_eq!(e.details["reference"], format!("p/e/{corner}"));
    assert_eq!(
        e.details["was"],
        json!({"kind": "edge",
               "from": {"feature": "e", "sketch": "s", "entities": ["l2", "l3"]}})
    );
    assert_eq!(e.details["removed_by"], "e");
}

#[test]
fn a_place_added_among_keyed_places_renames_nothing() {
    let (_dir, mut s) = plate(&[]);
    for (id, x) in [("qa", "8 mm"), ("qb", "20 mm"), ("qc", "32 mm")] {
        add(
            &mut s,
            json!({"type": "point", "id": id, "by": "coordinates",
                   "coordinates": [x, "15 mm", "10 mm"]}),
        );
    }
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "diameter": 3, "depth": "through_all",
               "places": {"a": {"at": "p/qa"}, "c": {"at": "p/qc"}}}),
    );
    builds(&mut s);
    let before = names(&mut s);
    edit(
        &mut s,
        "h",
        json!({"places": {"a": {"at": "p/qa"}, "b": {"at": "p/qb"}, "c": {"at": "p/qc"}}}),
    );
    builds(&mut s);
    let after = names(&mut s);
    let (added, lost) = changed(&before, &after);
    assert!(lost.is_empty(), "{lost:?}");
    // What is new is hole h's: place b's bore, and the edges it leaves in
    // the plate's top.
    assert!(added.iter().any(|o| o["point"] == "b"), "{added:?}");
    assert!(added.iter().all(|o| o["feature"] == "h"), "{added:?}");
    assert!(
        added
            .iter()
            .all(|o| o.get("point").is_none_or(|p| p == "b")),
        "{added:?}"
    );
}

#[test]
fn a_fills_added_row_renames_nothing_of_the_others() {
    let (_dir, mut s) = plate(&[[5.0, 5.0]]);
    let top = {
        let b = body(&mut s, Some("b"));
        b["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| {
                let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
                f["surface"]["type"] == "plane"
                    && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == 1.0
            })
            .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
            .unwrap()
    };
    add(
        &mut s,
        json!({"type": "hole", "id": "h", "sketch": "t", "diameter": 2,
               "depth": "through_all"}),
    );
    add(
        &mut s,
        json!({"type": "pattern", "id": "f", "features": ["h"], "form": "fill",
               "face": top, "direction": "x", "spacing": 10}),
    );
    builds(&mut s);
    let before = names(&mut s);
    // One more row's room along y.
    edit(&mut s, "b", json!({"params": {"y": 40}}));
    builds(&mut s);
    let after = names(&mut s);
    let (added, lost) = changed(&before, &after);
    // The box's far wall moved (its own names hold); nothing of the
    // fill's instances is lost, and the new row's are new.
    let lost_fill: Vec<&Value> = lost.iter().filter(|o| o["feature"] == "f").collect();
    assert!(lost_fill.is_empty(), "{lost_fill:?}");
    assert!(
        added
            .iter()
            .any(|o| o["feature"] == "f" && o["instance"][1] == 3),
        "{added:?}"
    );
}

/// Part `p` founded by a socket head screw, M3 × 8.
fn screw() -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "component", "id": "screw", "family": "socket_head_screw",
               "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
                              "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"},
               "thread": "iso_metric:M3"}),
    );
    (dir, s)
}

#[test]
fn a_components_dimensions_edited_rename_nothing() {
    let (_dir, mut s) = screw();
    builds(&mut s);
    let before = names(&mut s);
    edit(
        &mut s,
        "screw",
        json!({"dimensions": {"length": "12 mm", "head_diameter": "6 mm",
                              "socket_depth": "1.5 mm"}}),
    );
    builds(&mut s);
    assert_eq!(names(&mut s), before);
}

#[test]
fn a_hex_nuts_and_a_washers_dimensions_edited_rename_nothing() {
    for (family, dims, edited) in [
        (
            "hex_nut",
            json!({"across_flats": "5.5 mm", "height": "2.4 mm"}),
            json!({"across_flats": "6 mm", "height": "1.8 mm"}),
        ),
        (
            "washer",
            json!({"inner_diameter": "3.2 mm", "outer_diameter": "7 mm", "thickness": "0.5 mm"}),
            json!({"outer_diameter": "9 mm", "thickness": "0.8 mm"}),
        ),
    ] {
        let (_dir, mut s) = project();
        add(
            &mut s,
            json!({"type": "component", "id": "piece", "family": family,
                   "dimensions": dims, "thread": "iso_metric:M3"}),
        );
        builds(&mut s);
        let before = names(&mut s);
        edit(&mut s, "piece", json!({"dimensions": edited}));
        builds(&mut s);
        assert_eq!(names(&mut s), before, "{family}");
    }
}

/// A block's corner cut by two cylinders and a second block, whose wall
/// stands `y` millimetres inside the first's: #2592's layout MT74190.
fn beside_a_wall(y: f64) -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    for f in [
        json!({"type": "box", "id": "b", "params": {"x": 25, "y": 25, "z": 25}}),
        json!({"type": "cylinder", "id": "c", "params": {"radius": 9.375, "height": 2.34375},
               "placement": {"origin": [3.515625, 20.312493, 17.1875], "z": [1, 0, 0], "x": [0, 0, -1]}}),
        json!({"type": "cylinder", "id": "d", "params": {"radius": 15, "height": 20.3125},
               "placement": {"origin": [17.1875, 21.8751, -5.46875], "z": [0, 0, 1], "x": [-1, 0, 0]}}),
        json!({"type": "box", "id": "k", "params": {"x": 12.5, "y": 25, "z": 7.8125},
               "placement": {"origin": [9.375, y, -3.90625]}}),
        json!({"type": "boolean", "id": "i", "op": "intersect", "target": "b", "tools": ["c", "d", "k"]}),
    ] {
        add(&mut s, f);
    }
    (dir, s)
}

/// Within a micrometre of an edge a cut was once left out of the names made
/// from it (#2592). They are now the names the same layout has with the tool
/// farther off, and a reference to the name such a face had is refused: it
/// never lands on another face.
#[test]
fn a_reference_to_a_name_from_before_a_cut_was_found_is_refused() {
    let (_far, mut s) = beside_a_wall(0.005);
    let far = names(&mut s);
    let (_dir, mut s) = beside_a_wall(0.00005);
    let near = names(&mut s);
    assert_eq!(changed(&far, &near), (vec![], vec![]));
    // The name that face had at c71fe93dc4, and the one it has now.
    let (was, now) = (
        "c095d1906b98c29283dcc1c503e4d1b5",
        "305ea132bab42f8f9328a8d63681c6b6",
    );
    assert!(near.contains_key(now) && !near.contains_key(was));
    let mut plane = |id: &str, name: &str| {
        common::call(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "plane", "id": id, "by": "offset",
                   "from": format!("p/b/{name}"), "distance": 1}),
        )
    };
    let e = plane("old", was).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::ReferenceUnresolved, "{e}");
    assert_eq!(e.details["reference"], format!("p/b/{was}"));
    plane("new", now).unwrap();
}
