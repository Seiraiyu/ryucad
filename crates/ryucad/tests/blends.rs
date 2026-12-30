//! Fillets and chamfers against exact volumes, through the protocol: every
//! edge of a box rounded and bevelled, a slot's rim rounded all round from
//! one edge, a boss's foot filled. Every result passes the kernel's
//! checks, and `ryucad check` finds nothing wrong.

mod common;

use common::{call, must, project};
use core::f64::consts::PI;
use ryucad::doc::id::Id;
use ryucad::session::Session;
use serde_json::{Value, json};

fn add(s: &mut Session, f: Value) -> Value {
    let mut f = f;
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

/// The body feature `f` leaves, in `inspect`.
fn body(s: &mut Session, f: &str) -> Value {
    must(s, "inspect", json!({"part": "p", "feature": f}))["bodies"][0].clone()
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

/// The reference to the edge of solid `solid` from `a` to `b` (meters).
fn edge(body: &Value, solid: &str, a: [f64; 3], b: [f64; 3]) -> String {
    let (a, b) = (vertex(body, a), vertex(body, b));
    let e = body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == b) || (e["start"] == b && e["end"] == a))
        .expect("an edge from a to b");
    format!("p/{solid}/{}", e["name"].as_str().unwrap())
}

/// The volume of solid `solid` as feature `f` left it, after the kernel's
/// checks, meshed finely.
fn volume(s: &mut Session, f: &str, solid: &str) -> f64 {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r
        .features
        .iter()
        .find(|(i, _)| i.as_str() == f)
        .expect("listed");
    let out = out.as_ref().unwrap_or_else(|e| panic!("{f}: {e}"));
    let b = &out
        .solid(&Id::parse(solid, "feature").unwrap())
        .expect("the solid")
        .body;
    assert!(ryukei::check::check(b).is_empty(), "{f}");
    assert_eq!(ryukei::check::check_intersections(b), [], "{f}");
    let m = ryukei::mesh::tessellate(b, &ryukei::mesh::MeshParams::new(2e-7, 0.05)).unwrap();
    assert!(m.faults.is_empty(), "{f}: {:?}", m.faults);
    ryukei_testkit::mesh::volume_and_area(&m).0
}

/// `got` within a part in `rel` of `want`.
fn near(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= rel * want, "{got} against {want}");
}

/// The corner a fillet of radius `r` rounds off (or fills in) at a square
/// edge: its area, and how far its centroid lies from either face.
fn corner(r: f64) -> (f64, f64) {
    (
        (1.0 - PI / 4.0) * r * r,
        r * (10.0 - 3.0 * PI) / (12.0 - 3.0 * PI),
    )
}

/// A 20 × 10 × 5 mm box `b`, and its twelve edges.
fn twelve(s: &mut Session) -> Vec<String> {
    add(
        s,
        json!({"type": "box", "id": "b", "params": {"x": 20, "y": 10, "z": 5}}),
    );
    let body = body(s, "b");
    body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| format!("p/b/{}", e["name"].as_str().unwrap()))
        .collect()
}

#[test]
fn every_edge_of_a_box_rounded() {
    let (_dir, mut s) = project();
    let edges = twelve(&mut s);
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": edges}),
    );
    // The box shrunk by the radius, swept by a ball of it.
    let (r, [a, b, c]) = (1e-3, [18e-3, 8e-3, 3e-3]);
    let want = a * b * c
        + 2.0 * r * (a * b + b * c + c * a)
        + PI * r * r * (a + b + c)
        + 4.0 / 3.0 * PI * r * r * r;
    near(volume(&mut s, "f", "b"), want, 1e-5);
}

#[test]
fn every_edge_of_a_box_bevelled() {
    let (_dir, mut s) = project();
    let edges = twelve(&mut s);
    add(
        &mut s,
        json!({"type": "chamfer", "id": "c", "d": 1, "edges": edges}),
    );
    // A prism of d²/2 off each edge, mitred at each corner.
    let (d, [a, b, c]) = (1e-3, [20e-3, 10e-3, 5e-3]);
    let want = a * b * c - 2.0 * d * d * (a + b + c) + 6.0 * d * d * d;
    near(volume(&mut s, "c", "b"), want, 1e-9);
}

#[test]
fn a_slots_rim_rounded_all_round_from_one_edge() {
    let (_dir, mut s) = project();
    // A slot of two 5 mm half circles 20 mm apart, 5 mm tall.
    let (big, l, h) = (5.0, 20.0, 5.0);
    add(&mut s, json!({"type": "sketch", "id": "s"}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [
            {"op": "add", "id": "c1", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "c2", "type": "point", "at": [l, 0]},
            {"op": "add", "id": "p1", "type": "point", "at": [0, -big]},
            {"op": "add", "id": "p2", "type": "point", "at": [l, -big]},
            {"op": "add", "id": "p3", "type": "point", "at": [l, big]},
            {"op": "add", "id": "p4", "type": "point", "at": [0, big]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "a1", "type": "arc", "center": "c2", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l2", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "a2", "type": "arc", "center": "c1", "start": "p4", "end": "p1"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": h}}),
    );
    let top = edge(
        &body(&mut s, "e"),
        "e",
        [0.0, -0.005, 0.005],
        [0.02, -0.005, 0.005],
    );
    // One edge listed, propagating: the four of the rim.
    let r = add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": [top]}),
    );
    assert_eq!(r["feature"]["groups"][0]["edges"], json!([top]));
    let made = body(&mut s, "f");
    let replaced: Vec<&Value> = made["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["origin"]["feature"] == "f")
        .collect();
    assert_eq!(replaced.len(), 4);
    // The corner taken off, swept along the rim (Pappus round the ends).
    let (rr, big, l, h) = (1e-3, big * 1e-3, l * 1e-3, h * 1e-3);
    let (area, d0) = corner(rr);
    let want = h * (2.0 * big * l + PI * big * big) - area * (2.0 * l + 2.0 * PI * (big - d0));
    near(volume(&mut s, "f", "e"), want, 1e-5);
    // Not propagating, the kernel won't stop at the arcs.
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "propagate": false}),
    );
    assert!(e.is_ok(), "{e:?}");
    let e = call(&mut s, "rebuild", json!({"part": "p"})).unwrap_err();
    let f = &e.details["parts"][0]["features"][2]["error"];
    assert_eq!(
        (f["code"].as_str(), f["details"]["reason"].as_str()),
        (Some("blend_failed"), Some("open_tangent_chain")),
        "{f}"
    );
}

