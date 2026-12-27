//! Holes against exact volumes, through the protocol: a plate drilled
//! with every form and bottom, blind, through all and up to a face, from
//! a sketch on its top face. Every result passes the kernel's checks, and
//! `ryucad check` finds nothing wrong.

mod common;

use common::{call, must};
use core::f64::consts::PI;
use ryucad::doc::id::Id;
use ryucad::session::Session;
use serde_json::{Value, json};

/// Part `p`: a plate `b` 40 × 30 × 10 mm and a sketch `s` on its top face
/// with a fixed point at each of `points` (mm).
fn plate(points: &[[f64; 2]]) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let top = face(&body, 1.0);
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "s", "face": format!("p/b/{top}")}),
    );
    let mut ops = Vec::new();
    for (i, at) in points.iter().enumerate() {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": ops}),
    );
    (dir, s)
}

/// The name of `body`'s planar face whose outward normal is `z` along
/// the z axis.
fn face(body: &Value, z: f64) -> String {
    body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| {
            let sign = if f["reversed"] == true { -1.0 } else { 1.0 };
            f["surface"]["type"] == "plane"
                && f["surface"]["frame"]["z"][2].as_f64().unwrap() * sign == z
        })
        .map(|f| f["name"].as_str().unwrap().to_owned())
        .unwrap()
}

/// Solid `b` as the part shows it: its volume in mm³ from a fine mesh,
/// after the kernel's checks, the self-intersection check among them.
fn volume(s: &mut Session) -> f64 {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap().clone();
    assert_eq!(r.failed(), 0, "{:?}", r.features);
    let (_, last) = r.features.last().unwrap();
    let b = last
        .as_ref()
        .unwrap()
        .solid(&Id::parse("b", "feature").unwrap())
        .unwrap();
    assert!(ryukei::check::check(&b.body).is_empty());
    assert_eq!(ryukei::check::check_intersections(&b.body), []);
    let m = ryukei::mesh::tessellate(&b.body, &ryukei::mesh::MeshParams::new(2e-6, 0.1)).unwrap();
    assert!(m.faults.is_empty(), "{:?}", m.faults);
    ryukei_testkit::mesh::volume_and_area(&m).0 * 1e9
}

fn near(got: f64, want: f64) {
    assert!((got - want).abs() < 2e-4 * want, "{got} mm³ != {want} mm³");
}

#[test]
fn every_form_against_its_volume() {
    let (_dir, mut s) = plate(&[
        [8.0, 8.0],
        [20.0, 8.0],
        [32.0, 8.0],
        [8.0, 22.0],
        [20.0, 22.0],
    ]);
    let plate = 40.0 * 30.0 * 10.0;
    let add = |s: &mut Session, f: Value| {
        let mut f = f;
        f["part"] = json!("p");
        f["type"] = json!("hole");
        f["sketch"] = json!("s");
        must(s, "feature.add", f)
    };
    // A blind hole with a drill point: a cylinder and a cone.
    add(
        &mut s,
        json!({"id": "a", "points": ["p1"], "diameter": 4, "depth": {"blind": 6},
               "bottom": {"drill": "118 deg"}}),
    );
    let tip = 2.0 / ryukei::math::tan(59f64.to_radians());
    let mut removed = PI * 4.0 * 6.0 + PI * 4.0 * tip / 3.0;
    near(volume(&mut s), plate - removed);
    // Counterbored through the plate: two cylinders.
    add(
        &mut s,
        json!({"id": "c", "points": ["p2"], "form": "counterbore", "diameter": 6.6,
               "counterbore": {"diameter": 11, "depth": 6.8}, "depth": "through_all"}),
    );
    removed += PI * 5.5 * 5.5 * 6.8 + PI * 3.3 * 3.3 * 3.2;
    near(volume(&mut s), plate - removed);
    // Countersunk at 90 deg: a frustum, then the bore.
    add(
        &mut s,
        json!({"id": "k", "points": ["p3"], "form": "countersink", "diameter": 4,
               "countersink": {"diameter": 8, "angle": 90}, "depth": {"blind": 8}}),
    );
    removed += PI * 2.0 * (16.0 + 8.0 + 4.0) / 3.0 + PI * 4.0 * 6.0;
    near(volume(&mut s), plate - removed);
    // Up to the plate's bottom face, 2 mm short, at two points at once.
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let bottom = format!("p/b/{}", face(&body, -1.0));
    add(
        &mut s,
        json!({"id": "u", "points": ["p4", "p5"], "diameter": 3,
               "depth": {"up_to": {"target": bottom, "offset": "-2 mm"}}}),
    );
    removed += 2.0 * PI * 2.25 * 8.0;
    near(volume(&mut s), plate - removed);
    let v = call(&mut s, "check", json!({"part": "p"}));
    assert!(v.is_ok(), "{v:?}");
}

/// Made-up house fastener values, as the PDM fixtures have them; no
/// thread entries, so built-in threads keep ryucad's drills.
fn house_fasteners() -> Value {
    json!({
        "format": 1, "kind": "ryucad.hole_standards",
        "fasteners": {
            "house_cap": {"M5": {"clearance": {"close": "5.4 mm", "normal": "5.6 mm",
                                               "loose": "6.1 mm"},
                                 "counterbore": {"diameter": "9.7 mm", "depth": "5.3 mm"}}},
            "house_flat": {"M5": {"clearance": {"normal": "5.6 mm"},
                                  "countersink": {"diameter": "10.6 mm", "angle": "90 deg"}}}
        }
    })
}

