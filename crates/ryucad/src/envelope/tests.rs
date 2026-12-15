//! `ryucad envelope` (ryueda 9.C) on a 32 × 26 × 1.6 mm plate.

use super::*;
use crate::sketch::tests::face_along;
use crate::testing::{call, fresh};

/// Part `plate`: box `b` 32 × 26 × 1.6 mm; its body in `inspect`.
fn plate() -> (tempfile::TempDir, Session) {
    let (dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "plate"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "box", "id": "b", "params": {"x": 32, "y": 26, "z": 1.6}}),
    )
    .unwrap();
    (dir, s)
}

fn body(s: &mut Session, feature: &str) -> Value {
    call(s, "inspect", json!({"part": "plate", "feature": feature})).unwrap()["bodies"][0].clone()
}

fn top(s: &mut Session, feature: &str) -> String {
    format!("plate/b/{}", face_along(&body(s, feature), [0.0, 0.0, 1.0]))
}

fn ask(face: String, keepouts: &[&str]) -> Ask {
    Ask {
        part: "plate".into(),
        face,
        keepouts: keepouts.iter().map(|k| (*k).to_owned()).collect(),
        ..Ask::default()
    }
}

/// A sketch `id` on the plate's top at z = 1.6 mm, holding `ops`.
fn sketch_on_top(s: &mut Session, id: &str, ops: Value) {
    call(
        s,
        "feature.add",
        json!({"part": "plate", "type": "sketch", "id": id,
               "placement": {"origin": [0, 0, 1.6], "x": [1, 0, 0], "z": [0, 0, 1]}}),
    )
    .unwrap();
    call(
        s,
        "sketch.edit",
        json!({"part": "plate", "sketch": id, "ops": ops}),
    )
    .unwrap();
}

fn rect_ops(x: f64, y: f64, w: f64, h: f64) -> Value {
    json!([
        {"op": "add", "id": "p1", "type": "point", "at": [x, y]},
        {"op": "add", "id": "p2", "type": "point", "at": [x + w, y]},
        {"op": "add", "id": "p3", "type": "point", "at": [x + w, y + h]},
        {"op": "add", "id": "p4", "type": "point", "at": [x, y + h]},
        {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"},
        {"op": "add", "id": "l2", "type": "line", "start": "p2", "end": "p3"},
        {"op": "add", "id": "l3", "type": "line", "start": "p3", "end": "p4"},
        {"op": "add", "id": "l4", "type": "line", "start": "p4", "end": "p1"},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "fix", "a": "p2"},
        {"op": "add", "type": "fix", "a": "p3"},
        {"op": "add", "type": "fix", "a": "p4"}
    ])
}

#[test]
fn a_plates_top_is_its_outline_in_its_own_frame() {
    let (_dir, mut s) = plate();
    let face = top(&mut s, "b");
    let (d, w) = document(&mut s, &ask(face, &[])).unwrap();
    assert!(w.is_empty());
    let c = &d.outline.contour;
    assert_eq!(c.start, [0, 0]);
    assert_eq!(c.edges.len(), 4);
    assert!(c.edges.iter().all(|e| matches!(e, Edge::Line { .. })));
    assert!(area(c) > 0.0, "counterclockwise");
    assert!(d.cutouts.is_empty() && d.circles.is_empty());
    assert_eq!(d.frame.origin_nm, [0, 0, 1_600_000]);
    assert_eq!(d.frame.rotation_q30, [1 << 30, 0, 0, 0]);
    // The outline keeps its ID when the plate grows.
    call(
        &mut s,
        "feature.edit",
        json!({"part": "plate", "id": "b", "params": {"x": 40}}),
    )
    .unwrap();
    let face = top(&mut s, "b");
    let (again, _) = document(&mut s, &ask(face, &[])).unwrap();
    assert_eq!(again.outline.id, d.outline.id);
}