#[test]
fn a_bosss_foot_filled() {
    let (_dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "box", "id": "base", "params": {"x": 30, "y": 30, "z": 5}}),
    );
    add(
        &mut s,
        json!({"type": "cylinder", "id": "boss", "operation": "join",
               "params": {"radius": 5, "height": 5}, "placement": {"origin": [15, 15, 5]}}),
    );
    // The circle where the boss meets the base.
    let joined = body(&mut s, "boss");
    let foot = joined["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| {
            e["curve"]["type"] == "circle"
                && (e["curve"]["frame"]["origin"][2].as_f64().unwrap() - 0.005).abs() < 1e-12
        })
        .map(|e| format!("p/base/{}", e["name"].as_str().unwrap()))
        .expect("the boss's foot");
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": [foot]}),
    );
    // The corner filled in, swept round the boss outside it.
    let (r, big) = (1e-3, 5e-3);
    let (area, d0) = corner(r);
    let want = 30e-3 * 30e-3 * 5e-3 + PI * big * big * 5e-3 + area * 2.0 * PI * (big + d0);
    near(volume(&mut s, "f", "base"), want, 1e-5);
    // Nothing for `check` to find.
    let v = must(&mut s, "check", json!({"part": "p"}));
    let errors: Vec<&Value> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["severity"] == "error")
        .collect();
    assert!(errors.is_empty(), "{v}");
}

/// #1782 through the protocol: a slot's rim of R5 half circles, 10 mm
/// tall, rounded at 3 mm (past half the arcs' radius) against Pappus,
/// then just below their radius, refused with a hint that says what to
/// use, past it, and at it, where the fillets of both sides would meet
/// along the middle and leave no top: an overflow (#1826).
#[test]
fn a_rim_rounded_past_half_its_arcs_and_at_their_radius() {
    let (_dir, mut s) = project();
    let (big, l, h) = (5.0, 20.0, 10.0);
    add(&mut s, json!({"type": "sketch", "id": "s"}));
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [
            {"op": "add", "id": "c1", "type": "point", "at": [0, 0]},
            {"op": "add", "id": "c2", "type": "point", "at": [l, 0]},
            {"op": "add", "id": "p1", "type": "point", "at": [0, -big]},
            {"op": "add", "id": "p2", "type": "point", "at": [l, -big]},
            {"op": "add", "id": "p3", "type": "point", "at": [l, big]},
            {"op": "add", "id": "p4", "type": "point", "at": [0, big]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "a1", "type": "arc", "center": "c2", "start": "p2", "end": "p3"},
            {"op": "add", "id": "l2", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "a2", "type": "arc", "center": "c1", "start": "p4", "end": "p1"}
        ]}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": h}}),
    );
    let top = edge(
        &body(&mut s, "e"),
        "e",
        [0.0, -0.005, 0.01],
        [0.02, -0.005, 0.01],
    );
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 3, "edges": [top]}),
    );
    let (rr, big, l, h) = (3e-3, big * 1e-3, l * 1e-3, h * 1e-3);
    let (area, d0) = corner(rr);
    let want = h * (2.0 * big * l + PI * big * big) - area * (2.0 * l + 2.0 * PI * (big - d0));
    near(volume(&mut s, "f", "e"), want, 1e-5);
    for (r, reason, says) in [
        (
            4.9995,
            "radius_too_large",
            Some("use exactly 5 mm, or 4.998 mm or less"),
        ),
        (
            5.5,
            "radius_too_large",
            Some("(5.5 mm) is larger than this arc's (5 mm)"),
        ),
        (5.0, "overflow", None),
    ] {
        must(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "f", "radius": r}),
        );
        let e = call(&mut s, "rebuild", json!({"part": "p"})).unwrap_err();
        let f = &e.details["parts"][0]["features"][2]["error"];
        assert_eq!(
            (f["code"].as_str(), f["details"]["reason"].as_str()),
            (Some("blend_failed"), Some(reason)),
            "{r}: {f}"
        );
        if let Some(says) = says {
            let hint = f["details"]["hint"].as_str().expect("a hint");
            assert!(hint.contains(says), "{r}: {hint}");
        }
    }
}

