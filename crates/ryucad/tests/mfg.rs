//! Manufacturability (ryumfg 1.A, design 1820): holes measured on the
//! finished body against values worked by hand, and `mfg.check` and
//! `mfg.profiles`.

mod common;

use common::{call, must, project};
use ryucad::doc::id::Id;
use ryucad::doc::mfg_profile::Level;
use ryucad::mfg::{facts, profile, request};
use ryucad::session::Session;
use ryumfg::{Holes, Plain, Thread};
use serde_json::{Value, json};

fn add(s: &mut Session, part: &str, mut f: Value) -> Value {
    f["part"] = json!(part);
    must(s, "feature.add", f)
}

/// Part `part`: a 60 × 40 × 30 mm block `b` from the origin and a sketch
/// `s` on its top with a fixed point at each of `at`, p1 on.
fn block(s: &mut Session, part: &str, at: &[[f64; 2]]) {
    if s.project().part(&id(part)).is_err() {
        must(s, "part.create", json!({"part": part}));
    }
    add(
        s,
        part,
        json!({"type": "box", "id": "b", "params": {"x": 60, "y": 40, "z": 30}}),
    );
    add(
        s,
        part,
        json!({"type": "sketch", "id": "s", "placement": {"origin": [0, 0, 30]}}),
    );
    let ops: Vec<Value> = at
        .iter()
        .enumerate()
        .flat_map(|(i, p)| {
            [
                json!({"op": "add", "type": "point", "at": p}),
                json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}),
            ]
        })
        .collect();
    must(
        s,
        "sketch.edit",
        json!({"part": part, "sketch": "s", "ops": ops}),
    );
}

fn hole(s: &mut Session, id: &str, point: &str, mut f: Value) {
    f["type"] = json!("hole");
    f["id"] = json!(id);
    f["sketch"] = json!("s");
    f["points"] = json!([point]);
    add(s, "p", f);
}

fn id(p: &str) -> Id {
    Id::parse(p, "part").unwrap()
}

