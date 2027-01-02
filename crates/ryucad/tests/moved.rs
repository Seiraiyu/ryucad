//! An edit that gives a saved reference's name to another edge, vertex or
//! face says so (#2950): the answer carries `reference_moved` with the
//! twin to refer to, and ordinary edits say nothing.

mod common;

use common::{must, project};
use ryucad::session::Session;
use serde_json::{Value, json};
use std::collections::BTreeMap;

fn add(s: &mut Session, mut f: Value) -> Value {
    f["part"] = json!("p");
    must(s, "feature.add", f)
}

fn edit(s: &mut Session, id: &str, mut f: Value) -> Value {
    f["part"] = json!("p");
    f["id"] = json!(id);
    must(s, "feature.edit", f)
}

fn moved(v: &Value) -> Vec<Value> {
    v["warnings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["code"] == "reference_moved")
        .cloned()
        .collect()
}

/// A post of radius 20 cut by a box whose wall stands at x = `wall` from
/// y = `from` to `to` (mm): the wall meets the post's side along an edge
/// at each end it reaches.
fn cut(s: &mut Session, wall: f64, from: f64, to: f64) {
    add(
        s,
        json!({"type": "cylinder", "id": "c", "params": {"radius": 20, "height": 10}}),
    );
    add(
        s,
        json!({"type": "box", "id": "k", "params": {"x": 60, "y": to - from, "z": 20},
               "placement": {"origin": [wall, from, -5]}}),
    );
    add(
        s,
        json!({"type": "boolean", "id": "b", "op": "subtract", "target": "c", "tools": ["k"]}),
    );
}

fn recut(s: &mut Session, wall: f64, from: f64, to: f64) -> Value {
    edit(
        s,
        "k",
        json!({"params": {"x": 60, "y": to - from, "z": 20}, "placement": {"origin": [wall, from, -5]}}),
    )
}

/// The upright edges between the wall at x = `wall` and the post's side,
/// by the side of y they are on.
fn uprights(s: &mut Session, wall: f64) -> BTreeMap<bool, String> {
    let b = must(s, "inspect", json!({"part": "p", "feature": "b"}))["bodies"][0].clone();
    let at: BTreeMap<&str, Vec<f64>> = b["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let p = v["point"].as_array().unwrap();
            (
                v["name"].as_str().unwrap(),
                p.iter().map(|x| x.as_f64().unwrap() * 1e3).collect(),
            )
        })
        .collect();
    b["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let (p, q) = (&at[e["start"].as_str()?], &at[e["end"].as_str()?]);
            let side = (400.0 - wall * wall).sqrt();
            ((p[0] - wall).abs() < 1e-6
                && (p[1] - q[1]).abs() < 1e-6
                && (p[1].abs() - side).abs() < 1e-5)
                .then(|| (p[1] > 0.0, e["name"].as_str().unwrap().to_owned()))
        })
        .collect()
}

fn round(s: &mut Session, edge: &str) {
    add(
        s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": [format!("p/c/{edge}")]}),
    );
}

#[test]
fn a_fillet_whose_edge_becomes_the_other_one_is_told() {
    for wall in [10.0, -5.0] {
        let (_d, mut s) = project();
        cut(&mut s, wall, -30.0, 0.0);
        let was = uprights(&mut s, wall)[&false].clone();
        round(&mut s, &was);
        let w = moved(&recut(&mut s, wall, -30.0, 30.0));
        assert_eq!(w.len(), 1, "wall {wall}: {w:?}");
        let now = uprights(&mut s, wall);
        assert_eq!(now[&true], was);
        assert_eq!(w[0]["feature"], "f");
        assert_eq!(w[0]["role"], "groups.0.edges.0");
        assert_eq!(w[0]["reference"], format!("p/c/{was}"));
        assert_eq!(w[0]["twin"], format!("p/c/{}", now[&false]));
        assert!(
            w[0]["was_m"][1].as_f64().unwrap() < 0.0 && w[0]["now_m"][1].as_f64().unwrap() > 0.0
        );
        // Said once; and referring to the twin puts the fillet back.
        let r = edit(
            &mut s,
            "f",
            json!({"groups": [{"edges": [w[0]["twin"]], "radius": 1}]}),
        );
        assert!(moved(&r).is_empty(), "{r}");
    }
}