/// #1518: an ISO 10642 countersunk hole and an ISO 4762 counterbored one
/// built from common-practice values, in a project with no
/// `hole_standards.json`.
#[test]
fn common_practice_fastener_holes_against_their_volumes() {
    let (dir, mut s) = plate(&[[8.0, 8.0], [20.0, 15.0]]);
    assert!(!dir.path().join("hole_standards.json").exists());
    let plate = 40.0 * 30.0 * 10.0;
    let k = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "id": "k", "points": ["p1"],
               "spec": "CSK ISO10642 M5 THRU"}),
    );
    let sizes = &k["feature"]["sizes"];
    assert_eq!(sizes["drill"]["source"], "common_practice", "{k}");
    assert!(
        sizes["drill"]["note"]
            .as_str()
            .unwrap()
            .contains("not from the standard")
    );
    // A 5.5 mm bore under an 11.5 mm 90° countersink 3 mm deep.
    let mut removed =
        PI * 3.0 / 3.0 * (5.75 * 5.75 + 5.75 * 2.75 + 2.75 * 2.75) + PI * 2.75 * 2.75 * 7.0;
    near(volume(&mut s), plate - removed);
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "id": "c", "points": ["p2"],
               "spec": "CBORE ISO4762 M5 THRU"}),
    );
    // A 5.5 mm bore under a 9.5 × 5.4 mm counterbore.
    removed += PI * 4.75 * 4.75 * 5.4 + PI * 2.75 * 2.75 * 4.6;
    near(volume(&mut s), plate - removed);
}

#[test]
fn tapped_fastener_and_fitted_holes_against_their_volumes() {
    let (dir, mut s) = plate(&[[8.0, 8.0], [20.0, 15.0], [32.0, 22.0]]);
    let plate = 40.0 * 30.0 * 10.0;
    let add = |s: &mut Session, id: &str, point: &str, spec: &str| {
        must(
            s,
            "feature.add",
            json!({"part": "p", "type": "hole", "sketch": "s", "id": id, "points": [point],
                   "spec": spec}),
        )
    };
    // M8 tapped 6 deep in an 8 mm drill with a 118° point, in the 10 mm
    // plate: the rule's 6.8 mm drill, a cylinder and a cone.
    let a = add(&mut s, "a", "p1", "M8x1.25-6H 6 DEEP, DRILL 8 DEEP 118DEG");
    assert_eq!(a["feature"]["sizes"]["drill"]["value"], "6.8 mm", "{a}");
    let tip = 3.4 / ryukei::math::tan(59f64.to_radians());
    let mut removed = PI * 3.4 * 3.4 * 8.0 + PI * 3.4 * 3.4 * tip / 3.0;
    near(volume(&mut s), plate - removed);
    // A house cap screw's clearance, counterbored, from the project's
    // table: a 5.6 mm bore under a 9.7 × 5.3 mm counterbore.
    ryucad::doc::project::write_json(&dir.path().join("hole_standards.json"), &house_fasteners())
        .unwrap();
    s.refresh().unwrap();
    add(&mut s, "c", "p2", "CBORE HOUSE_CAP M5 THRU");
    removed += PI * 4.85 * 4.85 * 5.3 + PI * 2.8 * 2.8 * 4.7;
    near(volume(&mut s), plate - removed);
    // A fitted bore is built at its nominal size.
    add(&mut s, "f", "p3", "DIA 6 H7 THRU");
    removed += PI * 3.0 * 3.0 * 10.0;
    near(volume(&mut s), plate - removed);
    let v = call(&mut s, "check", json!({"part": "p"}));
    assert!(v.is_ok(), "{v:?}");
}

#[test]
fn resizing_a_hole_renames_nothing() {
    let (_dir, mut s) = plate(&[[10.0, 10.0]]);
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "h", "sketch": "s", "diameter": 4,
               "form": "counterbore", "counterbore": {"diameter": 8, "depth": 3},
               "depth": {"blind": 6}}),
    );
    let names = |s: &mut Session| {
        let v = must(s, "inspect", json!({"part": "p"}));
        let mut n: Vec<String> = ["faces", "edges", "vertices"]
            .iter()
            .flat_map(|k| v["bodies"][0][k].as_array().unwrap().clone())
            .map(|e| e["name"].as_str().unwrap().to_owned())
            .collect();
        n.sort();
        n
    };
    let before = names(&mut s);
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "diameter": 5, "counterbore": {"diameter": 9, "depth": 2},
               "depth": {"blind": 7}}),
    );
    assert_eq!(names(&mut s), before);
}