/// Every file under `root`, with its bytes.
fn tree(root: &std::path::Path) -> std::collections::BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(dir) = left.pop() {
        for e in std::fs::read_dir(dir).unwrap() {
            let path = e.unwrap().path();
            if path.is_dir() {
                left.push(path);
            } else {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

fn holes(s: &mut Session, part: &str) -> Holes {
    facts::holes(s, &id(part)).unwrap()
}

/// That `x` holds `mm`, and says so to a tenth of a micrometre.
fn is(x: ryukei::interval::Interval, mm: f64) {
    let (lo, hi) = (x.lo() * 1e3, x.hi() * 1e3);
    assert!(
        (lo - mm).abs() < 1e-4 && (hi - mm).abs() < 1e-4,
        "{lo}..{hi} is not {mm}"
    );
}

/// The hole whose name holds `name`.
fn named<'a>(h: &'a Holes, name: &str) -> &'a ryumfg::Hole {
    let mut found = h
        .holes
        .iter()
        .filter(|x| x.members.iter().any(|m| m.contains(name)));
    let one = found.next().unwrap_or_else(|| panic!("no {name}: {h:?}"));
    assert!(found.next().is_none(), "two of {name}");
    one
}

const TAPPED: &str = "M6x1.0-6H 12 DEEP, DRILL 16 DEEP";

#[test]
fn blind_through_counterbored_and_tapped_holes_measure_as_worked_by_hand() {
    let (_dir, mut s) = project();
    block(
        &mut s,
        "p",
        &[
            [10.0, 10.0],
            [25.0, 10.0],
            [40.0, 10.0],
            [10.0, 28.0],
            [25.0, 28.0],
        ],
    );
    hole(
        &mut s,
        "blind",
        "p1",
        json!({"diameter": 5, "depth": {"blind": 20}}),
    );
    hole(
        &mut s,
        "thru",
        "p2",
        json!({"diameter": 4, "depth": "through_all"}),
    );
    hole(
        &mut s,
        "cb",
        "p3",
        json!({"form": "counterbore", "diameter": 6.6,
        "counterbore": {"diameter": 11, "depth": 6.8}, "depth": "through_all"}),
    );
    hole(&mut s, "tap", "p4", json!({"spec": TAPPED}));
    hole(&mut s, "tapthru", "p5", json!({"spec": "M6x1.0-6H THRU"}));
    let h = holes(&mut s, "p");
    assert!(h.unsure.is_empty() && h.holes.len() == 5, "{h:?}");
    for (name, diameter, depth) in [
        ("p/blind/", 5.0, 20.0),
        ("p/thru/", 4.0, 30.0),
        ("p/cb/", 6.6, 23.2),
        ("p/tap/", 5.0, 16.0),
        ("p/tapthru/", 5.0, 30.0),
    ] {
        let x = named(&h, name);
        is(x.diameter, diameter);
        is(x.depth, depth);
    }
    let Thread::Known {
        nominal,
        length,
        plain: Plain::Below(plain),
    } = named(&h, "p/tap/").thread
    else {
        panic!("{:?}", named(&h, "p/tap/"))
    };
    is(nominal, 6.0);
    is(length, 12.0);
    is(plain, 4.0);
    let Thread::Known { length, plain, .. } = named(&h, "p/tapthru/").thread else {
        panic!()
    };
    is(length, 30.0);
    assert_eq!(plain, Plain::Through);
    assert_eq!(named(&h, "p/blind/").thread, Thread::None);
}

/// 10 mm is milled off the top of a hole placed 20 deep: 10 are left, of
/// the hole and of its thread.
#[test]
fn a_hole_whose_top_is_cut_away_later_is_as_deep_as_what_is_left() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0], [40.0, 10.0]]);
    hole(
        &mut s,
        "h",
        "p1",
        json!({"diameter": 5, "depth": {"blind": 20}}),
    );
    hole(&mut s, "t", "p2", json!({"spec": TAPPED}));
    add(
        &mut s,
        "p",
        json!({"type": "box", "id": "off", "operation": "cut", "targets": ["b"],
        "params": {"x": 60, "y": 40, "z": 10}, "placement": {"origin": [0, 0, 20]}}),
    );
    let h = holes(&mut s, "p");
    is(named(&h, "p/h/").depth, 10.0);
    is(named(&h, "p/t/").depth, 6.0);
    let Thread::Known {
        length,
        plain: Plain::Below(plain),
        ..
    } = named(&h, "p/t/").thread
    else {
        panic!()
    };
    is(length, 2.0);
    is(plain, 4.0);
}

/// A larger hole across a drilled one leaves it as deep as it was, and
/// both holes are holes, not corners.
#[test]
fn a_crossed_hole_is_one_hole_and_a_slanted_end_counts_whole() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[30.0, 20.0], [50.0, 20.0]]);
    hole(
        &mut s,
        "h",
        "p1",
        json!({"diameter": 5, "depth": {"blind": 25}}),
    );
    hole(
        &mut s,
        "g",
        "p2",
        json!({"diameter": 4, "depth": "through_all"}),
    );
    // Across it, 8 mm wide, 15 mm up.
    add(
        &mut s,
        "p",
        json!({"type": "cylinder", "id": "x", "operation": "cut", "targets": ["b"],
        "params": {"radius": 4, "height": 40},
        "placement": {"origin": [30, 40, 15], "z": [0, -1, 0]}}),
    );
    let h = holes(&mut s, "p");
    assert!(h.unsure.is_empty(), "{h:?}");
    assert_eq!(h.holes.len(), 3);
    is(named(&h, "p/h/").depth, 25.0);
    is(named(&h, "p/g/").depth, 30.0);
    let across = h
        .holes
        .iter()
        .find(|x| x.thread == Thread::Unknown)
        .unwrap();
    is(across.diameter, 8.0);
    is(across.depth, 40.0);
    assert_eq!(across.features, ["x"]);
}