#[test]
fn the_bottom_face_looks_down() {
    let (_dir, mut s) = plate();
    let face = format!(
        "plate/b/{}",
        face_along(&body(&mut s, "b"), [0.0, 0.0, -1.0])
    );
    let (d, _) = document(&mut s, &ask(face, &[])).unwrap();
    let back = ryu_mcad::frame_pose(&d.frame);
    assert_eq!([back.r[0][2], back.r[1][2], back.r[2][2]], [0.0, 0.0, -1.0]);
}

#[test]
fn a_curved_face_is_not_an_envelope() {
    let (_dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "plate"})).unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "cylinder", "id": "c", "params": {"radius": 5, "height": 2}}),
    )
    .unwrap();
    let b = body(&mut s, "c");
    let side = b["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .unwrap()["name"]
        .as_str()
        .unwrap()
        .to_owned();
    let mut a = ask(format!("plate/c/{side}"), &[]);
    a.part = "plate".into();
    let e = document(&mut s, &a).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeFaceNotPlanar, "{e:?}");
    assert_eq!(e.details["surface"], "cylinder");
}

#[test]
fn round_holes_are_circles_and_others_cutouts() {
    let (_dir, mut s) = plate();
    sketch_on_top(
        &mut s,
        "holes",
        json!([
            {"op": "add", "id": "p1", "type": "point", "at": [3.5, 3.5]},
            {"op": "add", "id": "p2", "type": "point", "at": [28.5, 3.5]},
            {"op": "add", "id": "p3", "type": "point", "at": [28.5, 22.5]},
            {"op": "add", "id": "p4", "type": "point", "at": [3.5, 22.5]},
            {"op": "add", "type": "fix", "a": "p1"},
            {"op": "add", "type": "fix", "a": "p2"},
            {"op": "add", "type": "fix", "a": "p3"},
            {"op": "add", "type": "fix", "a": "p4"}
        ]),
    );
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "hole", "id": "h", "sketch": "holes",
               "points": ["p1", "p2", "p3", "p4"], "diameter": 3.2, "depth": "through_all"}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "box", "id": "cut",
               "params": {"x": 6, "y": 4, "z": 10}, "operation": "cut", "targets": ["b"],
               "placement": {"origin": [12, 10, -1]}}),
    )
    .unwrap();
    let face = top(&mut s, "cut");
    let (d, _) = document(&mut s, &ask(face, &[])).unwrap();
    assert_eq!(d.circles.len(), 4, "{:?}", d.circles);
    assert!(d.circles.iter().all(|c| c.diameter_nm == 3_200_000));
    let mut at: Vec<[i64; 2]> = d.circles.iter().map(|c| c.at).collect();
    at.sort();
    assert_eq!(
        at,
        [
            [3_500_000, 3_500_000],
            [3_500_000, 22_500_000],
            [28_500_000, 3_500_000],
            [28_500_000, 22_500_000]
        ]
    );
    assert_eq!(d.cutouts.len(), 1, "the slot");
    assert_eq!(d.cutouts[0].contour.edges.len(), 4);
    assert_eq!(
        d.thickness_nm,
        Some(1_600_000),
        "through holes keep it a slab"
    );
}

#[test]
fn keepout_sketches_keep_out_on_their_side_to_their_height() {
    let (_dir, mut s) = plate();
    sketch_on_top(&mut s, "lid", rect_ops(13.0, 11.0, 6.0, 4.0));
    let face = top(&mut s, "b");
    let (d, _) = document(&mut s, &ask(face.clone(), &["lid"])).unwrap();
    assert_eq!(d.keepouts.len(), 1);
    let k = &d.keepouts[0];
    assert_eq!(k.side, Sides::Both, "both when unsaid (question 1655)");
    assert_eq!(k.max_height_nm, None);
    assert_eq!(k.contour.start, [13_000_000, 11_000_000]);
    let (d2, _) = document(&mut s, &ask(face.clone(), &["lid:top@2mm"])).unwrap();
    assert_eq!(d2.keepouts[0].side, Sides::Top);
    assert_eq!(d2.keepouts[0].max_height_nm, Some(2_000_000));
    assert_eq!(d2.keepouts[0].id, k.id, "the same profile, the same ID");
    let (d3, _) = document(&mut s, &ask(face.clone(), &["lid@0"])).unwrap();
    assert_eq!(d3.keepouts[0].max_height_nm, Some(0));
    let e = document(&mut s, &ask(face, &["lid:left"])).unwrap_err();
    assert_eq!(e.code, Code::InvalidParam);
}