/// #1825 through the protocol: a 40 × 20 plate with four R5 corners, 10
/// mm tall, its rim rounded at the corners' own radius, against Pappus.
#[test]
fn a_rim_rounded_at_its_corners_own_radius() {
    let (_dir, mut s) = project();
    let (w, l, big, h) = (40.0, 20.0, 5.0, 10.0);
    add(&mut s, json!({"type": "sketch", "id": "s"}));
    // Round from the bottom side: each side's two ends, then the arc to
    // the next side about the corner's centre.
    let ends = [
        ([big, 0.0], [w - big, 0.0], [w - big, big]),
        ([w, big], [w, l - big], [w - big, l - big]),
        ([w - big, l], [big, l], [big, l - big]),
        ([0.0, l - big], [0.0, big], [big, big]),
    ];
    let mut ops = Vec::new();
    for (i, (a, b, c)) in ends.iter().enumerate() {
        for (id, at) in [("a", a), ("b", b), ("c", c)] {
            ops.push(json!({"op": "add", "id": format!("{id}{i}"), "type": "point", "at": at}));
        }
    }
    for i in 0..4 {
        let next = format!("a{}", (i + 1) % 4);
        let (a, b, c) = (format!("a{i}"), format!("b{i}"), format!("c{i}"));
        ops.push(json!({"op": "add", "id": format!("l{i}"), "type": "line", "start": a, "end": b}));
        ops.push(json!({"op": "add", "id": format!("r{i}"), "type": "arc", "center": c, "start": b, "end": next}));
    }
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": ops}),
    );
    add(
        &mut s,
        json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": h}}),
    );
    let top = edge(
        &body(&mut s, "e"),
        "e",
        [0.005, 0.0, 0.01],
        [0.035, 0.0, 0.01],
    );
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 5, "edges": [top]}),
    );
    let [w, l, big, h] = [w, l, big, h].map(|x| x * 1e-3);
    let (area, d0) = corner(big);
    let runs = 2.0 * (w + l - 4.0 * big);
    let want = h * (w * l - (4.0 - PI) * big * big) - area * (runs + 2.0 * PI * (big - d0));
    near(volume(&mut s, "f", "e"), want, 1e-5);
}

/// #1786's squircle a fifth its size (R40 sides, R3.85 corners, 18.2 mm
/// across the flats) as sketch ops, its points rounded to `digits`
/// decimals of a mm as a sketch written by hand leaves them.
fn squircle_ops(digits: i32) -> Value {
    squircle_sketch(9.1, 40.0, 3.85, Some(digits))
}

/// A squircle in mm as sketch ops (#1786): a square of half-width `half`
/// whose sides bulge into arcs of radius `big` and whose corners are
/// rounded `small`, tangent throughout, its points rounded to `digits`
/// decimals of a mm, or at full precision with `None`.
fn squircle_sketch(half: f64, big: f64, small: f64, digits: Option<i32>) -> Value {
    let a = half - big;
    let d = big - small;
    let c = (2.0 * a + (4.0 * a * a - 8.0 * (a * a - d * d)).sqrt()) / 4.0;
    let (tx, ty) = (big * c / d, a + big * (c - a) / d);
    let rd = |v: f64| match digits {
        Some(n) => {
            let k = (0..n).fold(1.0, |k, _| k * 10.0);
            (v * k).round() / k
        }
        None => v,
    };
    let pts = [
        ("t0", tx, ty),
        ("t1", ty, tx),
        ("t2", ty, -tx),
        ("t3", tx, -ty),
        ("t4", -tx, -ty),
        ("t5", -ty, -tx),
        ("t6", -ty, tx),
        ("t7", -tx, ty),
        ("c0", c, c),
        ("c1", c, -c),
        ("c2", -c, -c),
        ("c3", -c, c),
    ];
    let mut ops: Vec<Value> = pts
        .iter()
        .map(|&(id, x, y)| json!({"op": "add", "id": id, "type": "point", "at": [rd(x), rd(y)]}))
        .collect();
    for (id, x, y) in [
        ("spy", 0.0, a),
        ("spx", a, 0.0),
        ("sny", 0.0, -a),
        ("snx", -a, 0.0),
    ] {
        ops.push(json!({"op": "add", "id": id, "type": "point", "at": [x, y]}));
    }
    let arcs = [
        ("c0", "t1", "t0"),
        ("spy", "t0", "t7"),
        ("c3", "t7", "t6"),
        ("snx", "t6", "t5"),
        ("c2", "t5", "t4"),
        ("sny", "t4", "t3"),
        ("c1", "t3", "t2"),
        ("spx", "t2", "t1"),
    ];
    for (j, (c, s, e)) in arcs.iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("a{j}"), "type": "arc", "center": c, "start": s, "end": e}));
    }
    Value::Array(ops)
}

/// The references to the edges of `body` (solid `solid`) whose two ends
/// are at height `z` (meters).
fn edges_at(body: &Value, solid: &str, z: f64) -> Vec<String> {
    let at: std::collections::BTreeMap<&str, f64> = body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| (v["name"].as_str().unwrap(), v["point"][2].as_f64().unwrap()))
        .collect();
    body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            [&e["start"], &e["end"]]
                .iter()
                .all(|v| (at[v.as_str().unwrap()] - z).abs() < 1e-9)
        })
        .map(|e| format!("p/{solid}/{}", e["name"].as_str().unwrap()))
        .collect()
}

/// #1786 item 1 through the protocol: the squircle's tangent points
/// written to four decimals leave a kink of about 1e-5 rad at every joint,
/// which a 1 mm rim fillet takes as tangent and builds (the kernel's
/// `fillet_fixes` holds the full-size one to Pappus); at two decimals
/// (about 1e-3 rad) it is refused `uncertain`, its hint giving the kink
/// and what the fillet takes.
#[test]
fn a_rim_written_short_is_filleted_or_says_how_far_off_tangent_it_is() {
    let h = 2.0;
    for digits in [4, 2] {
        let (_dir, mut s) = project();
        add(&mut s, json!({"type": "sketch", "id": "s"}));
        must(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "s", "ops": squircle_ops(digits)}),
        );
        add(
            &mut s,
            json!({"type": "extrude", "id": "e", "sketch": "s", "extent": {"length": h}}),
        );
        let rim = edges_at(&body(&mut s, "e"), "e", h * 1e-3);
        assert_eq!(rim.len(), 8);
        add(
            &mut s,
            json!({"type": "fillet", "id": "f", "radius": 1, "edges": rim}),
        );
        if digits == 4 {
            must(&mut s, "rebuild", json!({"part": "p"}));
            continue;
        }
        let e = call(&mut s, "rebuild", json!({"part": "p"})).unwrap_err();
        let f = &e.details["parts"][0]["features"][2]["error"];
        assert_eq!(
            (f["code"].as_str(), f["details"]["reason"].as_str()),
            (Some("blend_failed"), Some("uncertain")),
            "{f}"
        );
        let hint = f["details"]["hint"].as_str().expect("a hint");
        assert!(
            hint.contains("off tangent, more than a 1 mm blend takes"),
            "{hint}"
        );
    }
}