/// Part `p` as a STEP file, imported as part `back`.
fn through_step(s: &mut Session, dir: &std::path::Path) {
    let file = dir.join("p.step");
    must(s, "export", json!({"part": "p", "out": file}));
    must(
        s,
        "import",
        json!({"path": file, "part": "back", "solid": true}),
    );
}

#[test]
fn the_same_hole_as_a_feature_a_cut_circle_and_through_step() {
    let (dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0], [40.0, 20.0]]);
    hole(
        &mut s,
        "h",
        "p1",
        json!({"diameter": 5, "depth": {"blind": 20}}),
    );
    // The same, by a circle cut down from the top.
    add(
        &mut s,
        "p",
        json!({"type": "sketch", "id": "c", "placement": {"origin": [0, 0, 10]}}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "c", "ops": [
        {"op": "add", "type": "point", "at": [40, 20]},
        {"op": "add", "type": "fix", "a": "p1"},
        {"op": "add", "type": "circle", "center": "p1", "r": 2.5}]}),
    );
    add(
        &mut s,
        "p",
        json!({"type": "extrude", "id": "e", "sketch": "c", "operation": "cut",
        "targets": ["b"], "extent": {"length": 20}}),
    );
    let h = holes(&mut s, "p");
    assert_eq!(h.holes.len(), 2, "{h:?}");
    let cut = h.holes.iter().find(|x| x.features == ["e"]).unwrap();
    is(cut.diameter, 5.0);
    is(cut.depth, 20.0);
    assert_eq!((&cut.thread, cut.doubt), (&Thread::Unknown, None));
    through_step(&mut s, dir.path());
    let back = holes(&mut s, "back");
    assert!(back.unsure.is_empty() && back.holes.len() == 2, "{back:?}");
    for x in &back.holes {
        is(x.diameter, 5.0);
        is(x.depth, 20.0);
        assert_eq!(x.thread, Thread::Unknown);
        assert!(x.members[0].starts_with("back/"), "{x:?}");
    }
}

#[test]
fn patterns_and_mirrors_give_each_hole() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0]]);
    hole(&mut s, "h", "p1", json!({"spec": TAPPED}));
    add(
        &mut s,
        "p",
        json!({"type": "pattern", "id": "row", "features": ["h"], "direction": "x",
        "spacing": 12, "count": 3}),
    );
    add(
        &mut s,
        "p",
        json!({"type": "mirror", "id": "m", "solid": "b", "plane": "yz"}),
    );
    let h = holes(&mut s, "p");
    assert_eq!(h.holes.len(), 6, "{h:?}");
    for x in &h.holes {
        is(x.depth, 16.0);
        let Thread::Known {
            length,
            plain: Plain::Below(plain),
            ..
        } = x.thread
        else {
            panic!("{x:?}")
        };
        is(length, 12.0);
        is(plain, 4.0);
        assert_eq!(x.features, ["h"]);
    }
}

/// A slot's round ends are half a turn, a pocket's corners a quarter; a
/// bore opened by a narrow slot is most of one, and may be a hole.
#[test]
fn round_ends_arent_holes_and_an_opened_bore_cant_be_said() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0]]);
    let cut = |s: &mut Session, f: Value| {
        let mut f = f;
        f["operation"] = json!("cut");
        f["targets"] = json!(["b"]);
        add(s, "p", f);
    };
    // A slot: two round ends and the box between them.
    for (n, x) in [("s1", 20), ("s2", 35)] {
        cut(
            &mut s,
            json!({"type": "cylinder", "id": n, "params": {"radius": 3, "height": 30},
            "placement": {"origin": [x, 30, 0]}}),
        );
    }
    cut(
        &mut s,
        json!({"type": "box", "id": "mid", "params": {"x": 15, "y": 6, "z": 30},
        "placement": {"origin": [20, 27, 0]}}),
    );
    let h = holes(&mut s, "p");
    assert!(h.holes.is_empty() && h.unsure.is_empty(), "{h:?}");
    // A bore with a 2 mm slit out of the side of the block.
    cut(
        &mut s,
        json!({"type": "cylinder", "id": "bore", "params": {"radius": 4, "height": 30},
        "placement": {"origin": [50, 12, 0]}}),
    );
    cut(
        &mut s,
        json!({"type": "box", "id": "slit", "params": {"x": 2, "y": 12, "z": 30},
        "placement": {"origin": [49, 0, 0]}}),
    );
    let h = holes(&mut s, "p");
    assert!(h.holes.is_empty(), "{h:?}");
    assert_eq!(h.unsure.len(), 1);
    assert_eq!(
        (h.unsure[0].features.as_slice(), h.unsure[0].whole),
        (&["bore".to_owned()][..], false)
    );
}