/// ryucad 28.B's forms, depths and bottoms through a spec, against exact
/// volumes, each body passing the kernel's checks and meshing clean.
#[test]
fn new_forms_through_their_specs() {
    let (_dir, mut s) = plate(&[
        [8.0, 8.0],
        [20.0, 8.0],
        [32.0, 8.0],
        [8.0, 22.0],
        [20.0, 22.0],
    ]);
    let plate = 40.0 * 30.0 * 10.0;
    let add = |s: &mut Session, id: &str, point: &str, spec: &str| {
        must(
            s,
            "feature.add",
            json!({"part": "p", "type": "hole", "id": id, "sketch": "s",
                   "points": [point], "spec": spec}),
        )
    };
    let t59 = ryukei::math::tan(59f64.to_radians());
    let frustum = |a: f64, b: f64, h: f64| PI * h * (a * a + a * b + b * b) / 3.0;
    // A counterdrill: 9 mm to 3 mm, its 118 deg floor to the bore, through.
    add(&mut s, "cd", "p1", "DIA 5 THRU, CDRILL 9 3 DEEP");
    let floor = 2.0 / t59;
    let mut removed =
        PI * 20.25 * 3.0 + frustum(4.5, 2.5, floor) + PI * 6.25 * (10.0 - 3.0 - floor);
    near(volume(&mut s), plate - removed);
    // A near chamfer, 7 mm at 90 deg, on a through 5 mm bore.
    add(&mut s, "nc", "p2", "DIA 5 THRU, NEAR 7");
    removed += frustum(3.5, 2.5, 1.0) + PI * 6.25 * 9.0;
    near(volume(&mut s), plate - removed);
    // 6 mm to the tip of a 118 deg point.
    add(&mut s, "tp", "p3", "DIA 4 6 DEEP TIP 118DEG");
    let point = 2.0 / t59;
    removed += PI * 4.0 * (6.0 - point) + PI * 4.0 * point / 3.0;
    near(volume(&mut s), plate - removed);
    // 5 mm to a ball's shoulder, then the half sphere.
    add(&mut s, "bl", "p4", "DIA 4 5 DEEP BALL");
    removed += PI * 4.0 * 5.0 + 2.0 / 3.0 * PI * 8.0;
    near(volume(&mut s), plate - removed);
    // A far countersink where the through bore leaves the plate's bottom.
    add(&mut s, "fc", "p5", "DIA 4 THRU, FAR CSK 8 90DEG");
    removed += PI * 4.0 * 8.0 + frustum(4.0, 2.0, 2.0);
    near(volume(&mut s), plate - removed);
    let v = must(&mut s, "holes.list", json!({"part": "p"}));
    let specs: Vec<&str> = v["holes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["spec"].as_str().unwrap())
        .collect();
    assert_eq!(
        specs,
        [
            "DIA 5 THRU, CDRILL 9 3 DEEP",
            "DIA 5 THRU, NEAR 7",
            "DIA 4 6 DEEP TIP 118DEG",
            "DIA 4 5 DEEP BALL",
            "DIA 4 THRU, FAR CSK 8 90DEG",
        ]
    );
}

/// #808: a mirror joined into its own solid lists its copies of the
/// holes it mirrors.
#[test]
fn a_mirror_joined_into_its_solid_lists_its_copies() {
    let (_dir, mut s) = plate(&[[8.0, 8.0]]);
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
               "spec": "DIA 4 THRU"}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "mirror", "id": "m", "solid": "b", "plane": "yz"}),
    );
    let v = must(&mut s, "holes.list", json!({"part": "p"}));
    let refs: Vec<&str> = v["holes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["p/h/p1", "p/m/h/p1"]);
}

/// Adding a near chamfer or a far side renames no face that was there:
/// only the new segments' faces are new.
#[test]
fn a_near_chamfer_or_a_far_side_renames_nothing_that_was_there() {
    let (_dir, mut s) = plate(&[[10.0, 10.0]]);
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "h", "sketch": "s", "diameter": 4,
               "depth": "through_all"}),
    );
    let faces = |s: &mut Session| -> std::collections::BTreeSet<String> {
        let v = must(s, "inspect", json!({"part": "p"}));
        v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let before = faces(&mut s);
    for (k, x) in [
        ("near", json!({"diameter": "6 mm"})),
        (
            "far",
            json!({"counterbore": {"diameter": "7 mm", "depth": "1 mm"}}),
        ),
    ] {
        must(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "h", k: x}),
        );
        let after = faces(&mut s);
        assert!(before.is_subset(&after), "{k}: {before:?} -> {after:?}");
        assert!(after.len() > before.len(), "{k} adds its faces");
    }
}

/// The plate's straight edges on its top face, as references, with their
/// ends' points.
fn top_edges(s: &mut Session) -> Vec<(String, [f64; 3], [f64; 3])> {
    let body = must(s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let at = |name: &Value| -> [f64; 3] {
        let v = body["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == *name)
            .unwrap();
        [0, 1, 2].map(|k| v["point"][k].as_f64().unwrap())
    };
    body["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                format!("p/b/{}", e["name"].as_str().unwrap()),
                at(&e["start"]),
                at(&e["end"]),
            )
        })
        .filter(|(_, a, b)| a[2] == 0.01 && b[2] == 0.01)
        .collect()
}

#[test]
fn every_placement_against_its_volume() {
    let (_dir, mut s) = plate(&[]);
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let top = format!("p/b/{}", face(&body, 1.0));
    let plate = 40.0 * 30.0 * 10.0;
    let mut removed = 0.0;
    // At a datum point on the top: blind, flush.
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "point", "id": "q",
               "by": "coordinates", "coordinates": ["8 mm", "8 mm", "10 mm"]}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "a",
               "diameter": 4, "depth": {"blind": 6}, "places": {"a": {"at": "p/q"}}}),
    );
    removed += PI * 4.0 * 6.0;
    near(volume(&mut s), plate - removed);
    // From the edges along x = 0 and y = 0: 30 mm and 20 mm in.
    let edges = top_edges(&mut s);
    let along_y = edges
        .iter()
        .find(|e| e.1[0] == 0.0 && e.2[0] == 0.0)
        .unwrap()
        .0
        .clone();
    let along_x = edges
        .iter()
        .find(|e| e.1[1] == 0.0 && e.2[1] == 0.0)
        .unwrap()
        .0
        .clone();
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "e",
               "diameter": 3, "depth": "through_all",
               "places": {"a": {"face": top, "from": [{"edge": along_y, "distance": 30},
                                                     {"edge": along_x, "distance": 20}]}}}),
    );
    removed += PI * 2.25 * 10.0;
    near(volume(&mut s), plate - removed);
    // Coaxial with hole e's bore, from its top rim: counterbored 1 mm deep.
    let rows = must(&mut s, "holes.list", json!({"part": "p"}));
    let wall = rows["holes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["ref"] == "p/e/a")
        .unwrap()["faces"]["wall"]
        .clone();
    // One face is written as its reference, several as a list.
    let wall = wall
        .as_str()
        .or_else(|| wall[0].as_str())
        .unwrap()
        .to_owned();
    let cb = |reverse: bool| {
        json!({"part": "p", "type": "hole", "id": "cb",
               "form": "counterbore", "diameter": 3, "counterbore": {"diameter": 6, "depth": 1},
               "depth": {"blind": 2}, "places": {"a": {"coaxial": wall, "reverse": reverse}}})
    };
    // The bore's frame may run either way: the one that drills down from
    // the top rim removes the counterbore's ring at the top.
    must(&mut s, "feature.add", cb(true));
    let v = volume(&mut s);
    let want = plate - removed - PI * (9.0 - 2.25) * 1.0;
    if (v - want).abs() >= 2e-4 * want {
        must(
            &mut s,
            "feature.edit",
            json!({"part": "p", "id": "cb", "places": {"a": {"coaxial": wall}}}),
        );
    }
    removed += PI * (9.0 - 2.25) * 1.0;
    near(volume(&mut s), plate - removed);
    let v = call(&mut s, "check", json!({"part": "p"}));
    assert!(v.is_ok(), "{v:?}");
}

