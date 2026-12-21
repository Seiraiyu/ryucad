//! Fastener joints and their checks through the protocol (ryucad 50.A,
//! design 1500): plates stacked and mated, patterns, a mirror, a
//! following instance pattern, a T-nut in a slot and a press-in nut,
//! each against values worked by hand, at one thread and eight.

mod common;

use common::{call, must};
use ryucad::session::Session;
use serde_json::{Value, json};

fn project() -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let s = Session::open(dir.path()).unwrap();
    (dir, s)
}

/// Part `id`: a `x × y × z` mm box `b` with a datum point `c` at `(at, z)`
/// and hole `h` of `spec` there; with `count` > 1, a linear pattern `row`
/// of it along x, `pitch` mm apart.
fn plate(
    s: &mut Session,
    id: &str,
    xyz: [f64; 3],
    at: [f64; 2],
    spec: &str,
    count: u32,
    pitch: f64,
) {
    must(s, "part.create", json!({"part": id}));
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "box", "id": "b",
               "params": {"x": xyz[0], "y": xyz[1], "z": xyz[2]}}),
    );
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "point", "id": "c", "by": "coordinates",
               "coordinates": [at[0], at[1], xyz[2]]}),
    );
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "hole", "id": "h", "spec": spec,
               "targets": ["b"], "places": {"a": {"at": format!("{id}/c")}}}),
    );
    if count > 1 {
        must(
            s,
            "feature.add",
            json!({"part": id, "type": "pattern", "id": "row", "features": ["h"],
                   "direction": "x", "spacing": pitch, "count": count}),
        );
    }
}

/// Instance `id` of `of` in `frame` at `origin` (mm).
fn place(s: &mut Session, id: &str, of: &str, origin: [f64; 3], fixed: bool) {
    must(
        s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": id, "of": of, "fixed": fixed,
               "placement": {"origin": origin}}),
    );
}

fn frame(s: &mut Session) {
    must(
        s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
}

/// Component `id`: an ISO 4762 M3 × `length` mm socket head screw.
fn screw(s: &mut Session, id: &str, length: f64) {
    must(s, "part.create", json!({"part": id}));
    must(
        s,
        "feature.add",
        json!({"part": id, "type": "component", "id": "component",
               "family": "socket_head_screw", "thread": "iso_metric:M3",
               "dimensions": {"length": format!("{length} mm"), "head_diameter": "5.5 mm",
                              "head_height": "3 mm", "socket_across_flats": "2.5 mm",
                              "socket_depth": "1.3 mm"}}),
    );
}

/// The counterbore's depth of `top`'s first hole, mm.
fn counterbore(s: &mut Session) -> f64 {
    let v = must(s, "holes.list", json!({"part": "top"}));
    let m = &v["holes"][0]["sizes"]["counterbore"]["depth"]["m"];
    m.as_f64()
        .unwrap_or_else(|| panic!("a counterbore's depth in {v}"))
        * 1e3
}

fn joints(s: &mut Session) -> Value {
    must(s, "fasteners.list", json!({"part": "frame", "holes": true}))
}

fn codes(s: &mut Session) -> Vec<String> {
    let v = must(s, "fasteners.check", json!({"part": "frame"}));
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_owned())
        .collect()
}

fn num(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("a number, not {v}"))
}

fn close(got: &Value, want: f64) {
    assert!((num(got) - want).abs() < 1e-9, "{got} is not {want}");
}

/// `a` and `b` equal but for numbers within `tol`.
fn alike(a: &Value, b: &Value, tol: f64) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() <= tol
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| alike(x, y, tol))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, v)| y.get(k).is_some_and(|w| alike(v, w, tol)))
        }
        _ => a == b,
    }
}

fn at_threads<T: Send>(n: usize, f: impl FnOnce() -> T + Send) -> T {
    rayon::ThreadPoolBuilder::new()
        .num_threads(n)
        .stack_size(64 << 20)
        .build()
        .unwrap()
        .install(f)
}