/// Two walls of one size on one line: with a gap between them they may be
/// one drilling, so the depth runs from one wall's length to both's; with
/// material between them they are two holes.
#[test]
fn walls_in_line_are_told_apart_by_what_is_between_them() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0]]);
    let cyl = |s: &mut Session, n: &str, x: i32, z: i32, h: i32| {
        add(
            s,
            "p",
            json!({"type": "cylinder", "id": n, "operation": "cut", "targets": ["b"],
            "params": {"radius": 1, "height": h}, "placement": {"origin": [x, 20, z]}}),
        );
    };
    cyl(&mut s, "low", 15, 0, 12);
    cyl(&mut s, "high", 15, 18, 12);
    cyl(&mut s, "all", 45, 0, 30);
    // A slot through the second, 6 mm high.
    add(
        &mut s,
        "p",
        json!({"type": "box", "id": "gap", "operation": "cut", "targets": ["b"],
        "params": {"x": 20, "y": 40, "z": 6}, "placement": {"origin": [35, 0, 12]}}),
    );
    let h = holes(&mut s, "p");
    assert_eq!(h.holes.len(), 4, "{h:?}");
    for x in &h.holes {
        if x.features == ["all"] {
            assert!(x.doubt.is_some());
            is(ryukei::interval::Interval::point(x.depth.lo()), 12.0);
            is(ryukei::interval::Interval::point(x.depth.hi()), 30.0);
        } else {
            assert_eq!(x.doubt, None);
            is(x.depth, 12.0);
        }
    }
    // 12 mm is under 10 diameters, 30 is over: it can't be said.
    let v = must(
        &mut s,
        "mfg.check",
        json!({"part": "p", "process": "cnc", "method": "turned"}),
    );
    assert_eq!(
        (&v["verdict"], &v["cannot_say"]),
        (&json!("cannot_say"), &json!(1)),
        "{v}"
    );
}

#[test]
fn half_a_part_is_never_judged() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0]]);
    hole(
        &mut s,
        "h",
        "p1",
        json!({"diameter": 1, "depth": {"blind": 20}}),
    );
    let empty = {
        must(&mut s, "part.create", json!({"part": "empty"}));
        holes(&mut s, "empty")
    };
    assert_eq!((empty.unsure.len(), empty.unsure[0].whole), (1, true));
    // A fillet far larger than the block.
    let b = must(&mut s, "inspect", json!({"part": "p", "feature": "b"}));
    let edge = format!(
        "p/b/{}",
        b["bodies"][0]["edges"][0]["name"].as_str().unwrap()
    );
    add(
        &mut s,
        "p",
        json!({"type": "fillet", "id": "bad", "radius": 500, "edges": [edge]}),
    );
    let h = holes(&mut s, "p");
    assert!(h.holes.is_empty(), "{h:?}");
    assert!(h.unsure[0].reason.contains("feature bad failed"), "{h:?}");
    let v = must(&mut s, "mfg.check", json!({"part": "p", "process": "cnc"}));
    assert_eq!(v["verdict"], "cannot_say");
}