#[test]
fn a_fillet_that_stays_or_moves_with_its_part_is_not_told() {
    // The crossing added is numbered after the one named.
    let (_d, mut s) = project();
    cut(&mut s, 10.0, 0.0, 30.0);
    let was = uprights(&mut s, 10.0)[&true].clone();
    round(&mut s, &was);
    let r = recut(&mut s, 10.0, -30.0, 30.0);
    assert_eq!(uprights(&mut s, 10.0)[&true], was);
    assert!(moved(&r).is_empty(), "{r}");
    // Both are there and the wall moves, however far.
    for wall in [9.0, 15.0, 19.5, -19.5, 0.0] {
        let r = recut(&mut s, wall, -30.0, 30.0);
        assert_eq!(uprights(&mut s, wall)[&true], was);
        assert!(moved(&r).is_empty(), "wall {wall}: {r}");
    }
}

#[test]
fn a_wall_moved_as_it_grows_is_told_all_the_same() {
    let (_d, mut s) = project();
    cut(&mut s, 10.0, -30.0, 0.0);
    let was = uprights(&mut s, 10.0)[&false].clone();
    round(&mut s, &was);
    let w = moved(&recut(&mut s, 11.0, -30.0, 30.0));
    assert_eq!(w.len(), 1, "{w:?}");
}

#[test]
fn two_that_change_places_in_one_fillet_are_not_told() {
    // The post is cut through, and both crossings are rounded; the box
    // turned end for end names them the other way about, or doesn't.
    let (_d, mut s) = project();
    cut(&mut s, 10.0, -30.0, 30.0);
    let both = uprights(&mut s, 10.0);
    let edges: Vec<String> = both.values().map(|e| format!("p/c/{e}")).collect();
    add(
        &mut s,
        json!({"type": "fillet", "id": "f", "radius": 1, "edges": edges}),
    );
    let r = edit(
        &mut s,
        "k",
        json!({"params": {"x": 60, "y": 60, "z": 20},
               "placement": {"origin": [10, 30, 15], "z": [0, 0, -1], "x": [1, 0, 0]}}),
    );
    assert!(moved(&r).is_empty(), "{r}");
}

/// A post cut short of one side, rounded at the crossing it has, its tool's
/// reach a parameter.
fn jumpy() -> (tempfile::TempDir, Session, String) {
    let (d, mut s) = project();
    cut(&mut s, 10.0, -30.0, 0.0);
    let was = uprights(&mut s, 10.0)[&false].clone();
    round(&mut s, &was);
    (d, s, was)
}

#[test]
fn an_undo_of_the_jump_is_not_told_and_its_redo_is() {
    let (_d, mut s, _) = jumpy();
    assert_eq!(moved(&recut(&mut s, 10.0, -30.0, 30.0)).len(), 1);
    // Nothing more to say while it stays there.
    assert!(moved(&recut(&mut s, 10.0, -30.0, 31.0)).is_empty());
    assert!(moved(&recut(&mut s, 10.0, -30.0, 0.0)).is_empty());
    assert_eq!(moved(&recut(&mut s, 10.0, -30.0, 30.0)).len(), 1);
}

#[test]
fn a_refused_edit_says_nothing_later() {
    let (_d, mut s, _) = jumpy();
    let edit = json!({"part": "p", "id": "k", "params": {"x": 60, "y": 60, "z": 20},
        "expected_revision": "not it"});
    assert!(common::call(&mut s, "feature.edit", edit).is_err());
    let v = must(&mut s, "inspect", json!({"part": "p"}));
    assert!(moved(&v).is_empty(), "{v}");
}

#[test]
fn a_batch_and_a_file_changed_outside_are_told() {
    let op = |to: f64| {
        json!({"ops": [{"method": "feature.edit", "params": {"part": "p", "id": "k",
            "params": {"x": 60, "y": to + 30.0, "z": 20}}}]})
    };
    let (d, mut s, _) = jumpy();
    let mut dry = op(30.0);
    dry["dry_run"] = json!(true);
    must(&mut s, "batch", dry);
    let v = must(&mut s, "batch", op(30.0));
    let v = if moved(&v).is_empty() {
        must(&mut s, "inspect", json!({"part": "p"}))
    } else {
        v
    };
    assert_eq!(moved(&v).len(), 1, "{v}");

    // And by hand, a raw answer coming first.
    drop((d, s));
    let (d, mut s, _) = jumpy();
    let file = d.path().join("parts/p/features/k.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let mut f: Value = serde_json::from_str(&text).unwrap();
    f["params"]["y"] = json!("60 mm");
    std::fs::write(&file, f.to_string()).unwrap();
    must(&mut s, "rebuild", json!({"part": "p"}));
    let v = must(&mut s, "inspect", json!({"part": "p"}));
    assert_eq!(moved(&v).len(), 1, "{v}");
}

fn copy(from: &std::path::Path, to: &std::path::Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

/// The pointers of every length or angle written as a number and a unit.
fn lengths(v: &Value, at: &str, out: &mut Vec<String>) {
    match v {
        Value::String(s) => {
            if let Some((n, unit)) = s.split_once(' ')
                && n.parse::<f64>().is_ok()
                && matches!(unit, "mm" | "cm" | "m" | "in" | "deg")
            {
                out.push(at.to_owned());
            }
        }
        Value::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                lengths(v, &format!("{at}/{i}"), out);
            }
        }
        Value::Object(o) => {
            for (k, v) in o {
                lengths(v, &format!("{at}/{k}"), out);
            }
        }
        _ => {}
    }
}