/// `top` (5 mm, counterbored for ISO 4762 M3) on `base` (10 mm, M3 tapped
/// 6 deep in an 8 mm drill), `count` holes 10 mm apart.
fn stacked(s: &mut Session, count: u32) {
    let w = 20.0 + 10.0 * f64::from(count - 1);
    plate(
        s,
        "top",
        [w, 20.0, 5.0],
        [10.0, 10.0],
        "CBORE ISO4762 M3 THRU",
        count,
        10.0,
    );
    plate(
        s,
        "base",
        [w, 20.0, 10.0],
        [10.0, 10.0],
        "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
        count,
        10.0,
    );
    frame(s);
    place(s, "b", "base", [0.0, 0.0, 0.0], true);
}

#[test]
fn a_patterned_plate_on_a_tapped_one_is_ten_joints_alike_at_one_thread_and_eight() {
    let build = || {
        let (_dir, mut s) = project();
        stacked(&mut s, 10);
        place(&mut s, "t", "top", [0.0, 0.0, 10.0], false);
        (joints(&mut s), counterbore(&mut s))
    };
    let (one, cb) = at_threads(1, build);
    let (eight, _) = at_threads(8, build);
    assert_eq!(one, eight);
    assert_eq!(one["count"], 10, "{one}");
    let first = &one["joints"][0];
    for (i, j) in one["joints"].as_array().unwrap().iter().enumerate() {
        assert_eq!(j["members"].as_array().unwrap().len(), 2);
        assert_eq!(j["lengths"], first["lengths"]);
        close(&j["origin_m"][0], 0.010 + 0.010 * i as f64);
    }
    // Seated on the counterbore's floor; 5 − cb mm of plate to the
    // thread's start at the base's top; 3 mm (1 × D) to engage; free to
    // the blind thread's end 6 mm into the base.
    close(&first["seat_mm"], cb);
    close(&first["grip_mm"], 5.0 - cb);
    close(&first["free_mm"], 11.0 - cb);
    close(&first["lengths"]["min_mm"], 5.0 - cb + 3.0);
    close(&first["lengths"]["max_mm"], 11.0 - cb);
    assert_eq!(first["lengths"]["fits"], true);
    // Each line along a drill's point meets its cone at the apex, certain.
    for j in one["joints"].as_array().unwrap() {
        assert_eq!(j.get("uncertain"), None, "{j}");
    }
    assert_eq!(one["lone"], json!([]));
}

#[test]
fn a_mated_top_plate_joins_as_one_placed_by_hand_would() {
    let (_a, mut s) = project();
    stacked(&mut s, 1);
    place(&mut s, "t", "top", [0.0, 0.0, 10.0], false);
    let placed = joints(&mut s);
    let (_b, mut s) = project();
    stacked(&mut s, 1);
    must(
        &mut s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": "t", "of": "top"}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "frame", "type": "mate", "id": "m", "form": "fastened",
               "a": "frame/b", "a_offset": {"origin": ["0 mm", "0 mm", "10 mm"]},
               "b": "frame/t"}),
    );
    let mated = joints(&mut s);
    assert_eq!(mated["count"], 1, "{mated}");
    assert!(alike(&placed, &mated, 1e-9), "{placed}\n{mated}");
}

#[test]
fn a_mirrored_hole_joins_like_its_source() {
    let (_dir, mut s) = project();
    plate(
        &mut s,
        "top",
        [20.0, 20.0, 5.0],
        [5.0, 10.0],
        "CBORE ISO4762 M3 THRU",
        1,
        0.0,
    );
    plate(
        &mut s,
        "base",
        [20.0, 20.0, 10.0],
        [5.0, 10.0],
        "M3x0.5-6H 6 DEEP, DRILL 8 DEEP 118DEG",
        1,
        0.0,
    );
    for p in ["top", "base"] {
        must(
            &mut s,
            "feature.add",
            json!({"part": p, "type": "mirror", "id": "m", "solid": "b", "plane": "yz",
                   "operation": "new"}),
        );
    }
    frame(&mut s);
    place(&mut s, "b", "base", [0.0, 0.0, 0.0], true);
    place(&mut s, "t", "top", [0.0, 0.0, 10.0], false);
    let v = joints(&mut s);
    assert_eq!(v["count"], 2, "{v}");
    let (a, b) = (&v["joints"][0], &v["joints"][1]);
    // The mirror's copy is the source's image in x = 0.
    let xs = [num(&a["origin_m"][0]), num(&b["origin_m"][0])];
    assert!(
        (xs[0] + xs[1]).abs() < 1e-12 && (xs[0].abs() - 0.005).abs() < 1e-12,
        "{v}"
    );
    for k in ["seat_mm", "grip_mm", "free_mm"] {
        close(&a[k], num(&b[k]));
    }
    assert_eq!(a["lengths"], b["lengths"]);
    assert_eq!(v["lone"], json!([]));
}