/// Four ⌀2 holes 25 deep (12.5 diameters), one ⌀1 through and an M6
/// thread 20 long with 1 mm below it.
fn faulty(s: &mut Session) {
    block(
        s,
        "p",
        &[
            [10.0, 10.0],
            [25.0, 10.0],
            [40.0, 10.0],
            [10.0, 28.0],
            [25.0, 28.0],
            [40.0, 28.0],
        ],
    );
    add(
        s,
        "p",
        json!({"type": "hole", "id": "deep", "sketch": "s",
        "points": ["p1", "p2", "p3", "p4"], "diameter": 2, "depth": {"blind": 25}}),
    );
    hole(
        s,
        "tiny",
        "p5",
        json!({"diameter": 1, "depth": {"blind": 5}}),
    );
    hole(
        s,
        "tap",
        "p6",
        json!({"spec": "M6x1.0-6H 20 DEEP, DRILL 21 DEEP"}),
    );
}

fn codes(v: &Value) -> Vec<&str> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap())
        .collect()
}

fn finding<'a>(v: &'a Value, code: &str) -> &'a Value {
    let all = v["findings"].as_array().unwrap();
    all.iter()
        .find(|f| f["code"] == code)
        .unwrap_or_else(|| panic!("no {code}: {v}"))
}

#[test]
fn a_check_says_what_is_past_which_limit_and_where_it_is_from() {
    let (dir, mut s) = project();
    faulty(&mut s);
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "cnc", "method": "milled"}),
    );
    let before = tree(dir.path());
    let v = must(
        &mut s,
        "mfg.check",
        json!({"part": "p", "profile": "jlccnc"}),
    );
    assert_eq!(
        codes(&v),
        [
            "mfg_drill_diameter",
            "mfg_hole_depth",
            "mfg_thread_depth",
            "mfg_thread_depth"
        ],
        "{v}"
    );
    assert_eq!(
        (&v["verdict"], &v["passed"], &v["warnings"]),
        (&json!("fault"), &json!(true), &json!(4))
    );
    let deep = finding(&v, "mfg_hole_depth");
    assert_eq!(
        (&deep["count"], &deep["features"]),
        (&json!(4), &json!(["deep"]))
    );
    assert_eq!(deep["measured"]["depth"], "25 mm");
    assert_eq!(deep["limit"]["value"], "20 mm");
    // The shop publishes none, so the generic one is named.
    assert_eq!(deep["limit"]["profile"], "generic");
    assert_eq!(
        finding(&v, "mfg_thread_depth")["limit"]["profile"],
        "jlccnc"
    );
    assert_eq!(
        deep["message"],
        "4 holes of deep, 2 mm across, are 25 mm deep, measured right through; generic advises at most 20 mm"
    );
    for f in v["findings"].as_array().unwrap() {
        assert!(
            f["limit"]["source"]
                .as_str()
                .unwrap()
                .starts_with("https://"),
            "{f}"
        );
        assert_eq!(f["limit"]["read"].as_str().unwrap().len(), 10);
    }
    let ids: std::collections::BTreeSet<&str> = v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 4);
    assert!(
        v["not_covered"]
            .as_array()
            .unwrap()
            .contains(&json!("inner_edge_radius"))
    );
    // The same after an unrelated edit and in a new session, and nothing
    // was written.
    assert_eq!(tree(dir.path()), before);
    add(
        &mut s,
        "p",
        json!({"type": "box", "id": "lug", "operation": "join", "targets": ["b"],
        "params": {"x": 5, "y": 5, "z": 5}, "placement": {"origin": [60, 0, 0]}}),
    );
    let mut again = Session::open(dir.path()).unwrap();
    let w = must(
        &mut again,
        "mfg.check",
        json!({"part": "p", "profile": "jlccnc"}),
    );
    let list = |v: &Value| -> Vec<Value> {
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["id"].clone())
            .collect()
    };
    assert_eq!(list(&w), list(&v));
}