/// Seeded ordinary edits of the committed corpus: one length of a feature
/// or a parameter made larger or smaller, then put back. `RYUCAD_EDITS`
/// makes more of them for each project.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in debug builds")]
fn ordinary_edits_of_the_corpus_are_not_told() {
    let edits: usize = std::env::var("RYUCAD_EDITS").map_or(6, |v| v.parse().expect("a count"));
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus");
    let mut projects: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.join("ryucad.json").exists())
        .collect();
    projects.sort();
    let (mut told, mut done, mut failed) = (Vec::new(), 0, 0);
    for (i, project) in projects.iter().enumerate() {
        let name = project.file_name().unwrap().to_str().unwrap();
        let dir = tempfile::tempdir().unwrap();
        copy(project, dir.path());
        let mut files = Vec::new();
        for part in std::fs::read_dir(dir.path().join("parts")).unwrap() {
            let part = part.unwrap().path();
            files.push(part.join("parameters.json"));
            if let Ok(d) = std::fs::read_dir(part.join("features")) {
                files.extend(d.map(|e| e.unwrap().path()));
            }
        }
        files.sort();
        let mut places = Vec::new();
        for f in files {
            let Ok(text) = std::fs::read_to_string(&f) else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&text) else {
                continue;
            };
            let mut at = Vec::new();
            lengths(&v, "", &mut at);
            places.extend(at.into_iter().map(|a| (f.clone(), a)));
        }
        let mut s = Session::open(dir.path()).unwrap();
        must(&mut s, "rebuild", json!({}));
        assert!(moved(&must(&mut s, "part.list", json!({}))).is_empty());
        let mut seed = 0x9e37_79b9_7f4a_7c15_u64.wrapping_mul(i as u64 + 1);
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n
        };
        for _ in 0..edits {
            let (file, at) = &places[next(places.len())];
            let by = [0.5, 0.8, 0.9, 0.98, 1.02, 1.1, 1.25, 1.5][next(8)];
            let text = std::fs::read_to_string(file).unwrap();
            let mut v: Value = serde_json::from_str(&text).unwrap();
            let x = v.pointer_mut(at).unwrap();
            let (n, unit) = x.as_str().unwrap().split_once(' ').unwrap();
            let n: f64 = n.parse().unwrap();
            let n = if n == 0.0 { by - 1.0 } else { n * by };
            *x = json!(format!("{n:.4} {unit}"));
            let to = x.clone();
            for (t, way) in [(v.to_string(), "there"), (text, "back")] {
                std::fs::write(file, t).unwrap();
                // A raw answer, or a refusal: what it meets is kept.
                let built = common::call(&mut s, "rebuild", json!({}));
                failed += usize::from(built.is_err());
                let said = moved(&must(&mut s, "part.list", json!({})));
                let file = file.strip_prefix(dir.path()).unwrap().display();
                told.extend(
                    said.iter()
                        .map(|w| format!("{name} {file} {at} to {to}, {way}: {w}")),
                );
            }
            done += 1;
        }
    }
    eprintln!(
        "{done} edits, {failed} rebuilds refused, {} told",
        told.len()
    );
    assert!(told.is_empty(), "{}", told.join("\n"));
}

#[test]
fn a_part_turned_end_for_end_is_not_told() {
    let (_d, mut s) = project();
    cut(&mut s, 10.0, -30.0, 30.0);
    let low = uprights(&mut s, 10.0)[&false].clone();
    round(&mut s, &low);
    // Flipped about the x axis: the low crossing is where the high one was.
    let v = must(
        &mut s,
        "batch",
        json!({"ops": [
            {"method": "feature.edit", "params": {"part": "p", "id": "c",
                "placement": {"origin": [0, 0, 10], "z": [0, 0, -1], "x": [1, 0, 0]}}},
            {"method": "feature.edit", "params": {"part": "p", "id": "k",
                "placement": {"origin": [10, 30, 15], "z": [0, 0, -1], "x": [1, 0, 0]}}},
        ]}),
    );
    assert_eq!(uprights(&mut s, 10.0)[&true], low);
    assert!(moved(&v).is_empty(), "{v}");
    let v = must(&mut s, "inspect", json!({"part": "p"}));
    assert!(moved(&v).is_empty(), "{v}");
}