/// Sketch `id` on the plane `z` mm above xy, with `ops`.
fn sketch_at(s: &mut Session, id: &str, z: f64, ops: Value) {
    add(
        s,
        json!({"type": "sketch", "id": id, "placement": {"origin": [0, 0, z]}}),
    );
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": id, "ops": ops}),
    );
}

/// Solid `solid`'s body as feature `f` left it, checked.
fn solid_body(s: &mut Session, f: &str, solid: &str) -> ryukei::topo::Body {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap();
    let (_, out) = r
        .features
        .iter()
        .find(|(i, _)| i.as_str() == f)
        .expect("listed");
    let out = out.as_ref().unwrap_or_else(|e| panic!("{f}: {e}"));
    let b = out
        .solid(&Id::parse(solid, "feature").unwrap())
        .expect("the solid")
        .body
        .clone();
    assert!(ryukei::check::check(&b).is_empty(), "{f}");
    b
}

/// The edges of `solid` as feature `f` left it: each one's reference and
/// its two ends in mm.
fn edge_ends(s: &mut Session, f: &str, solid: &str) -> Vec<(String, [f64; 3], [f64; 3])> {
    let b = body(s, f);
    let pt: std::collections::BTreeMap<&str, [f64; 3]> = b["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let p = [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap() * 1e3);
            (v["name"].as_str().unwrap(), p)
        })
        .collect();
    b["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let [p, q] = [&e["start"], &e["end"]].map(|v| pt[v.as_str().unwrap()]);
            (format!("p/{solid}/{}", e["name"].as_str().unwrap()), p, q)
        })
        .collect()
}

/// #1786's pedestal (part `p`, solid `sleeve`), rebuilt from the issue: the
/// outer squircle (R200 sides, R19.25 corners, 91 mm across) 38 mm tall;
/// the pocket a loft between the bore's outline offset 3 mm at the ledge
/// (z = 35) and that outline grown at a 5° draft to z = 39, past the top;
/// the bore (R193 sides, R11.26 corners) up through the bottom to z = 35;
/// the opening a box `w` mm wide from y = 30 mm and z = -1 to 22 mm; and
/// R8 on the opening's two top corners (feature `r8`). The issue's batch
/// files weren't kept, so the pocket's depth is read from "a 3 mm ledge
/// under the pocket"; it is 13 mm from the underside and changes nothing
/// there.
fn pedestal_1786(s: &mut Session, w: f64) {
    pedestal_sleeve(s);
    add(
        s,
        json!({"type": "box", "id": "opening", "operation": "cut", "targets": ["sleeve"],
               "params": {"x": w, "y": 30, "z": 23},
               "placement": {"origin": [-w / 2.0, 30, -1]}}),
    );
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let side = |p: [f64; 3]| near(p[0].abs(), w / 2.0);
    let r8: Vec<String> = edge_ends(s, "opening", "sleeve")
        .into_iter()
        .filter(|(_, p, q)| {
            side(*p) && side(*q) && near(p[2], 22.0) && near(q[2], 22.0) && near(p[0], q[0])
        })
        .map(|(r, ..)| r)
        .collect();
    assert_eq!(r8.len(), 2, "{r8:?}");
    add(
        s,
        json!({"type": "fillet", "id": "r8", "radius": 8, "edges": r8}),
    );
    must(s, "rebuild", json!({"part": "p"}));
}

/// The issue's pass on the pedestal (`w` mm wide): `feet` mm on the
/// opening's two bottom edges and 1 mm on every other convex edge, as
/// fillet groups. The edges are found by where they are: the rims at
/// z = 0 and 38, the bore's top rim at 35 (inside 39 mm of the axis; the
/// pocket's floor edge is concave), and every edge round the opening up
/// to z = 22 except the lines along y (the R8s' tangent seams).
fn pedestal_pass(s: &mut Session, w: f64, feet: f64) -> Value {
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let side = |p: [f64; 3]| near(p[0].abs(), w / 2.0);
    let reach = |p: [f64; 3]| p[0].abs().max(p[1].abs());
    let (mut big, mut one) = (Vec::new(), Vec::new());
    for (r, p, q) in edge_ends(s, "r8", "sleeve") {
        let both = |z: f64| near(p[2], z) && near(q[2], z);
        if both(0.0) && side(p) && side(q) {
            big.push(r);
            continue;
        }
        let round_the_opening = p[1] > 29.0
            && q[1] > 29.0
            && p[2] < 22.0 + 1e-6
            && q[2] < 22.0 + 1e-6
            && !(near(p[0], q[0]) && near(p[2], q[2]))
            && !both(0.0);
        if both(0.0)
            || both(38.0)
            || (both(35.0) && reach(p) < 39.0 && reach(q) < 39.0)
            || round_the_opening
        {
            one.push(r);
        }
    }
    assert_eq!((big.len(), one.len()), (2, 52));
    json!([{"radius": 1, "edges": one}, {"radius": feet, "edges": big}])
}

/// #1835 (#1786 item 3): the pedestal at W = 46, its feet at 1.5, 2 and 3
/// mm with 1 mm on every other convex edge. The bore rim's 1 mm rolls
/// along each foot's end curve on the R193 wall, whose curvature radius is
/// about the foot's, so past half of it the fillet's tube folds and its
/// face is a pipe banded between its feet (ryukei 34.A). The kernel's
/// `fillet_fixes` holds the same pass, on this builder's body, to the
/// feet's exact volume.
#[test]
fn the_pedestals_feet_past_half_the_bore_corners_build() {
    for feet in [1.5, 2.0, 3.0] {
        let (_dir, mut s) = project();
        pedestal_1786(&mut s, 46.0);
        let groups = pedestal_pass(&mut s, 46.0, feet);
        add(
            &mut s,
            json!({"type": "fillet", "id": "f", "groups": groups}),
        );
        if let Err(e) = call(&mut s, "rebuild", json!({"part": "p"})) {
            let failed = e.details["parts"][0]["features"].as_array().map(|f| {
                f.iter()
                    .filter_map(|x| x.get("error"))
                    .cloned()
                    .collect::<Vec<_>>()
            });
            panic!("{feet} mm: {failed:?}");
        }
        solid_body(&mut s, "f", "sleeve");
    }
}