#[test]
fn a_tilted_sketch_is_refused_and_an_open_one_warned() {
    let (_dir, mut s) = plate();
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "sketch", "id": "tilt",
               "placement": {"origin": [0, 0, 1.6], "x": [1, 0, 0],
                             "z": [0, 0.17364817766693033, 0.984807753012208]}}),
    )
    .unwrap();
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "plate", "sketch": "tilt", "ops": rect_ops(1.0, 1.0, 2.0, 2.0)}),
    )
    .unwrap();
    let face = top(&mut s, "b");
    let e = document(&mut s, &ask(face.clone(), &["tilt"])).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeSketchNotParallel, "{e:?}");
    assert!((e.details["angle_deg"].as_f64().unwrap() - 10.0).abs() < 1e-3);
    sketch_on_top(
        &mut s,
        "open",
        json!([
            {"op": "add", "id": "p1", "type": "point", "at": [1, 1]},
            {"op": "add", "id": "p2", "type": "point", "at": [5, 1]},
            {"op": "add", "id": "l1", "type": "line", "start": "p1", "end": "p2"}
        ]),
    );
    let (d, w) = document(&mut s, &ask(face, &["open"])).unwrap();
    assert!(d.keepouts.is_empty());
    assert_eq!(w[0]["code"], "envelope_keepout_open");
}

#[test]
fn again_makes_it_again_and_check_says_what_moved() {
    let (dir, mut s) = plate();
    sketch_on_top(&mut s, "lid", rect_ops(13.0, 11.0, 6.0, 4.0));
    let face = top(&mut s, "b");
    let v = run(&mut s, Some(ask(face, &["lid:top@2mm"])), None, None).unwrap();
    assert_eq!(v["file_name"], "plate.envelope.json");
    let path = dir.path().join("e.json");
    std::fs::write(&path, v["document"].as_str().unwrap()).unwrap();
    let p = path.to_string_lossy().into_owned();
    let again = run(&mut s, None, Some(&p), None).unwrap();
    assert_eq!(again["document"], v["document"]);
    assert_eq!(run(&mut s, None, None, Some(&p)).unwrap()["current"], true);
    call(
        &mut s,
        "feature.edit",
        json!({"part": "plate", "id": "b", "params": {"y": 30}}),
    )
    .unwrap();
    let e = run(&mut s, None, None, Some(&p)).unwrap_err();
    assert_eq!(e.code, Code::EnvelopeStale, "{e:?}");
    assert!(
        e.details["differs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d.as_str().unwrap().starts_with("/outline/")),
        "{e:?}"
    );
}

#[test]
fn a_rounded_corner_is_an_arc_through_its_middle() {
    use crate::sketch::tests::{edge_between, vertex_at};
    let (_dir, mut s) = plate();
    let b = body(&mut s, "b");
    let (lo, hi) = (
        vertex_at(&b, [0.032, 0.026, 0.0]),
        vertex_at(&b, [0.032, 0.026, 0.0016]),
    );
    let edge = edge_between(&b, &lo, &hi);
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "fillet", "id": "round", "radius": 2,
               "edges": [format!("plate/b/{edge}")]}),
    )
    .unwrap();
    let face = top(&mut s, "round");
    let (d, _) = document(&mut s, &ask(face, &[])).unwrap();
    let arcs: Vec<_> = d
        .outline
        .contour
        .edges
        .iter()
        .filter_map(|e| match e {
            Edge::Arc { mid, .. } => Some(*mid),
            _ => None,
        })
        .collect();
    assert_eq!(arcs.len(), 1, "{:?}", d.outline.contour);
    // The quarter circle's middle: 2 mm in from the corner along 45°.
    let r = 2_000_000.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let want = [32_000_000 - r.round() as i64, 26_000_000 - r.round() as i64];
    assert!(
        (arcs[0][0] - want[0]).abs() <= 1 && (arcs[0][1] - want[1]).abs() <= 1,
        "{arcs:?}"
    );
    assert!(d.outline.approximate_nm.is_none());
    assert_eq!(
        d.thickness_nm,
        Some(1_600_000),
        "a rounded corner is a wall"
    );
}