/// Part `p` with one cylinder `b`, radius 30 mm and 40 mm high from the
/// origin up z, and the names of its bottom and top circular edges.
fn drum() -> (tempfile::TempDir, Session, String, String) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "id": "b",
               "params": {"radius": 30, "height": 40}}),
    );
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let rim = |z: f64| -> String {
        let e = body["edges"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["curve"]["frame"]["origin"][2].as_f64().unwrap() == z)
            .unwrap();
        format!("p/b/{}", e["name"].as_str().unwrap())
    };
    let (bottom, top) = (rim(0.0), rim(0.04));
    (dir, s, bottom, top)
}

#[test]
fn a_coaxial_hole_on_a_rim_drills_into_the_material() {
    // #1633: a blind ⌀30 hole 10 mm deep from either rim removes
    // π·15²·10 mm³; drilled out of the cylinder, its tool reached back
    // through the whole of it and removed π·15²·40 (28,274 mm³). With
    // reverse it drills against the circle's normal: into the cylinder
    // on both rims, as files written before 52.B do.
    let (_dir, mut s, bottom, top) = drum();
    let drum = PI * 900.0 * 40.0;
    for rim in [&bottom, &top] {
        for reverse in [false, true] {
            must(
                &mut s,
                "feature.add",
                json!({"part": "p", "type": "hole", "id": "h", "diameter": 30,
                       "depth": {"blind": 10},
                       "places": {"a": {"coaxial": rim, "reverse": reverse}}}),
            );
            near(volume(&mut s), drum - PI * 225.0 * 10.0);
            must(&mut s, "feature.delete", json!({"part": "p", "id": "h"}));
        }
    }
    // The issue's bearing seat from the top rim: a ⌀30 bore through and a
    // ⌀47 counterbore 14 mm deep.
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "seat", "form": "counterbore",
               "diameter": 30, "counterbore": {"diameter": 47, "depth": 14},
               "depth": "through_all", "places": {"a": {"coaxial": top}}}),
    );
    near(
        volume(&mut s),
        drum - PI * 225.0 * 40.0 - PI * (23.5 * 23.5 - 225.0) * 14.0,
    );
    let v = call(&mut s, "check", json!({"part": "p"}));
    assert!(v.is_ok(), "{v:?}");
}

#[test]
fn a_coaxial_counterbore_from_a_face_seats_at_the_top() {
    // #1634: coaxial with the drum's side face, from its top face: flush
    // there, so the ⌀47 counterbore is at the top, and a hole listed with
    // its mouth at (0, 0, 40) mm drilling down.
    let (dir, mut s, _, _) = drum();
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let side = body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
        .unwrap();
    let top = format!("p/b/{}", face(&body, 1.0));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "seat", "form": "counterbore",
               "diameter": 30, "counterbore": {"diameter": 47, "depth": 14},
               "depth": "through_all", "places": {"a": {"coaxial": side, "face": top}}}),
    );
    near(
        volume(&mut s),
        PI * 900.0 * 40.0 - PI * 225.0 * 40.0 - PI * (23.5 * 23.5 - 225.0) * 14.0,
    );
    let rows = must(&mut s, "holes.list", json!({"part": "p"}));
    let row = &rows["holes"][0];
    assert_eq!(row["ref"], json!("p/seat/a"), "{rows}");
    let at = &row["position"]["m"];
    assert!((at[2].as_f64().unwrap() - 0.04).abs() < 1e-9, "{row}");
    let f = std::fs::read_to_string(dir.path().join("parts/p/features/seat.json")).unwrap();
    assert!(f.contains("\"format\": 37"), "{f}");
}

#[test]
fn a_reversed_sketch_hole_drills_along_its_sketch() {
    // A sketch on the plate's bottom plane (xy, normal +z up into the
    // plate): a hole drills against it, down and out of the plate, so
    // a through-all one is refused; reversed, it drills up through the
    // plate (#1635).
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "sketch", "id": "s", "plane": "xy"}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "s", "ops": [
            {"op": "add", "type": "point", "at": [20, 15]},
            {"op": "add", "type": "fix", "a": "p1"}]}),
    );
    let hole = |reverse: bool| {
        let mut h = json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
                           "diameter": 4, "depth": "through_all"});
        if reverse {
            h["reverse"] = json!(true);
        }
        h
    };
    must(&mut s, "feature.add", hole(false));
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap().clone();
    assert_eq!(r.failed(), 1);
    // The refusal's advice is to reverse the hole (#92 kept it from
    // saying so while a sketch hole had no reverse); following it, as an
    // edit, is checked below.
    let e = r.features.last().unwrap().1.as_ref().unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::InvalidExtent, "{e}");
    assert!(e.message.contains("reverse the hole"), "{e}");
    must(&mut s, "feature.delete", json!({"part": "p", "id": "h"}));
    must(&mut s, "feature.add", hole(true));
    near(volume(&mut s), 40.0 * 30.0 * 10.0 - PI * 4.0 * 10.0);
    // An edit's reverse is the add's (writes don't rebuild sketch holes,
    // so the unreversed add succeeds): the refusal's advice works.
    must(&mut s, "feature.delete", json!({"part": "p", "id": "h"}));
    must(&mut s, "feature.add", hole(false));
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "reverse": true}),
    );
    near(volume(&mut s), 40.0 * 30.0 * 10.0 - PI * 4.0 * 10.0);
}