/// The pedestal before its pass, as `pedestal_1786` builds it at W = 46,
/// is ryukei's `tests/data/pedestal_1835.body` byte for byte, so the
/// kernel's test of #1835 holds the part this builder makes, on every
/// platform. `UPDATE_FIXTURES=1` writes the file again.
#[test]
fn the_kernels_pedestal_is_this_builders() {
    let (_dir, mut s) = project();
    pedestal_1786(&mut s, 46.0);
    let bytes = ryukei::codec::encode_body(&solid_body(&mut s, "r8", "sleeve"));
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ryukei/tests/data/pedestal_1835.body");
    if std::env::var_os("UPDATE_FIXTURES").is_some() {
        std::fs::write(&path, &bytes).unwrap();
    }
    let committed = std::fs::read(&path).expect("the committed fixture");
    assert!(
        committed == bytes,
        "{} differs from the builder's body: rerun with UPDATE_FIXTURES=1 and review why",
        path.display()
    );
}

/// #1835 through the protocol: a cylinder of radius 10 mm cut by a plane
/// tilted 0.3 rad through z = 15 mm, so its rim is an ellipse whose least
/// curvature radius is 10 cos 0.3 = 9.553 mm. At 5 mm, past half of it,
/// the fillet is a pipe banded between its feet and builds. At 9 mm the
/// section leans past the rim's centres of curvature and is refused
/// `radius_too_large`, its hint giving the rim's least curvature radius.
#[test]
fn a_slanted_rim_is_filleted_past_half_its_curvature_or_says_how_curved_it_is() {
    let t: f64 = 0.3;
    for r in [5.0, 9.0] {
        let (_dir, mut s) = project();
        add(
            &mut s,
            json!({"type": "cylinder", "id": "c", "params": {"radius": 10, "height": 20}}),
        );
        add(
            &mut s,
            json!({"type": "box", "id": "cut", "operation": "cut", "targets": ["c"],
                   "params": {"x": 60, "y": 60, "z": 30},
                   "placement": {"origin": [-30, -30.0 * ryukei::math::cos(t), 15.0 - 30.0 * ryukei::math::sin(t)],
                                 "z": [0, -ryukei::math::sin(t), ryukei::math::cos(t)], "x": [1, 0, 0]}}),
        );
        let rim: Vec<String> = edge_ends(&mut s, "cut", "c")
            .into_iter()
            .filter(|(_, p, q)| p[2] > 10.0 && q[2] > 10.0)
            .map(|(e, ..)| e)
            .collect();
        assert_eq!(rim.len(), 1);
        add(
            &mut s,
            json!({"type": "fillet", "id": "f", "radius": r, "edges": rim}),
        );
        if r == 5.0 {
            must(&mut s, "rebuild", json!({"part": "p"}));
            solid_body(&mut s, "f", "c");
            continue;
        }
        let e = call(&mut s, "rebuild", json!({"part": "p"})).unwrap_err();
        let f = &e.details["parts"][0]["features"][2]["error"];
        assert_eq!(
            (f["code"].as_str(), f["details"]["reason"].as_str()),
            (Some("blend_failed"), Some("radius_too_large")),
            "{f}"
        );
        let hint = f["details"]["hint"].as_str().expect("a hint");
        assert!(
            hint.contains("past half this edge's least curvature radius (about 9.5"),
            "{hint}"
        );
    }
}

/// The pedestal's sleeve before its opening (part `p`, solid `sleeve`):
/// the outer squircle (R200 sides, R19.25 corners, 91 mm across) 38 mm
/// tall; the pocket a loft between the bore's outline offset 3 mm at the
/// ledge (z = 35) and that outline grown at a 5° draft to z = 39, past the
/// top; the bore (R193 sides, R11.26 corners) up through the bottom to
/// z = 35.
fn pedestal_sleeve(s: &mut Session) {
    sketch_at(s, "o", 0.0, squircle_sketch(45.5, 200.0, 19.25, None));
    add(
        s,
        json!({"type": "extrude", "id": "sleeve", "sketch": "o", "extent": {"length": 38}}),
    );
    let grown = 4.0 * ryukei::math::tan(5.0_f64.to_radians());
    sketch_at(s, "k0", 35.0, squircle_sketch(41.5, 196.0, 14.26, None));
    sketch_at(
        s,
        "k1",
        39.0,
        squircle_sketch(41.5 + grown, 196.0 + grown, 14.26 + grown, None),
    );
    add(
        s,
        json!({"type": "loft", "id": "pocket", "sections": ["k0", "k1"],
               "operation": "cut", "targets": ["sleeve"]}),
    );
    sketch_at(s, "b", -1.0, squircle_sketch(38.5, 193.0, 11.26, None));
    add(
        s,
        json!({"type": "extrude", "id": "bore", "sketch": "b", "extent": {"length": 36},
               "operation": "cut", "targets": ["sleeve"]}),
    );
}