#[test]
fn a_sound_part_is_clear_of_these_rules_only() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0], [25.0, 10.0]]);
    // Exactly at the limit is clear.
    hole(
        &mut s,
        "h",
        "p1",
        json!({"diameter": 2, "depth": {"blind": 20}}),
    );
    hole(
        &mut s,
        "t",
        "p2",
        json!({"spec": "M6x1.0-6H 18 DEEP, DRILL 21 DEEP"}),
    );
    let v = must(&mut s, "mfg.check", json!({"part": "p", "process": "cnc"}));
    assert_eq!(
        (&v["verdict"], codes(&v).len()),
        (&json!("clear"), 0),
        "{v}"
    );
    assert!(
        v["message"]
            .as_str()
            .unwrap()
            .starts_with("clear of these rules")
    );
    assert_eq!(v["allowance_m"], json!(1e-8));
    assert_eq!(v["rules"].as_array().unwrap().len(), 5);
}

#[test]
fn an_error_fails_the_check_with_its_report() {
    let (_dir, mut s) = project();
    faulty(&mut s);
    let ask = request::Ask {
        part: Some("p".into()),
        process: Some("cnc".into()),
        ..Default::default()
    };
    let mut p = profile::resolve("generic").unwrap();
    let key = ("cnc".to_owned(), "hole_depth".to_owned());
    p.limits.get_mut(&key).unwrap()[0].file.level = Level::Least;
    let e = request::against(&mut s, &ask, &p).unwrap_err();
    assert_eq!(json!(e.code), json!("check_failed"));
    assert_eq!(
        (&e.details["errors"], &e.details["passed"]),
        (&json!(1), &json!(false))
    );
    assert_eq!(e.details["findings"][0]["code"], "mfg_hole_depth");
    assert_eq!(e.details["findings"][0]["measured"]["depth"], "25 mm");
}

/// Without a process nothing is guessed: each way is offered as a request
/// that is accepted as it is, a bent sheet's own first.
#[test]
fn a_part_that_says_no_process_is_offered_every_one() {
    let (_dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0]]);
    must(&mut s, "part.create", json!({"part": "flat"}));
    add(
        &mut s,
        "flat",
        json!({"type": "box", "id": "b", "params": {"x": 60, "y": 40, "z": 1.5}}),
    );
    bent(&mut s, "tray");
    for (part, first) in [("p", "cnc"), ("flat", "cnc"), ("tray", "sheet_metal")] {
        let v = must(&mut s, "mfg.check", json!({"part": part}));
        assert_eq!(
            (&v["verdict"], codes(&v)),
            (&json!("cannot_say"), vec!["mfg_intent_missing"]),
            "{v}"
        );
        let f = &v["findings"][0];
        let fixes = f["fixes"].as_array().unwrap();
        assert_eq!(
            (fixes.len(), &fixes[0]["params"]["process"]),
            (5, &json!(first)),
            "{part}"
        );
        assert_eq!(
            f["message"].as_str().unwrap().contains("sheet"),
            first == "sheet_metal",
            "{f}"
        );
        for x in fixes {
            must(&mut s, x["method"].as_str().unwrap(), x["params"].clone());
            let v = must(&mut s, "mfg.check", json!({"part": part}));
            assert!(!codes(&v).contains(&"mfg_intent_missing"), "{x}: {v}");
            must(
                &mut s,
                "manufacture.set",
                json!({"part": part, "process": "", "method": ""}),
            );
        }
    }
}