#[test]
fn a_hole_edited_with_reverse_is_the_hole_added_with_it() {
    // #1635: on a coaxial place (the drum's side face: from the bottom rim
    // up, reversed from the top down), every place or the one place
    // names; each edit's file and volume are the add's.
    let (dir, mut s, _, _) = drum();
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let side = body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["surface"]["type"] == "cylinder")
        .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
        .unwrap();
    let file = |dir: &tempfile::TempDir| {
        std::fs::read_to_string(dir.path().join("parts/p/features/h.json")).unwrap()
    };
    let hole = |reverse: bool| {
        json!({"part": "p", "type": "hole", "id": "h", "diameter": 10, "depth": {"blind": 5},
               "places": {"a": {"coaxial": side, "reverse": reverse}}})
    };
    must(&mut s, "feature.add", hole(true));
    let (added, v_added) = (file(&dir), volume(&mut s));
    must(&mut s, "feature.delete", json!({"part": "p", "id": "h"}));
    must(&mut s, "feature.add", hole(false));
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "reverse": true}),
    );
    assert_eq!(file(&dir), added);
    near(volume(&mut s), v_added);
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "reverse": false, "place": "a"}),
    );
    assert!(!file(&dir).contains("reverse"), "{}", file(&dir));
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "reverse": true, "place": "z"}),
    )
    .unwrap_err();
    assert_eq!(e.details["param"], json!("place"), "{e}");
    ryucad::error::details::check(&e);
    let e = call(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "h", "place": "a"}),
    )
    .unwrap_err();
    assert_eq!(e.details["param"], json!("place"), "{e}");
    ryucad::error::details::check(&e);
}

#[test]
fn a_place_drilled_away_from_its_targets_is_refused_when_written() {
    // A blind ⌀2 hole 2 mm deep at a point on a 5 mm box's top face,
    // reversed: its tool reached back through the whole box and removed
    // π·1²·5 mm³ (52.B). Now the write is refused.
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    // The point first, so the box is the last feature `volume` reads.
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "point", "id": "pt", "by": "coordinates",
               "coordinates": ["5 mm", "5 mm", "5 mm"]}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 20, "y": 10, "z": 5}}),
    );
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "h", "diameter": 2, "depth": {"blind": 2},
               "places": {"a": {"at": "p/pt", "reverse": true}}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::InvalidExtent, "{e}");
    assert_eq!(e.details["pointer"], json!("/places/a"));
    ryucad::error::details::check(&e);
    near(volume(&mut s), 1000.0);
}

#[test]
fn a_radial_hole_in_a_tube() {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "id": "b",
               "params": {"radius": 10, "height": 40}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "id": "bore",
               "operation": "cut", "targets": ["b"], "params": {"radius": 8, "height": 40}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "point", "id": "q",
               "by": "coordinates", "coordinates": ["20 mm", "0 mm", "20 mm"]}),
    );
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let outer = body["faces"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["surface"]["type"] == "cylinder")
        .max_by(|a, b| {
            a["surface"]["radius"]
                .as_f64()
                .unwrap()
                .total_cmp(&b["surface"]["radius"].as_f64().unwrap())
        })
        .map(|f| format!("p/b/{}", f["name"].as_str().unwrap()))
        .unwrap();
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "r",
               "spec": "M3x0.5-6H THRU NEXT", "places": {"a": {"at": "p/q", "face": outer}}}),
    );
    let tube = PI * (100.0 - 64.0) * 40.0;
    let v = volume(&mut s);
    // The near wall alone: about a Ø2.5 bore through 2 mm, never the far wall's.
    assert!(v < tube && v > tube - PI * 1.5625 * 2.6, "{v} vs {tube}");
    let rows = must(&mut s, "holes.list", json!({"part": "p"}));
    let r = &rows["holes"][0];
    assert_eq!(r["spec"], "M3x0.5-6H THRU NEXT");
    let axis: Vec<f64> = r["axis"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    assert!((axis[0] + 1.0).abs() < 1e-12, "{axis:?}");
}

#[test]
fn a_dowel_skipped_from_a_fill_and_drilled_alone() {
    let (_dir, mut s) = plate(&[[5.0, 5.0]]);
    let body = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let top = format!("p/b/{}", face(&body, 1.0));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "h", "sketch": "s",
               "spec": "M3x0.5-6H THRU"}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "pattern", "id": "f",
               "features": ["h"], "form": "fill", "face": top, "direction": "x",
               "spacing": 10, "skip": [[1, 1]]}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "point", "id": "d",
               "by": "coordinates", "coordinates": ["15 mm", "15 mm", "10 mm"]}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "dowel",
               "spec": "DIA 3 H7 THRU", "places": {"a": {"at": "p/d"}}}),
    );
    // 4 × 3 on a 10 mm grid from (5, 5), less the skip, and the dowel.
    let rows = must(&mut s, "holes.list", json!({"part": "p"}));
    let rows = rows["holes"].as_array().unwrap();
    assert_eq!(rows.len(), 12, "{rows:?}");
    assert_eq!(
        rows.iter()
            .filter(|r| r["spec"] == "M3x0.5-6H THRU")
            .count(),
        11
    );
    let plate = 40.0 * 30.0 * 10.0;
    near(
        volume(&mut s),
        plate - 11.0 * PI * 1.25 * 1.25 * 10.0 - PI * 2.25 * 10.0,
    );
}