#[test]
fn a_parameter_that_makes_it_jump_is_told() {
    let (_d, mut s) = project();
    let set = |s: &mut Session, v: &str| {
        must(
            s,
            "param.set",
            json!({"part": "p", "parameters": {"reach": v}}),
        )
    };
    set(&mut s, "30 mm");
    cut(&mut s, 10.0, -30.0, 0.0);
    edit(
        &mut s,
        "k",
        json!({"params": {"x": 60, "y": "reach", "z": 20}}),
    );
    let low = uprights(&mut s, 10.0)[&false].clone();
    round(&mut s, &low);
    let v = set(&mut s, "60 mm");
    let w = moved(&v).len() + moved(&must(&mut s, "inspect", json!({"part": "p"}))).len();
    assert_eq!(w, 1, "{v}");
}

#[test]
fn a_fillet_that_fails_and_comes_back_elsewhere_is_told() {
    let (_d, mut s, _) = jumpy();
    // The cutter goes clear of the post, and the fillet has no edge.
    let v = recut(&mut s, 10.0, 100.0, 130.0);
    assert!(moved(&v).is_empty(), "{v}");
    assert_eq!(moved(&recut(&mut s, 10.0, -30.0, 30.0)).len(), 1);
}

/// A seeded whole number below `n`.
struct Seeds(u64);

impl Seeds {
    fn next(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % n
    }
}

/// The body of `feature`, as `inspect` lists it.
fn body(s: &mut Session, feature: &str) -> Value {
    must(s, "inspect", json!({"part": "p", "feature": feature}))["bodies"][0].clone()
}

fn mm(v: &Value) -> Vec<f64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|x| x.as_f64().unwrap() * 1e3)
        .collect()
}

/// What the seeded parts said, against where the entities really are.
#[derive(Debug, Default)]
struct Tally {
    told: usize,
    wrong: usize,
    /// Jumped, and nothing said: back to where it was, with its part, or
    /// too near to call, as the guide says.
    quiet: usize,
    stayed: usize,
}

impl Tally {
    fn judge(&mut self, jumped: bool, told: bool) {
        match (jumped, told) {
            (true, true) => self.told += 1,
            (true, false) => self.quiet += 1,
            (false, true) => self.wrong += 1,
            (false, false) => self.stayed += 1,
        }
    }
}

/// The post of the tests above, moved about with its cutter, the wall
/// standing anywhere and reaching either crossing or both: a fillet on one
/// crossing and a point on its top vertex are told of when they change
/// sides, and never when they don't.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in debug builds")]
fn seeded_posts_are_told_of_jumps_alone() {
    let mut r = Seeds(0x2950);
    let (mut edges, mut points) = (Tally::default(), Tally::default());
    for _ in 0..40 {
        let (_d, mut s) = project();
        cut(&mut s, 10.0, -30.0, if r.next(2) == 0 { 0.0 } else { 30.0 });
        let b = body(&mut s, "b");
        let edge = uprights(&mut s, 10.0)[&false].clone();
        let low = 300f64.sqrt();
        let vertex = b["vertices"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| {
                let p = mm(&v["point"]);
                (p[0] - 10.0).abs() < 1e-6 && (p[1] + low).abs() < 1e-5 && p[2] > 9.0
            })
            .unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        add(
            &mut s,
            json!({"type": "point", "id": "q", "by": "of", "point": format!("p/c/{vertex}")}),
        );
        round(&mut s, &edge);
        // The side of the post each was last on.
        let (mut edge_low, mut vertex_low) = (true, true);
        let mut stood = [0.0, 0.0];
        for _ in 0..8 {
            let at = [r.next(200) as f64 - 100.0, r.next(200) as f64 - 100.0];
            let at = if r.next(4) == 0 { at } else { stood };
            let wall = [-12.0, 3.0, 9.0, 10.0, 10.5, 14.0][r.next(6)];
            let (from, to) = [(-30.0, 30.0), (-30.0, 0.0), (0.0, 30.0)][r.next(3)];
            let v = must(
                &mut s,
                "batch",
                json!({"ops": [
                    {"method": "feature.edit", "params": {"part": "p", "id": "c",
                        "placement": {"origin": [at[0], at[1], 0]}}},
                    {"method": "feature.edit", "params": {"part": "p", "id": "k",
                        "params": {"x": 60, "y": to - from, "z": 20},
                        "placement": {"origin": [at[0] + wall, at[1] + from, -5]}}},
                ]}),
            );
            let mut w = moved(&v);
            let b = body(&mut s, "b");
            w.extend(moved(&must(&mut s, "inspect", json!({"part": "p"}))));
            let said = |f: &str| w.iter().any(|w| w["feature"] == f);
            let y = |list: &str, name: &str, key: &str| {
                let v = b[list]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|e| e["name"] == name)?;
                Some(v[key].clone())
            };
            stood = at;
            let side = |v: &str| Some(mm(&y("vertices", v, "point")?)[1] < at[1]);
            if let Some(now) = side(&vertex) {
                points.judge(now != vertex_low, said("q"));
                vertex_low = now;
            }
            if let Some(now) = y("edges", &edge, "start").and_then(|v| side(v.as_str().unwrap())) {
                edges.judge(now != edge_low, said("f"));
                edge_low = now;
            }
        }
    }
    eprintln!("edges {edges:?}\npoints {points:?}");
    assert_eq!((edges.wrong, points.wrong), (0, 0));
    assert!(edges.told > 10 && points.told > 10);
}