/// An L of 1.5 mm sheet: a base flange and one edge flange.
fn bent(s: &mut Session, part: &str) {
    must(s, "part.create", json!({"part": part}));
    add(s, part, json!({"type": "sketch", "id": "s", "plane": "xy"}));
    let at = [[0, 0], [60, 0], [60, 40], [0, 40]];
    let mut ops = Vec::new();
    for (i, at) in at.iter().enumerate() {
        ops.push(json!({"op": "add", "id": format!("p{}", i + 1), "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    for i in 0..4 {
        ops.push(
            json!({"op": "add", "id": format!("l{}", i + 1), "type": "line",
            "start": format!("p{}", i + 1), "end": format!("p{}", (i + 1) % 4 + 1)}),
        );
    }
    must(
        s,
        "sketch.edit",
        json!({"part": part, "sketch": "s", "ops": ops}),
    );
    add(
        s,
        part,
        json!({"type": "base_flange", "id": "plate", "sketch": "s",
        "thickness": "1.5 mm", "radius": "1 mm", "allowance": {"k_factor": "0.44"}}),
    );
    let b = must(s, "inspect", json!({"part": part, "feature": "plate"}))["bodies"][0].clone();
    let list = |k: &str| b[k].as_array().unwrap().clone();
    let corner = |y: f64| {
        let near = |v: &Value, k: usize, x: f64| (v["point"][k].as_f64().unwrap() - x).abs() < 1e-9;
        let all = list("vertices");
        let v = all
            .iter()
            .find(|v| near(v, 0, 0.06) && near(v, 1, y) && near(v, 2, 0.0015));
        v.unwrap()["name"].clone()
    };
    let (a, z) = (corner(0.0), corner(0.04));
    let edges = list("edges");
    let rim = edges
        .iter()
        .find(|e| (e["start"] == a && e["end"] == z) || (e["start"] == z && e["end"] == a));
    let rim = format!("{part}/plate/{}", rim.unwrap()["name"].as_str().unwrap());
    add(
        s,
        part,
        json!({"type": "flange", "id": "f", "edges": [rim], "angle": "90 deg", "length": "20 mm"}),
    );
}

#[test]
fn every_part_that_says_how_it_is_made_is_checked() {
    let (_dir, mut s) = project();
    faulty(&mut s);
    block(&mut s, "q", &[[10.0, 10.0]]);
    let v = must(&mut s, "mfg.check", json!({}));
    assert_eq!(
        (&v["verdict"], &v["unstated"]["count"]),
        (&Value::Null, &json!(2)),
        "{v}"
    );
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "cnc"}),
    );
    must(&mut s, "part.create", json!({"part": "r"}));
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "r", "process": "print"}),
    );
    must(&mut s, "part.create", json!({"part": "bolt"}));
    must(
        &mut s,
        "props.set",
        json!({"part": "bolt", "properties": {"make_buy": "buy"}}),
    );
    must(
        &mut s,
        "part.create",
        json!({"part": "a", "kind": "assembly"}),
    );
    add(
        &mut s,
        "a",
        json!({"type": "instance", "id": "i1", "of": "p", "fixed": true}),
    );
    let v = must(&mut s, "mfg.check", json!({}));
    assert_eq!(
        v["parts"],
        json!([{"part": "p", "process": "cnc", "verdict": "fault"},
                                  {"part": "r", "process": "print", "verdict": "cannot_say"}])
    );
    assert_eq!(v["unstated"], json!({"count": 1, "parts": ["q"]}));
    assert_eq!(
        finding(&v, "mfg_cannot_say")["reason"],
        "no rules for this process yet"
    );
    // An assembly and a bought part are refused, the made ones named.
    let e = call(&mut s, "mfg.check", json!({"part": "a"})).unwrap_err();
    assert_eq!(
        (json!(e.code), &e.details["places"]),
        (json!("invalid_param"), &json!(["p"]))
    );
    let e = call(&mut s, "mfg.check", json!({"part": "bolt"})).unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
}