/// #1844's pedestal: `pedestal_sleeve`, and the opening `w` mm wide cut
/// through the +y wall by a sketch on a plane facing −y (its x along x,
/// its y up z): the sides at x = ±w/2 up to the top line at z = 22 mm,
/// sharp, and the bottom corners flared on R3 arcs out to x = ±(w/2 + 3)
/// at the underside, as design 1531's `mk5.sh` cut it.
fn pedestal_1844(s: &mut Session, w: f64) {
    pedestal_sleeve(s);
    let (h, f) = (w / 2.0, w / 2.0 + 3.0);
    add(
        s,
        json!({"type": "sketch", "id": "w",
               "placement": {"origin": [0, 60, 0], "z": [0, -1, 0], "x": [1, 0, 0]}}),
    );
    must(
        s,
        "sketch.edit",
        json!({"part": "p", "sketch": "w", "ops": [
            {"op": "add", "id": "p1", "type": "point", "at": [f, -1]},
            {"op": "add", "id": "p2", "type": "point", "at": [f, 0]},
            {"op": "add", "id": "c1", "type": "point", "at": [f, 3]},
            {"op": "add", "id": "p3", "type": "point", "at": [h, 3]},
            {"op": "add", "id": "p4", "type": "point", "at": [h, 22]},
            {"op": "add", "id": "p5", "type": "point", "at": [-h, 22]},
            {"op": "add", "id": "p6", "type": "point", "at": [-h, 3]},
            {"op": "add", "id": "c2", "type": "point", "at": [-f, 3]},
            {"op": "add", "id": "p7", "type": "point", "at": [-f, 0]},
            {"op": "add", "id": "p8", "type": "point", "at": [-f, -1]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
            {"op": "add", "id": "a1", "type": "arc", "center": "c1", "start": "p3", "end": "p2"},
            {"op": "add", "id": "l2", "type": "line", "start": "p3", "end": "p4"},
            {"op": "add", "id": "l3", "type": "line", "start": "p4", "end": "p5"},
            {"op": "add", "id": "l4", "type": "line", "start": "p5", "end": "p6"},
            {"op": "add", "id": "a2", "type": "arc", "center": "c2", "start": "p7", "end": "p6"},
            {"op": "add", "id": "l5", "type": "line", "start": "p7", "end": "p8"},
            {"op": "add", "id": "l6", "type": "line", "start": "p8", "end": "p1"}
        ]}),
    );
    add(
        s,
        json!({"type": "extrude", "id": "opening", "sketch": "w", "extent": {"length": 30},
               "operation": "cut", "targets": ["sleeve"]}),
    );
    must(s, "rebuild", json!({"part": "p"}));
}

/// #1844: the pedestal at W = 50 with its opening's top corners sharp and
/// its bottom corners flared, and 1 mm on every convex edge, the opening's
/// top corners included. The edges are found by where they are: the rims
/// at z = 0 and 38, the bore's top rim at 35 (inside 39 mm of the axis),
/// and every edge round the opening up to z = 22 except the lines along y
/// (the top corners' concave edges and the flares' seams). The solved
/// flare leaves two 0.01 mm edges on the left, so 44, not the issue's 42.
/// On main the top corners' fillets were refused: a single upright's end
/// can't be capped by the top arc's circle carried on, and the strip check
/// took the top arc's far end for its near one.
#[test]
fn the_pedestals_sharp_opening_corners_take_a_uniform_pass() {
    let (_dir, mut s) = project();
    pedestal_1844(&mut s, 50.0);
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let reach = |p: [f64; 3]| p[0].abs().max(p[1].abs());
    let mut one = Vec::new();
    for (r, p, q) in edge_ends(&mut s, "opening", "sleeve") {
        let both = |z: f64| near(p[2], z) && near(q[2], z);
        let along_y = near(p[0], q[0]) && near(p[2], q[2]);
        let round_the_opening =
            p[1] > 29.0 && q[1] > 29.0 && p[2] < 22.0 + 1e-6 && q[2] < 22.0 + 1e-6;
        if !along_y
            && (both(0.0)
                || both(38.0)
                || (both(35.0) && reach(p) < 39.0 && reach(q) < 39.0)
                || round_the_opening)
        {
            one.push(r);
        }
    }
    assert_eq!(one.len(), 44, "{one:?}");
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": one}),
    );
    if let Err(e) = call(&mut s, "rebuild", json!({"part": "p"})) {
        let failed = e.details["parts"][0]["features"].as_array().map(|f| {
            f.iter()
                .filter_map(|x| x.get("error"))
                .cloned()
                .collect::<Vec<_>>()
        });
        panic!("{failed:?}");
    }
    let b = solid_body(&mut s, "f", "sleeve");
    assert_eq!(ryukei::check::check_intersections(&b), []);
}