/// Part `p`: a block `b` 20 × 20 × `z` mm from the origin, a sketch
/// `top` on its top face's plane and a sketch `bottom` on its bottom's,
/// facing down, each with a fixed point `c` over the block's centre
/// line (10, 10): holes from either end share one axis.
fn block(z: f64) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 20, "y": 20, "z": z}}),
    );
    // The bottom sketch's y is the part's -y (x along x, z down).
    for (id, placement, at) in [
        ("top", json!({"origin": [0, 0, z]}), [10.0, 10.0]),
        (
            "bottom",
            json!({"origin": [0, 0, 0], "x": [1, 0, 0], "z": [0, 0, -1]}),
            [10.0, -10.0],
        ),
    ] {
        must(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "sketch", "id": id, "placement": placement}),
        );
        must(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": id, "ops": [
                {"op": "add", "id": "c", "type": "point", "at": at},
                {"op": "add", "type": "fix", "a": "c"}]}),
        );
    }
    (dir, s)
}

/// A cylinder cut `id` of radius `r` mm right through the block's centre
/// line, as an extrusion's bore is.
fn bore(s: &mut Session, id: &str, r: f64, z: f64) -> Value {
    must(
        s,
        "feature.add",
        json!({"part": "p", "type": "cylinder", "id": id, "operation": "cut", "targets": ["b"],
               "params": {"radius": r, "height": z + 2.0}, "placement": {"origin": [10, 10, -1]}}),
    )
}

/// Solid `b` after the part's last feature.
fn solid_b(s: &mut Session) -> ryucad::rebuild::Built {
    let part = Id::parse("p", "part").unwrap();
    let r = s.rebuilt(&part).unwrap().clone();
    let (_, last) = r.features.last().unwrap();
    last.as_ref()
        .unwrap()
        .solid(&Id::parse("b", "feature").unwrap())
        .unwrap()
        .clone()
}

#[test]
fn a_bodys_bores_coaxial_with_a_drill() {
    let (_dir, mut s) = block(20.0);
    bore(&mut s, "bore", 2.5, 20.0);
    let b = solid_b(&mut s);
    let cyl = ryucad::hole::bore::Cylinders::of(&b);
    let down = ryukei::geom::Vector3::new(0.0, 0.0, -1.0);
    let top = ryukei::geom::Point3::new(0.01, 0.01, 0.02);
    // From the top, down the centre line: the bore, the whole 20 mm.
    let found = cyl.coaxial(top, down, f64::INFINITY);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!((found[0].diameter - 0.005).abs() < 1e-12, "{found:?}");
    assert!(found[0].span.0.abs() < 1e-9 && (found[0].span.1 - 0.02).abs() < 1e-9);
    // Up from the bottom, the same bore; a drill 1 mm off the line, none.
    let up = ryukei::geom::Point3::new(0.01, 0.01, 0.0);
    assert_eq!(cyl.coaxial(up, -down, 0.005).len(), 1);
    let off = ryukei::geom::Point3::new(0.011, 0.01, 0.02);
    assert!(cyl.coaxial(off, down, f64::INFINITY).is_empty());
    // A drill whose span ends above the block's top: nothing overlaps.
    let above = ryukei::geom::Point3::new(0.01, 0.01, 0.03);
    assert!(cyl.coaxial(above, down, 0.005).is_empty());
}

/// The block's volume less a bore of radius `r` mm right through it.
fn bored(z: f64, r: f64) -> f64 {
    20.0 * 20.0 * z - PI * r * r * z
}

/// Solid `b`'s volume in mm³ after the part's last feature, checked.
fn volume_b(s: &mut Session) -> f64 {
    let b = solid_b(s);
    assert!(ryukei::check::check(&b.body).is_empty());
    let m = ryukei::mesh::tessellate(&b.body, &ryukei::mesh::MeshParams::new(2e-6, 0.1)).unwrap();
    ryukei_testkit::mesh::volume_and_area(&m).0 * 1e9
}

#[test]
fn a_tapped_hole_threads_a_bore_already_there() {
    // An extrusion's 5 mm bore, and one 5.1 mm across (inside M6's
    // range): tapping either from the top drills nothing and warns of
    // nothing (#1463).
    for r in [2.5, 2.55] {
        let (_dir, mut s) = block(20.0);
        bore(&mut s, "bore", r, 20.0);
        let v = must(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "hole", "id": "t", "sketch": "top",
                   "points": ["c"], "spec": "M6x1.0-6H THRU"}),
        );
        assert!(v.get("warnings").is_none(), "{v}");
        let part = Id::parse("p", "part").unwrap();
        assert_eq!(
            s.rebuilt(&part).unwrap().warnings(&part),
            Vec::<Value>::new()
        );
        near(volume_b(&mut s), bored(20.0, r));
        let r = s.rebuilt(&part).unwrap().clone();
        let a = r
            .output(&Id::parse("t", "feature").unwrap())
            .unwrap()
            .applied()
            .unwrap();
        assert_eq!(a.claimed, [0], "the place at c threads the bore");
    }
}

#[test]
fn a_tapped_hole_that_only_claims_a_bore_is_written() {
    // A hole that drills nothing but threads a bore already there has an
    // effect (#1463 a), so feature.add writes it without allow_no_effect
    // (ryucad 57, #1944): alone, and beside a point that misses the part,
    // whose feature_no_effect is then the only warning.
    let (_dir, mut s) = block(20.0);
    bore(&mut s, "bore", 2.5, 20.0);
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "top", "ops": [
            {"op": "add", "id": "off", "type": "point", "at": [100.0, 100.0]},
            {"op": "add", "type": "fix", "a": "off"}]}),
    );
    let part = Id::parse("p", "part").unwrap();
    for (id, points) in [("one", json!(["c"])), ("two", json!(["c", "off"]))] {
        let v = must(
            &mut s,
            "feature.add",
            json!({"part": "p", "type": "hole", "id": id, "sketch": "top",
                   "points": points, "spec": "M6x1.0-6H THRU"}),
        );
        let r = s.rebuilt(&part).unwrap().clone();
        let o = r.output(&Id::parse(id, "feature").unwrap()).unwrap();
        assert_eq!(
            o.applied().unwrap().claimed,
            [0],
            "{id}: c threads the bore"
        );
        assert!(!o.no_effect(), "{id}: {v}");
        let points: Vec<&Value> = v["warnings"]
            .as_array()
            .map(|w| w.iter().map(|w| &w["point"]).collect())
            .unwrap_or_default();
        if id == "one" {
            assert!(v.get("warnings").is_none(), "{v}");
        } else {
            assert_eq!(points, [&json!("off")], "{v}");
            assert_eq!(v["warnings"][0]["code"], "feature_no_effect", "{v}");
        }
        must(&mut s, "feature.delete", json!({"part": "p", "id": id}));
    }
}