#[test]
fn refusals_name_what_is_wrong() {
    let (dir, mut s) = project();
    block(&mut s, "p", &[[10.0, 10.0]]);
    for (ask, param) in [
        (json!({"part": "p", "profile": "acme"}), "profile"),
        (json!({"part": "p", "process": "laser"}), "process"),
        (
            json!({"part": "p", "process": "print", "method": "milled"}),
            "method",
        ),
        (json!({"part": "p", "method": "milled"}), "method"),
        (json!({"process": "cnc"}), "process"),
    ] {
        let e = call(&mut s, "mfg.check", ask.clone()).unwrap_err();
        assert_eq!(
            (json!(e.code), &e.details["param"]),
            (json!("invalid_param"), &json!(param)),
            "{ask}"
        );
    }
    let at = dir.path().join("parts/p/manufacture.json");
    std::fs::write(&at, r#"{"format": 9, "kind": "ryucad.manufacture"}"#).unwrap();
    s.reload().unwrap();
    for ask in [json!({"part": "p"}), json!({})] {
        let e = call(&mut s, "mfg.check", ask).unwrap_err();
        assert_eq!(
            (json!(e.code), &e.details["path"]),
            (json!("format_too_new"), &json!("parts/p/manufacture.json"))
        );
    }
}

#[test]
fn a_finding_lists_ten_names_unless_all_are_asked() {
    let (_dir, mut s) = project();
    let at: Vec<[f64; 2]> = (0..12).map(|i| [4.0 + 4.0 * f64::from(i), 10.0]).collect();
    block(&mut s, "p", &at);
    let points: Vec<String> = (1..=12).map(|i| format!("p{i}")).collect();
    add(
        &mut s,
        "p",
        json!({"type": "hole", "id": "h", "sketch": "s", "points": points,
        "diameter": 1, "depth": {"blind": 3}}),
    );
    let v = must(&mut s, "mfg.check", json!({"part": "p", "process": "cnc"}));
    let f = &v["findings"][0];
    assert_eq!(
        (f["of"].as_array().unwrap().len(), &f["more"], &f["count"]),
        (10, &json!(2), &json!(12))
    );
    let v = must(
        &mut s,
        "mfg.check",
        json!({"part": "p", "process": "cnc", "all": true}),
    );
    assert_eq!(v["findings"][0]["of"].as_array().unwrap().len(), 12);
    assert_eq!(v["findings"][0]["id"], f["id"]);
}

#[test]
fn an_older_revision_is_judged_as_it_was() {
    let (dir, mut s) = project();
    let git = |args: &[&str]| {
        let ok = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .status()
            .unwrap();
        assert!(ok.success(), "{args:?}");
    };
    faulty(&mut s);
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "cnc"}),
    );
    must(
        &mut s,
        "props.set",
        json!({"part": "p", "properties": {"number": "P-1"}}),
    );
    git(&["init", "-q", "-b", "main"]);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "start"]);
    must(&mut s, "release.propose", json!({"part": "p"}));
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "p A"]);
    must(
        &mut s,
        "feature.edit",
        json!({"part": "p", "id": "deep", "depth": {"blind": 10}}),
    );
    let now = must(&mut s, "mfg.check", json!({"part": "p"}));
    assert!(!codes(&now).contains(&"mfg_hole_depth"), "{now}");
    let then = must(&mut s, "mfg.check", json!({"part": "p", "rev": "HEAD"}));
    assert!(codes(&then).contains(&"mfg_hole_depth"), "{then}");
    assert!(then["commit"].is_string());
}

#[test]
fn profiles_are_listed_and_shown_with_their_pages() {
    let (_dir, mut s) = project();
    let v = must(&mut s, "mfg.profiles", json!({}));
    let names: Vec<&str> = v["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["generic", "jlccnc"]);
    let v = must(&mut s, "mfg.profiles", json!({"name": "jlccnc"}));
    assert_eq!(v["base"], "generic");
    let limits = v["limits"].as_array().unwrap();
    for rule in ["hole_depth", "drill_diameter", "thread_depth"] {
        assert!(limits.iter().any(|l| l["rule"] == rule), "{rule}: {v}");
    }
    for l in limits {
        assert!(l["source"].is_string() && l["read"].is_string(), "{l}");
    }
    assert_eq!(v["file"]["kind"], "ryucad.mfg_profile");
    let e = call(&mut s, "mfg.profiles", json!({"name": "acme"})).unwrap_err();
    assert_eq!(e.details["known"], json!(["generic", "jlccnc"]));
}