/// ryukei 38.B (#1952): an imported part 100 m from the origin whose
/// rim's spline has two points almost together. Its fillet and its offset
/// are refused `unsupported`, not as a size too large, with a hint that
/// says how short the piece is and what to do; and doing it works: the
/// same part with that curve simplified takes the fillet, and so does the
/// rest of this one with the rim left out. A radius that really is too
/// large still says so.
#[test]
fn a_rim_with_a_sliver_says_what_to_do_instead() {
    use ryukei::geom::{Rigid, Vector3};
    let z = Vector3::new(0.0, 0.0, 1.0).normalize().unwrap();
    let moved = Rigid::translation(Vector3::new(12.5, -3.25, 100.0));
    let place = moved.then_after(&Rigid::rotation(z, 2.5));
    let files = tempfile::tempdir().unwrap();
    let imported = |gap: Option<f64>, place: &Rigid| {
        let (b, _) =
            ryukei_testkit::prisms::sliver_prism(ryukei::name::OpKey(7), 0.02, gap, place).unwrap();
        let model = ryustep::WriteModel {
            products: vec![ryustep::Product {
                id: "rim".into(),
                name: "rim".into(),
                bodies: vec![b],
                ..Default::default()
            }],
        };
        let opts = ryustep::WriteOptions {
            time_stamp: "2026-12-28T00:00:00".into(),
            ..Default::default()
        };
        let step = files.path().join("rim.step");
        std::fs::write(&step, ryustep::write(&model, &opts).unwrap()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        ryucad::server::init(dir.path(), None).unwrap();
        let mut s = Session::open(dir.path()).unwrap();
        must(
            &mut s,
            "import",
            json!({"path": step, "part": "p", "solid": true}),
        );
        // The solid, its curved top rim and an upright edge.
        let part = Id::parse("p", "part").unwrap();
        let r = s.rebuilt(&part).unwrap();
        let solid = r.features[0].0.to_string();
        let out = r.features[0].1.as_ref().unwrap();
        let b = &out.solids()[0].1.body;
        let edge = |f: &dyn Fn(&ryukei::geom::Curve, [ryukei::geom::Point3; 2]) -> bool| {
            let x = b
                .edges()
                .map(|e| b.edge(e).unwrap())
                .find(|x| {
                    let c = b.curve(x.curve).unwrap();
                    f(c, x.interval.map(|t| c.point(t)))
                })
                .unwrap();
            format!("p/{solid}/{}", x.name)
        };
        let rim = edge(&|c, [p, _]| matches!(c, ryukei::geom::Curve::Nurbs(_)) && p.z > 100.005);
        let upright = edge(&|_, [p, q]| (p.z - q.z).abs() > 0.009);
        (dir, s, solid, rim, upright)
    };
    let refusal = |s: &mut Session| {
        let e = call(s, "rebuild", json!({"part": "p"})).unwrap_err();
        e.details["parts"][0]["features"][1]["error"].clone()
    };

    let (_dir, mut s, solid, rim, upright) = imported(Some(1e-6), &place);
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 2, "edges": [rim], "propagate": false}),
    );
    let f = refusal(&mut s);
    assert_eq!(f["code"], "blend_failed", "{f}");
    assert_eq!(f["details"]["reason"], "unsupported", "{f}");
    let hint = f["details"]["hint"].as_str().expect("a hint");
    for want in [
        rim.as_str(),
        "a piece only 0.0000",
        "too short to round along at 2 mm",
        "export it again",
        "leave this edge out",
    ] {
        assert!(hint.contains(want), "{want}: {hint}");
    }
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "radius": 6}),
    );
    let f = refusal(&mut s);
    assert_eq!(f["details"]["reason"], "radius_too_large", "{f}");
    let hint = f["details"]["hint"].as_str().expect("a hint");
    assert!(hint.contains("least curvature radius"), "{hint}");
    // Left out.
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "f", "radius": 2, "edges": [upright]}),
    );
    must(&mut s, "rebuild", json!({"part": "p"}));
    // An offset outward rolls a ball along the rim.
    must(&mut s, "feature.delete", json!({"part": "p", "id": "f"}));
    add(
        &mut s,
        json!({"type": "offset", "id": "o", "target": solid, "distance": 2}),
    );
    let f = refusal(&mut s);
    assert_eq!(f["code"], "offset_failed", "{f}");
    assert_eq!(f["details"]["case"], "fill", "{f}");
    let hint = f["details"]["hint"].as_str().expect("a hint");
    for want in [
        "a piece only 0.0000",
        "at 2 mm",
        "changing the distance",
        "export it again",
    ] {
        assert!(hint.contains(want), "{want}: {hint}");
    }

    // The curve simplified.
    let (_dir, mut s, _, rim, _) = imported(None, &place);
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 2, "edges": [rim], "propagate": false}),
    );
    must(&mut s, "rebuild", json!({"part": "p"}));
    // And the offset, on the part moved but not turned: turned as well,
    // it is `Uncertain` with or without the sliver (#2193).
    let (_dir, mut s, solid, _, _) = imported(None, &moved);
    add(
        &mut s,
        json!({"type": "offset", "id": "o", "target": solid, "distance": 2}),
    );
    must(&mut s, "rebuild", json!({"part": "p"}));
}