#[test]
fn a_bore_too_large_for_the_thread_is_still_no_effect() {
    let (_dir, mut s) = block(20.0);
    bore(&mut s, "bore", 3.0, 20.0);
    let v = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "t", "sketch": "top",
               "points": ["c"], "spec": "M6x1.0-6H THRU", "allow_no_effect": true}),
    );
    let w = &v["warnings"][0];
    assert_eq!(
        (&w["code"], &w["point"], &w["reason"]),
        (
            &json!("feature_no_effect"),
            &json!("c"),
            &json!("bore_too_large")
        ),
        "{v}"
    );
    assert!(
        (w["diameter_m"].as_f64().unwrap() - 0.006).abs() < 1e-12,
        "{w}"
    );
    let range: Vec<f64> = w["range_m"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap())
        .collect();
    assert!((range[0] - 0.004817).abs() < 1e-12 && (range[1] - 0.005253).abs() < 1e-12);
    assert!(
        w["message"].as_str().unwrap().contains("6 mm across"),
        "{w}"
    );
}

/// `holes.list`'s row `reference`.
fn row(s: &mut Session, reference: &str) -> Value {
    let v = must(s, "holes.list", json!({"part": "p"}));
    v["holes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["ref"] == reference)
        .cloned()
        .unwrap_or_else(|| panic!("no {reference} in {v}"))
}

/// A row's faces of `segment`, as a list.
fn faces_of(r: &Value, segment: &str) -> Vec<String> {
    match &r["faces"][segment] {
        Value::String(x) => vec![x.clone()],
        Value::Array(a) => a.iter().map(|x| x.as_str().unwrap().to_owned()).collect(),
        _ => Vec::new(),
    }
}

#[test]
fn a_bore_tapped_where_it_was_is_listed_with_its_thread() {
    let (_dir, mut s) = block(20.0);
    bore(&mut s, "bore", 2.5, 20.0);
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "t", "sketch": "top",
               "points": ["c"], "spec": "M6x1.0-6H THRU"}),
    );
    let v = must(&mut s, "holes.list", json!({"part": "p"}));
    assert_eq!(v["gone"], json!([]), "{v}");
    let t = row(&mut s, "p/t/c");
    assert_eq!(faces_of(&t, "wall").len(), 1, "{t}");
    assert!(
        t.get("shared").is_none(),
        "a hole alone writes no shared: {t}"
    );
    assert_eq!(t["thread"]["designation"], "M6x1.0-6H", "{t}");
    // Through: its depths measured from the bore it threads.
    assert!(
        (t["depth"]["drill"].as_f64().unwrap() - 0.02).abs() < 1e-9,
        "{t}"
    );
}

#[test]
fn a_clearance_hole_over_its_own_size_bore_is_listed() {
    let (_dir, mut s) = block(20.0);
    bore(&mut s, "bore", 3.3, 20.0);
    let v = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "k", "sketch": "top",
               "points": ["c"], "spec": "DIA 6.6 THRU"}),
    );
    assert!(v.get("warnings").is_none(), "{v}");
    let k = row(&mut s, "p/k/c");
    assert_eq!(faces_of(&k, "wall").len(), 1, "{k}");
    assert_eq!(k["type"], "plain");
}

/// Two tapped M6 holes meeting in one bore, one blind from the bottom and
/// one through from the top, added in either order: both stay in the
/// hole list, each with its thread and the shared wall (#1463).
#[test]
fn coaxial_tapped_holes_from_both_ends_are_both_listed() {
    for bottom_first in [true, false] {
        let (_dir, mut s) = block(194.0);
        let hb = json!({"part": "p", "type": "hole", "id": "hb", "sketch": "bottom",
                        "points": ["c"], "spec": "M6x1.0-6H 15 DEEP", "depth": {"blind": 20}});
        let ht = json!({"part": "p", "type": "hole", "id": "ht", "sketch": "top",
                        "points": ["c"], "spec": "M6x1.0-6H 15 DEEP", "depth": "through_all"});
        let order = if bottom_first { [hb, ht] } else { [ht, hb] };
        for f in order {
            let v = must(&mut s, "feature.add", f);
            assert!(v.get("warnings").is_none(), "{v}");
        }
        let v = must(&mut s, "holes.list", json!({"part": "p"}));
        assert_eq!(v["gone"], json!([]), "{v}");
        let (b, t) = (row(&mut s, "p/hb/c"), row(&mut s, "p/ht/c"));
        assert_eq!(b["thread"]["designation"], "M6x1.0-6H", "{b}");
        assert_eq!(t["thread"]["designation"], "M6x1.0-6H", "{t}");
        let (bw, tw) = (faces_of(&b, "wall"), faces_of(&t, "wall"));
        assert!(
            bw.iter().any(|f| tw.contains(f)),
            "a shared wall: {bw:?} {tw:?}"
        );
        assert_eq!(b["shared"], json!(["p/ht/c"]), "{b}");
        assert_eq!(t["shared"], json!(["p/hb/c"]), "{t}");
    }
}