#[test]
fn a_curve_that_is_neither_line_nor_circle_flattens_within_a_micrometre() {
    use ryukei::geom::{Ellipse, Frame, Point3, Vector3};
    let frame = Frame::new(
        Point3::ORIGIN,
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let c = Curve::Ellipse(Ellipse::new(frame, 0.02, 0.008).unwrap());
    let (t0, t1) = (0.0, std::f64::consts::PI);
    let mut ts = Vec::new();
    flatten(&c, t0, t1, 0, &mut ts);
    assert_eq!(*ts.last().unwrap(), t1);
    assert!(ts.len() > 8, "{}", ts.len());
    // Every line stays within 1 µm of the curve, sampled finely.
    let mut a = t0;
    for &b in &ts {
        let (p, q) = (c.point(a), c.point(b));
        for k in 1..16 {
            let t = a + (b - a) * k as f64 / 16.0;
            let x = c.point(t);
            let d = q - p;
            let along = ((x - p).dot(d) / d.dot(d)).clamp(0.0, 1.0);
            let near = p + d * along;
            assert!(
                (x - near).length() <= 1.05e-6,
                "{t}: {}",
                (x - near).length()
            );
        }
        a = b;
    }
}

#[test]
fn a_slab_writes_its_thickness() {
    let (_dir, mut s) = plate();
    let face = top(&mut s, "b");
    let (d, w) = document(&mut s, &ask(face, &[])).unwrap();
    assert!(w.is_empty(), "{w:?}");
    assert_eq!(d.thickness_nm, Some(1_600_000));
    assert!(env::to_text(&d).contains("\"format\": 2"));
}

#[test]
fn a_pocket_leaves_no_thickness_and_warns() {
    let (_dir, mut s) = plate();
    call(
        &mut s,
        "feature.add",
        json!({"part": "plate", "type": "box", "id": "pocket",
               "params": {"x": 4, "y": 4, "z": 1}, "operation": "cut", "targets": ["b"],
               "placement": {"origin": [10, 10, 0.8]}}),
    )
    .unwrap();
    let face = top(&mut s, "pocket");
    let (d, w) = document(&mut s, &ask(face.clone(), &[])).unwrap();
    assert_eq!(d.thickness_nm, None);
    assert!(env::to_text(&d).contains("\"format\": 1"));
    assert_eq!(w.len(), 1, "{w:?}");
    assert_eq!(w[0]["code"], "envelope_thickness_unknown");
    assert_eq!(w[0]["reason"], "not_prismatic");
    assert_eq!(w[0]["face"], face);
}

#[test]
fn the_bottom_face_has_the_same_thickness() {
    let (_dir, mut s) = plate();
    let bottom = format!(
        "plate/b/{}",
        face_along(&body(&mut s, "b"), [0.0, 0.0, -1.0])
    );
    let (d, _) = document(&mut s, &ask(bottom, &[])).unwrap();
    assert_eq!(d.thickness_nm, Some(1_600_000));
}