/// A block whose top is cut into pieces by slots that reach across it or
/// don't: an extracted piece is told of when its name goes to another.
#[test]
#[cfg_attr(debug_assertions, ignore = "slow in debug builds")]
fn seeded_split_faces_are_told_of_jumps_alone() {
    let mut r = Seeds(0x608);
    let (mut faces, mut edges) = (Tally::default(), Tally::default());
    for n in 0..60 {
        let (_d, mut s) = project();
        add(
            &mut s,
            json!({"type": "box", "id": "c", "params": {"x": 60, "y": 40, "z": 10}}),
        );
        // A box's two walls name the pieces beside it apart; a round slot's
        // one wall doesn't.
        let round_slot = n % 2 == 1;
        let slot = |i: usize, x: f64, y: f64| {
            if i == 0 && round_slot {
                json!({"params": {"radius": 3, "height": y},
                       "placement": {"origin": [x, -5, 10], "z": [0, 1, 0], "x": [1, 0, 0]}})
            } else {
                json!({"params": {"x": 2, "y": y, "z": 20}, "placement": {"origin": [x, -5, 5]}})
            }
        };
        const AT: [[f64; 3]; 2] = [[-100.0, 1.0, 20.0], [-100.0, 30.0, 40.0]];
        let mut at = [
            (AT[0][1 + r.next(2)], 50.0),
            (40.0, [20.0, 50.0][r.next(2)]),
        ];
        for (i, (x, y)) in at.into_iter().enumerate() {
            let mut f = slot(i, x, y);
            f["type"] = json!(if i == 0 && round_slot {
                "cylinder"
            } else {
                "box"
            });
            f["id"] = json!(["k", "l"][i]);
            add(&mut s, f);
        }
        add(
            &mut s,
            json!({"type": "boolean", "id": "b", "op": "subtract", "target": "c", "tools": ["k", "l"]}),
        );
        // The pieces of the top, and of its edge along y = 0: each name
        // with the x it reaches from and to.
        type Pieces = BTreeMap<String, (f64, f64)>;
        let pieces = |s: &mut Session| -> [Pieces; 2] {
            let b = body(s, "b");
            let point = |n: &Value| {
                let v = b["vertices"].as_array().unwrap();
                mm(&v.iter().find(|v| v["name"] == *n).unwrap()["point"])
            };
            let edges: Vec<(&Value, [Vec<f64>; 2])> = b["edges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|e| (e, [point(&e["start"]), point(&e["end"])]))
                .collect();
            let reach = |ends: &mut dyn Iterator<Item = &Vec<f64>>, on: &dyn Fn(&[f64]) -> bool| {
                let ends: Vec<&Vec<f64>> = ends.collect();
                let lo = ends.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
                let hi = ends.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
                (lo < hi && ends.iter().all(|p| on(p))).then_some((lo, hi))
            };
            let top = |p: &[f64]| (p[2] - 10.0).abs() < 1e-6;
            let text = |v: &Value| v["name"].as_str().unwrap().to_owned();
            let faces = b["faces"].as_array().unwrap().iter().filter_map(|f| {
                if f["surface"]["type"] != "plane" {
                    return None;
                }
                let of = |e: &Value| e["faces"].as_array().unwrap().contains(&f["name"]);
                let mut ends = edges.iter().filter(|(e, _)| of(e)).flat_map(|(_, p)| p);
                Some((text(f), reach(&mut ends, &top)?))
            });
            let front = edges.iter().filter_map(|(e, p)| {
                let on = |p: &[f64]| top(p) && p[1].abs() < 1e-6;
                // Not the round slot's own arc.
                let line = e["curve"]["type"] == "line";
                line.then(|| Some((text(e), reach(&mut p.iter(), &on)?)))?
            });
            [faces.collect(), front.collect()]
        };
        let [tops, fronts] = pieces(&mut s);
        let (name, &(lo, hi)) = tops.iter().nth(r.next(tops.len())).unwrap();
        let (edge, &(elo, ehi)) = fronts.iter().nth(r.next(fronts.len())).unwrap();
        // Where each last was: one that still overlaps that hasn't jumped.
        let mut was = [(lo, hi), (elo, ehi)];
        add(
            &mut s,
            json!({"type": "extract", "id": "x", "faces": [format!("p/c/{name}")]}),
        );
        round(&mut s, edge);
        for _ in 0..8 {
            let i = r.next(2);
            at[i] = (AT[i][r.next(3)], [20.0, 50.0][r.next(2)]);
            let v = edit(&mut s, ["k", "l"][i], slot(i, at[i].0, at[i].1));
            let told = |f: &str| moved(&v).iter().any(|w| w["feature"] == f);
            let now = pieces(&mut s);
            for (k, (name, f)) in [(name, "x"), (edge, "f")].into_iter().enumerate() {
                if let Some(&(lo, hi)) = now[k].get(name) {
                    let jumped = hi <= was[k].0 || was[k].1 <= lo;
                    [&mut faces, &mut edges][k].judge(jumped, told(f));
                    was[k] = (lo, hi);
                }
            }
        }
    }
    eprintln!("faces {faces:?}\nedges {edges:?}");
    assert_eq!((faces.wrong, edges.wrong), (0, 0));
}

/// Review probe: a post drilled across by a cylinder, cone, slot box or two boxes at once.
#[test]
fn rv_cross() {
    let t0 = std::time::Instant::now();
    let secs: u64 = std::env::var("RV_SECS").map_or(20, |v| v.parse().unwrap());
    let from: u64 = std::env::var("RV_FROM").map_or(1, |v| v.parse().unwrap());
    let mut total: BTreeMap<String, Tally> = BTreeMap::new();
    let (mut seed, mut shown, mut norun, mut steps) = (from, 0, 0, 0);
    while t0.elapsed().as_secs() < secs {
        seed += 1;
        let mut r = Seeds(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        for _ in 0..3 { r.next(9); }
        let kind = ["cylinder", "cone", "box", "wedge"][r.next(4)];
        let (_d, mut s) = project();
        let post = r.next(3);
        let body_of = |x: f64, y: f64, z: f64, w: f64| match post {
            0 => json!({"type": "cylinder", "id": "c", "params": {"radius": w / 2.0, "height": 40}, "placement": {"origin": [x, y, z]}}),
            1 => json!({"type": "box", "id": "c", "params": {"x": w, "y": w, "z": 40}, "placement": {"origin": [x - w / 2.0, y - w / 2.0, z]}}),
            _ => json!({"type": "cone", "id": "c", "params": {"radius": w / 2.0, "top_radius": w / 2.0 - 4.0, "height": 40}, "placement": {"origin": [x, y, z]}}),
        };
        let tool = |x: f64, z: f64, a: f64, b: f64, q: f64, flip: bool, cy: f64| {
            let len = b - a;
            let (o, dir) = if flip { (b, -1) } else { (a, 1) };
            match kind {
                "cylinder" | "wedge" => json!({"type": "cylinder", "id": "k", "params": {"radius": q, "height": len}, "placement": {"origin": [x, cy + o, z], "z": [0, dir, 0], "x": [1, 0, 0]}}),
                "cone" => json!({"type": "cone", "id": "k", "params": {"radius": q, "top_radius": q * 0.7, "height": len}, "placement": {"origin": [x, cy + o, z], "z": [0, dir, 0], "x": [1, 0, 0]}}),
                _ => json!({"type": "box", "id": "k", "params": {"x": 2.0 * q, "y": len, "z": 2.0 * q}, "placement": {"origin": [x - q, cy + a, z - q]}}),
            }
        };
        let strip = |mut v: Value| { let o = v.as_object_mut().unwrap(); o.remove("type"); o.remove("id"); o.insert("part".into(), json!("p")); v };
        let reach = [(-40.0, 40.0), (-40.0, 0.0), (0.0, 40.0), (-40.0, 5.0)];
        let (a, b) = reach[r.next(4)];
        let mut st = (0.0, 0.0, 0.0, 30.0, 0.0, 20.0, a, b, 4.0, false);
        let mk = |st: &(f64, f64, f64, f64, f64, f64, f64, f64, f64, bool)| (body_of(st.0, st.1, st.2, st.3), tool(st.0 + st.4, st.2 + st.5, st.6, st.7, st.8, st.9, st.1));
        let (c, k) = mk(&st);
        add(&mut s, c);
        add(&mut s, k);
        if common::call(&mut s, "feature.add", json!({"part": "p", "type": "boolean", "id": "b", "op": "subtract", "target": "c", "tools": ["k"]})).is_err() { norun += 1; continue; }
        // Each edge: its name, and the middle of its two ends.
        let rims = |s: &mut Session, cy: f64| -> BTreeMap<String, [f64; 3]> {
            let b = body(s, "b");
            let at: BTreeMap<&str, Vec<f64>> = b["vertices"].as_array().unwrap().iter().map(|v| (v["name"].as_str().unwrap(), mm(&v["point"]))).collect();
            b["edges"].as_array().unwrap().iter().filter_map(|e| {
                let (p, q) = (at.get(e["start"].as_str()?)?, at.get(e["end"].as_str()?)?);
                Some((e["name"].as_str()?.to_owned(), [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0 - cy, (p[2] + q[2]) / 2.0]))
            }).collect()
        };
        let near = |p: &[f64; 3], x: f64, z: f64, q: f64| ((p[0] - x).powi(2) + (p[2] - z).powi(2)).sqrt() < q * 1.6 && p[1].abs() > 3.0;
        let all = rims(&mut s, 0.0);
        let pick: Vec<_> = all.iter().filter(|(_, p)| near(p, 0.0, 20.0, 4.0)).collect();
        if pick.is_empty() { norun += 1; continue; }
        let (name, p) = pick[r.next(pick.len())];
        let name = name.clone();
        if common::call(&mut s, "feature.add", json!({"part": "p", "type": "fillet", "id": "f", "radius": 0.3, "edges": [format!("p/c/{name}")]})).is_err() { norun += 1; continue; }
        let mut side = p[1] < 0.0;
        let mut log = vec![format!("{st:?}")];
        let tag = format!("{kind} on {}", ["cylinder", "box", "cone"][post]);
        for _ in 0..8 {
            let one = r.next(6);
            let old = st;
            if one == 0 { st.0 = r.next(60) as f64 - 30.0; st.1 = r.next(60) as f64 - 30.0; }
            if one == 1 { st.3 = [28.0, 30.0, 31.0, 36.0, 44.0][r.next(5)]; }
            if one == 2 { st.4 = [0.0, 0.5, -1.0, 3.0, -4.0][r.next(5)]; st.5 = [20.0, 20.3, 24.0, 15.0, 30.0][r.next(5)]; }
            if one == 3 || one == 5 { (st.6, st.7) = reach[r.next(4)]; }
            if one == 4 { st.8 = [3.0, 4.0, 4.2, 5.0][r.next(4)]; }
            if r.next(12) == 0 { st.9 = !st.9; }
            if old == st { continue; }
            steps += 1;
            let (c, k) = mk(&st);
            let v = common::call(&mut s, "batch", json!({"ops": [{"method": "feature.edit", "params": {"part": "p", "id": "c", "params": c["params"], "placement": c["placement"]}},
                {"method": "feature.edit", "params": {"part": "p", "id": "k", "params": k["params"], "placement": k["placement"]}}]}));
            let Ok(v) = v else { norun += 1; break; };
            let mut w = moved(&v);
            let now = rims(&mut s, st.1);
            w.extend(moved(&must(&mut s, "inspect", json!({"part": "p"}))));
            log.push(format!("{st:?}{}", if w.is_empty() { "" } else { " TOLD" }));
            if let Some(p) = now.get(&name) {
                let is = p[1] < 0.0;
                total.entry(tag.clone()).or_default().judge(is != side, !w.is_empty());
                if is == side && !w.is_empty() {
                    shown += 1;
                    if shown < 12 { println!("RVWRONG {seed} {tag} {name} {p:?}\n  {}\n  {}", log.join("\n  "), w[0]); }
                }
                if is != side && !w.is_empty() && let Some(t) = w[0]["twin"].as_str() {
                    let t = t.strip_prefix("p/c/").unwrap();
                    if now.get(t).is_none_or(|q| (q[1] < 0.0) != side) { println!("RVTWIN {seed} {tag} {t} {:?} {}", now.get(t), w[0]); }
                }
                side = is;
            } else if !w.is_empty() { println!("RVGONE {seed} {tag} {}", w[0]); }
        }
        let _ = strip;
    }
    println!("RV seeds {} steps {steps} not run {norun}", seed - from);
    for (k, t) in total { println!("RV {k}: {t:?}"); }
    assert!(shown == 0);
}

/// Review probe: three edits, then the same three put back: what the way back says.
#[test]
fn rv_back() {
    let t0 = std::time::Instant::now();
    let secs: u64 = std::env::var("RV_SECS").map_or(20, |v| v.parse().unwrap());
    let mut r = Seeds(0x77);
    let (mut there, mut back, mut runs) = (0, 0, 0);
    while t0.elapsed().as_secs() < secs {
        runs += 1;
        let (_d, mut s) = project();
        add(&mut s, json!({"type": "box", "id": "c", "params": {"x": 60, "y": 40, "z": 10}}));
        let slot = |x: f64, y: f64| json!({"params": {"radius": 3, "height": y}, "placement": {"origin": [x, -5, 10], "z": [0, 1, 0], "x": [1, 0, 0]}});
        let mut at = [(10.0, 50.0), (30.0, 50.0), (50.0, 50.0)];
        for a in at.iter_mut() { if r.next(2) == 0 { a.1 = 20.0; } }
        for (i, id) in ["k", "l", "m"].into_iter().enumerate() {
            let mut f = slot(at[i].0, at[i].1);
            f["type"] = json!("cylinder"); f["id"] = json!(id);
            add(&mut s, f);
        }
        add(&mut s, json!({"type": "boolean", "id": "b", "op": "subtract", "target": "c", "tools": ["k", "l", "m"]}));
        let b = body(&mut s, "b");
        let tops: Vec<String> = b["faces"].as_array().unwrap().iter().filter(|f| f["surface"]["type"] == "plane").map(|f| f["name"].as_str().unwrap().to_owned()).collect();
        let name = &tops[r.next(tops.len())];
        add(&mut s, json!({"type": "extract", "id": "x", "faces": [format!("p/c/{name}")]}));
        let mut states = vec![at];
        let (mut t, mut u) = (vec![], vec![]);
        for _ in 0..3 {
            let i = r.next(3);
            at[i].1 = if at[i].1 > 30.0 { 20.0 } else { 50.0 };
            states.push(at);
            t.push(moved(&edit(&mut s, ["k", "l", "m"][i], slot(at[i].0, at[i].1))).len());
        }
        states.pop();
        let mut cur = at;
        for to in states.into_iter().rev() {
            for i in 0..3 { if to[i] != cur[i] { u.push(moved(&edit(&mut s, ["k", "l", "m"][i], slot(to[i].0, to[i].1))).len()); } }
            cur = to;
        }
        there += t.iter().sum::<usize>(); back += u.iter().sum::<usize>();
        if u.iter().sum::<usize>() > 0 && runs < 400 { println!("RVBACK {runs} there {t:?} back {u:?}"); }
    }
    println!("RV back: {runs} runs, {there} told there, {back} told on the way back");
}

/// Review probe: what the comparison costs on a part of many references.
#[test]
fn rv_cost() {
    let n = 400;
    let (_d, mut s) = project();
    add(&mut s, json!({"type": "box", "id": "c", "params": {"x": 400, "y": 400, "z": 10}}));
    let mut tools = vec![];
    for i in 0..n {
        let id = format!("h{i}");
        add(&mut s, json!({"type": "cylinder", "id": id, "params": {"radius": 3, "height": 20}, "placement": {"origin": [(i % 20) * 20 + 10, (i / 20) * 20 + 10, -5]}}));
        tools.push(id);
    }
    add(&mut s, json!({"type": "boolean", "id": "b", "op": "subtract", "target": "c", "tools": tools}));
    let b = body(&mut s, "b");
    let edges: Vec<String> = b["edges"].as_array().unwrap().iter().filter(|e| e["curve"]["type"] == "circle").map(|e| format!("p/c/{}", e["name"].as_str().unwrap())).collect();
    println!("RV cost edges {}", edges.len());
    add(&mut s, json!({"type": "fillet", "id": "f", "radius": 0.5, "edges": edges}));
    for z in [11, 12, 11, 13] {
        let t = std::time::Instant::now();
        let v = edit(&mut s, "c", json!({"params": {"x": 400, "y": 400, "z": z}}));
        println!("RV cost z {z}: {:?} told {}", t.elapsed(), moved(&v).len());
    }
}