#[test]
fn a_shared_wall_names_both_holes() {
    let (_dir, mut s) = block(30.0);
    for f in [
        json!({"part": "p", "type": "hole", "id": "hb", "sketch": "bottom",
               "points": ["c"], "spec": "M6x1.0-6H 10 DEEP", "depth": {"blind": 14}}),
        json!({"part": "p", "type": "hole", "id": "ht", "sketch": "top",
               "points": ["c"], "spec": "M6x1.0-6H THRU"}),
    ] {
        must(&mut s, "feature.add", f);
    }
    let b = row(&mut s, "p/hb/c");
    let t = row(&mut s, "p/ht/c");
    let wall = faces_of(&b, "wall")
        .into_iter()
        .find(|f| faces_of(&t, "wall").contains(f))
        .expect("a shared wall");
    let m = must(&mut s, "measure", json!({"entities": [wall]}));
    assert_eq!(m["hole"]["ref"], "p/hb/c", "the first, as before: {m}");
    let refs: Vec<&str> = m["holes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["ref"].as_str().unwrap())
        .collect();
    assert_eq!(refs, ["p/hb/c", "p/ht/c"], "{m}");
    let i = must(&mut s, "inspect", json!({"part": "p", "entity": wall}));
    assert_eq!(i["entity"]["holes"].as_array().unwrap().len(), 2, "{i}");
    // A face of one hole only gives no `holes` (one in no segment of
    // the other's: `hb`'s drill_wall may be `ht`'s wall too).
    let hbs: Vec<String> = ["wall", "drill_wall", "tip"]
        .iter()
        .flat_map(|g| faces_of(&b, g))
        .collect();
    let alone = faces_of(&t, "wall").into_iter().find(|f| !hbs.contains(f));
    if let Some(alone) = alone {
        let m = must(&mut s, "measure", json!({"entities": [alone]}));
        assert!(m.get("holes").is_none(), "{m}");
    }
}

/// ryucad 46.D: a hole whose mouth a component part's head sizes, its
/// head pinned in the hole's file.
#[test]
fn a_hole_takes_its_head_from_a_component_part() {
    let (_dir, mut s) = plate(&[[10.0, 10.0], [25.0, 15.0]]);
    let screw = |s: &mut Session, part: &str, family: &str, dims: Value| {
        must(s, "part.create", json!({"part": part}));
        must(
            s,
            "feature.add",
            json!({"part": part, "type": "component", "id": "component", "family": family,
                   "dimensions": dims, "thread": {"standard": "iso_metric", "size": "M3"},
                   "supplier": {"name": "JLCMC", "mpn": part.to_uppercase()}}),
        );
    };
    screw(
        &mut s,
        "shcs",
        "socket_head_screw",
        json!({"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "3 mm",
               "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}),
    );
    screw(
        &mut s,
        "csk",
        "countersunk_screw",
        json!({"length": "8 mm", "head_diameter": "6.2 mm", "head_angle": "90 deg",
               "socket_across_flats": "2 mm", "socket_depth": "1.1 mm"}),
    );
    let v = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "id": "c", "points": ["p1"],
               "form": "counterbore", "counterbore": {}, "fastener_part": "shcs", "depth": "through_all"}),
    );
    let f = &v["feature"];
    assert_eq!(f["fastener"]["standard"], "iso4762", "{v}");
    assert_eq!(f["fastener"]["size"], "M3");
    assert_eq!(f["fastener"]["part"]["head"]["height"], "3 mm");
    let depth = &f["sizes"]["counterbore"]["depth"];
    assert_eq!(depth["source"], "component", "{v}");
    assert_eq!(depth["note"], "head of component part shcs");
    assert_ne!(f["sizes"]["drill"]["source"], "component");
    // A head given by an expression is pinned as its value: the hole's
    // part hasn't the screw's parameters.
    must(&mut s, "part.create", json!({"part": "param-screw"}));
    must(
        &mut s,
        "param.set",
        json!({"part": "param-screw", "parameters": {"hh": "2.5 mm"}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "param-screw", "type": "component", "id": "component",
               "family": "socket_head_screw", "thread": {"standard": "iso_metric", "size": "M3"},
               "dimensions": {"length": "8 mm", "head_diameter": "5.5 mm", "head_height": "hh + 0.5 mm",
                              "socket_across_flats": "2.5 mm", "socket_depth": "1.3 mm"}}),
    );
    let v = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "id": "e", "points": ["p2"],
               "form": "counterbore", "counterbore": {}, "fastener_part": "param-screw",
               "depth": "through_all", "dry_run": true}),
    );
    assert_eq!(
        v["feature"]["fastener"]["part"]["head"]["height"], "3 mm",
        "{v}"
    );
    // A countersink takes the head's diameter and angle.
    let v = must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "id": "k", "points": ["p2"],
               "form": "countersink", "countersink": {}, "fastener_part": "csk", "depth": "through_all"}),
    );
    let sink = &v["feature"]["sizes"]["countersink"];
    assert_eq!(sink["diameter"]["value"], "6.2 mm", "{v}");
    assert_eq!(sink["diameter"]["source"], "component");
    // Both ways at once: refused.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "points": ["p2"],
               "form": "counterbore", "counterbore": {}, "fastener_part": "shcs",
               "fastener": "iso4762:M3", "depth": "through_all"}),
    )
    .unwrap_err();
    assert_eq!(e.details["param"], "fastener_part");
    // A part that is no screw: refused, named.
    must(&mut s, "part.create", json!({"part": "foot"}));
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "points": ["p2"],
               "form": "counterbore", "counterbore": {}, "fastener_part": "foot", "depth": "through_all"}),
    )
    .unwrap_err();
    assert_eq!(e.details["reason"], "not_a_fastener_part");
    // A countersunk screw has no head height to counterbore by.
    let e = call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "sketch": "s", "points": ["p2"],
               "form": "counterbore", "counterbore": {}, "fastener_part": "csk", "depth": "through_all"}),
    )
    .unwrap_err();
    assert_eq!(e.details["reason"], "not_a_fastener_part");
}