/// The features `v` warns of as `feature_failed`, in order.
fn failed(v: &Value) -> Vec<&str> {
    v["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["code"] == "feature_failed")
        .map(|w| w["feature"].as_str().unwrap())
        .collect()
}

/// #2254: a write after which a feature no longer builds is written, and
/// says so: the feature and its reason, as `batch` says it. What failed
/// before and still does isn't said again, but for the feature written.
#[test]
fn an_edit_that_breaks_a_feature_warns_of_it() {
    let (dir, mut s) = project();
    let v = add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    assert!(v.get("warnings").is_none(), "{v}");
    let b = body(&mut s, "b");
    let e = edge(&b, "b", [0.0, 0.0, 0.01], [0.04, 0.0, 0.01]);
    let v = add(
        &mut s,
        json!({"type": "fillet", "id": "r", "radius": "3 mm", "edges": [e]}),
    );
    assert!(v.get("warnings").is_none(), "{v}");
    let edit = |s: &mut Session, id: &str, what: Value| {
        let mut p = what;
        p["part"] = json!("p");
        p["id"] = json!(id);
        must(s, "feature.edit", p)
    };

    // The feature edited.
    let v = edit(&mut s, "r", json!({"radius": "50 mm"}));
    assert_eq!(failed(&v), ["r"], "{v}");
    let w = &v["warnings"][0];
    let r = s.rebuilt(&Id::parse("p", "part").unwrap()).unwrap();
    let why = r.features[1].1.as_ref().unwrap_err();
    assert_eq!(w["part"], "p");
    assert_eq!(w["error"], json!(why));
    assert!(w["message"].as_str().unwrap().contains(&why.message), "{w}");
    // It is written as asked.
    let file = std::fs::read_to_string(dir.path().join("parts/p/features/r.json")).unwrap();
    assert!(file.contains("50 mm"), "{file}");
    // Written again and still failing: said again.
    let v = edit(&mut s, "r", json!({"radius": "60 mm"}));
    assert_eq!(failed(&v), ["r"], "{v}");
    // Another feature written, with nothing newly failing: nothing said.
    let v = edit(&mut s, "b", json!({"params": {"x": 41}}));
    assert_eq!(failed(&v), [""; 0], "{v}");
    // Mended: nothing said.
    let v = edit(&mut s, "r", json!({"radius": "3 mm"}));
    assert!(v.get("warnings").is_none(), "{v}");

    // A feature after the one edited.
    let v = edit(&mut s, "b", json!({"params": {"z": 1}}));
    assert_eq!(failed(&v), ["r"], "{v}");
    // A dry run writes nothing and says nothing of it.
    edit(&mut s, "b", json!({"params": {"z": 10}}));
    let v = edit(&mut s, "b", json!({"params": {"z": 1}, "dry_run": true}));
    assert_eq!(failed(&v), [""; 0], "{v}");
}

/// #2265: what fails only because another feature does is counted in that
/// one's warning, in an edit's answer and in a batch's.
#[test]
fn a_feature_that_breaks_the_rest_is_warned_of_once() {
    let (_dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    let b = body(&mut s, "b");
    let e = edge(&b, "b", [0.0, 0.0, 0.01], [0.04, 0.0, 0.01]);
    add(
        &mut s,
        json!({"type": "fillet", "id": "r", "radius": "1 mm", "edges": [e]}),
    );
    for i in 0..7 {
        add(
            &mut s,
            json!({"type": "box", "id": format!("c{i}"), "operation": "cut", "targets": ["b"],
                   "params": {"x": 2, "y": 2, "z": 30},
                   "placement": {"origin": [4 * i + 4, 15, -5]}}),
        );
    }
    let break_it = json!({"part": "p", "id": "r", "radius": "50 mm"});
    let mend = json!({"part": "p", "id": "r", "radius": "1 mm"});
    let edited = must(&mut s, "feature.edit", break_it.clone());
    must(&mut s, "feature.edit", mend);
    let ops = json!([{"method": "feature.edit", "params": break_it}]);
    let batched = must(&mut s, "batch", json!({"ops": ops}));
    assert_eq!(batched["rebuild"]["failed"], 8, "{batched}");
    for (v, written) in [(edited, "edit"), (batched, "batch")] {
        assert_eq!(failed(&v), ["r"], "{v}");
        let w = &v["warnings"][0];
        assert_eq!(w["error"]["code"], "blend_failed", "{w}");
        assert_eq!(
            w["dependents"],
            json!({"count": 7, "first": ["c0", "c1", "c2", "c3", "c4"]})
        );
        let text = w["message"].as_str().unwrap();
        let end =
            format!("(the {written} is written); 7 more fail because of it: c0, c1, c2, c3, c4, …");
        assert!(text.ends_with(&end), "{text}");
    }
}

/// Two cuts, each broken itself, the second reading the first: mending the
/// first says what is wrong with the second, and counts what reads it, in
/// an edit's answer and in a batch's.
#[test]
fn mending_the_first_cause_names_the_next() {
    for batch in [false, true] {
        let (_dir, mut s) = project();
        add(
            &mut s,
            json!({"type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
        );
        for (i, id) in ["c1", "c2", "c3"].into_iter().enumerate() {
            add(
                &mut s,
                json!({"type": "box", "id": id, "operation": "cut", "targets": ["b"],
                       "params": {"x": 2, "y": 2, "z": 30},
                       "placement": {"origin": [8 * i + 4, 15, -5]}}),
            );
        }
        let mut size = |id: &str, mm: f64| {
            let edit = json!({"part": "p", "id": id, "params": {"x": mm, "y": mm, "z": 30},
                              "placement": {"origin": [-mm / 2.0, -mm / 2.0, -5]}});
            match batch {
                false => must(&mut s, "feature.edit", edit),
                true => {
                    let ops = json!([{"method": "feature.edit", "params": edit}]);
                    must(&mut s, "batch", json!({"ops": ops}))
                }
            }
        };
        let v = size("c1", 500.0);
        assert_eq!(failed(&v), ["c1"], "{v}");
        assert_eq!(v["warnings"][0]["dependents"]["count"], 2, "{v}");
        let v = size("c2", 500.0);
        let said = if batch { ["c1"] } else { ["c2"] };
        assert_eq!(failed(&v), said, "{v}");
        let v = size("c1", 4.0);
        assert_eq!(failed(&v), ["c2"], "batch {batch}: {v}");
        let w = &v["warnings"][0];
        assert_ne!(w["error"]["code"], "dependency_failed", "{w}");
        assert_eq!(w["dependents"], json!({"count": 1, "first": ["c3"]}), "{w}");
        let v = size("c2", 4.0);
        assert!(failed(&v).is_empty(), "{v}");
    }
}

#[test]
fn an_add_that_doesnt_build_warns_and_a_batch_says_it_once() {
    let (_dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    let b = body(&mut s, "b");
    let e = edge(&b, "b", [0.0, 0.0, 0.01], [0.04, 0.0, 0.01]);
    let bad = |id: &str| json!({"part": "p", "type": "fillet", "id": id, "radius": "50 mm", "edges": [e.clone()]});
    let v = must(&mut s, "feature.add", bad("r"));
    assert_eq!(failed(&v), ["r"], "{v}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "r"}));

    let ops = json!([
        {"method": "feature.add", "params": bad("r")},
        {"method": "feature.edit", "params": {"part": "p", "id": "r", "radius": "60 mm"}},
    ]);
    let v = must(&mut s, "batch", json!({"ops": ops}));
    assert_eq!(failed(&v), ["r"], "{v}");
    for op in v["ops"].as_array().unwrap() {
        assert!(op["result"].get("warnings").is_none(), "{op}");
    }
    // Asked not to rebuild, a batch doesn't.
    must(&mut s, "feature.delete", json!({"part": "p", "id": "r"}));
    let v = must(&mut s, "batch", json!({"ops": ops, "rebuild": false}));
    assert!(v.get("warnings").is_none(), "{v}");
}