#[test]
fn a_following_instance_pattern_of_screws_fastens_every_joint() {
    let (_dir, mut s) = project();
    stacked(&mut s, 10);
    place(&mut s, "t", "top", [0.0, 0.0, 10.0], false);
    let v = joints(&mut s);
    let cb = counterbore(&mut s);
    // The shortest whole-millimetre screw the rule takes.
    let fits = num(&v["joints"][0]["lengths"]["min_mm"]).ceil();
    assert!(fits <= num(&v["joints"][0]["lengths"]["max_mm"]), "{v}");
    screw(&mut s, "screw", fits);
    place(&mut s, "screw-0", "screw", [10.0, 10.0, 15.0 - cb], false);
    must(
        &mut s,
        "feature.add",
        json!({"part": "frame", "type": "instance_pattern", "id": "screws",
               "instances": ["screw-0"], "form": "feature", "on": "frame/t/row"}),
    );
    let v = joints(&mut s);
    for j in v["joints"].as_array().unwrap() {
        assert_eq!(j["fasteners"].as_array().unwrap().len(), 1, "{j}");
    }
    assert_eq!(codes(&mut s), Vec::<String>::new());
}

#[test]
fn a_t_nut_in_a_slot_stops_a_long_screw_at_the_slot_floor() {
    // A rail 10 mm tall with a slot 8 deep and 12 wide (floor at z 2); a
    // T-nut 6 tall in it, its top at the rail's top (z 10); a 5 mm plate
    // with a ⌀3.4 hole on top. The tip is free from the plate's top
    // (z 15) through the plate (5), the nut (6) and the gap below it (2)
    // to the slot's floor: 13 mm. Grip: the plate's 5 mm, plus 3 mm to
    // engage.
    let (_dir, mut s) = project();
    must(&mut s, "part.create", json!({"part": "rail"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "rail", "type": "box", "id": "b", "params": {"x": 40, "y": 20, "z": 10}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"part": "rail", "type": "box", "id": "slot", "operation": "cut", "targets": ["b"],
               "params": {"x": 40, "y": 12, "z": 8}, "placement": {"origin": [0, 4, 2]}}),
    );
    must(&mut s, "part.create", json!({"part": "nut"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "nut", "type": "component", "id": "component", "family": "slot_t_nut",
               "thread": "iso_metric:M3",
               "dimensions": {"width": "10 mm", "length": "10 mm", "height": "6 mm",
                              "shoulder_width": "6 mm", "shoulder_height": "2 mm"}}),
    );
    plate(
        &mut s,
        "plate",
        [20.0, 20.0, 5.0],
        [10.0, 10.0],
        "DIA 3.4 THRU",
        1,
        0.0,
    );
    frame(&mut s);
    place(&mut s, "r", "rail", [0.0, 0.0, 0.0], true);
    place(&mut s, "n", "nut", [20.0, 10.0, 10.0], false);
    place(&mut s, "p", "plate", [10.0, 0.0, 10.0], false);
    let v = joints(&mut s);
    assert_eq!(v["count"], 1, "{v}");
    let j = &v["joints"][0];
    assert_eq!(j["direction"], "head");
    let roles: Vec<_> = j["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["occurrence"].as_str().unwrap(),
                m["kind"].as_str().unwrap(),
                m["role"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        roles,
        [("frame/p", "hole", "head"), ("frame/n", "thread", "thread")]
    );
    close(&j["seat_mm"], 0.0);
    close(&j["grip_mm"], 5.0);
    close(&j["free_mm"], 13.0);
    close(&j["lengths"]["min_mm"], 8.0);
    close(&j["lengths"]["max_mm"], 13.0);
    screw(&mut s, "screw", 30.0);
    place(&mut s, "s", "screw", [20.0, 10.0, 15.0], false);
    assert_eq!(codes(&mut s), ["fastener_long"]);
}

#[test]
fn a_press_in_nut_in_a_sheet_threads_the_joint() {
    // A 1 mm sheet with a ⌀4.2 hole, an M3 press-in nut seated on it (its
    // 1.5 mm body above, its 1 mm shank in the hole), and a 3 mm plate
    // with a ⌀3.4 hole on the nut. The nut's thread runs through it, so
    // nothing past it limits the reach (question Q-B): a 10 mm screw
    // poking out below the sheet is clean. Grip 3, then the nut's 2.5 mm
    // of thread (less than 1 × D) to engage.
    let (_dir, mut s) = project();
    plate(
        &mut s,
        "sheet",
        [20.0, 20.0, 1.0],
        [10.0, 10.0],
        "DIA 4.2 THRU",
        1,
        0.0,
    );
    plate(
        &mut s,
        "lid",
        [20.0, 20.0, 3.0],
        [10.0, 10.0],
        "DIA 3.4 THRU",
        1,
        0.0,
    );
    must(&mut s, "part.create", json!({"part": "nut"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "nut", "type": "component", "id": "component", "family": "press_in_nut",
               "thread": "iso_metric:M3",
               "dimensions": {"body_diameter": "6.4 mm", "body_height": "1.5 mm",
                              "shank_diameter": "4.2 mm", "shank_height": "1 mm"}}),
    );
    frame(&mut s);
    place(&mut s, "s", "sheet", [0.0, 0.0, 0.0], true);
    place(&mut s, "n", "nut", [10.0, 10.0, 1.0], false);
    place(&mut s, "l", "lid", [0.0, 0.0, 2.5], false);
    let v = joints(&mut s);
    assert_eq!(v["count"], 1, "{v}");
    let j = &v["joints"][0];
    let roles: Vec<_> = j["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["occurrence"].as_str().unwrap(),
                m["role"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        roles,
        [
            ("frame/l", "head"),
            ("frame/n", "thread"),
            ("frame/s", "beyond")
        ]
    );
    close(&j["grip_mm"], 3.0);
    close(&j["lengths"]["min_mm"], 5.5);
    assert_eq!(j["free_mm"], Value::Null, "nothing within reach: {j}");
    assert_eq!(j["lengths"]["max_mm"], Value::Null);
    screw(&mut s, "screw", 10.0);
    place(&mut s, "x", "screw", [10.0, 10.0, 5.5], false);
    assert_eq!(codes(&mut s), Vec::<String>::new());
}

#[test]
fn bores_overlapping_out_of_line_are_one_joint_and_misaligned() {
    let (_dir, mut s) = project();
    stacked(&mut s, 1);
    place(&mut s, "t", "top", [0.3, 0.0, 10.0], false);
    let v = joints(&mut s);
    assert_eq!(v["count"], 1, "{v}");
    let f = must(&mut s, "fasteners.check", json!({"part": "frame"}));
    let mis: Vec<_> = f["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["code"] == "fastener_misaligned")
        .collect();
    assert_eq!(mis.len(), 1, "{f}");
    assert_eq!(mis[0]["details"]["reason"], "thread");
    assert_eq!(mis[0]["details"]["fastener"], Value::Null);
    assert_eq!(mis[0]["details"]["member"], "frame/b/base/h/a");
    close(&mis[0]["details"]["offset_mm"], 0.3);
}

#[test]
fn plates_with_a_gap_are_two_lone_holes() {
    let (_dir, mut s) = project();
    stacked(&mut s, 1);
    place(&mut s, "t", "top", [0.0, 0.0, 11.0], false);
    let v = joints(&mut s);
    assert_eq!(v["count"], 0, "{v}");
    let lone: Vec<_> = v["lone"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["ref"].as_str().unwrap())
        .collect();
    assert_eq!(lone, ["base/h/a", "top/h/a"]);
    // A part, not an assembly, is refused.
    let e = call(&mut s, "fasteners.list", json!({"part": "top"})).unwrap_err();
    assert_eq!(e.code, ryucad::error::Code::WrongPartKind);
}
