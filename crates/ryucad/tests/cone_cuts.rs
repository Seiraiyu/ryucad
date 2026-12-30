//! Small flat-sided features on a cone (#2344): a box cut into its side, a
//! post joined to it, an extruded cut and join, holes drilled sideways to
//! a flat floor in it, and a section view through the cut. The cone came
//! back whole, as a success, with a `feature_no_effect` warning at most.

mod common;

use common::{must, project};
use core::f64::consts::PI;
use ryucad::session::Session;
use ryukei::math;
use serde_json::{Value, json};

/// The cone's radius and height, mm.
const R: f64 = 100.0;

/// The cone's height over `(x, y)`.
fn top(x: f64, y: f64) -> f64 {
    R - math::hypot(x, y)
}

/// The mean of `f` over `[a, b] x [c, d]`.
fn mean(f: &dyn Fn(f64, f64) -> f64, [a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    const N: usize = 400;
    let at = |lo: f64, hi: f64, k: usize| lo + (hi - lo) * (k as f64 + 0.5) / N as f64;
    let sum: f64 = (0..N * N)
        .map(|k| f(at(a, b, k / N), at(c, d, k % N)))
        .sum();
    sum / (N * N) as f64
}

fn coned() -> (tempfile::TempDir, Session) {
    let (dir, mut s) = project();
    add(
        &mut s,
        json!({"type": "cone", "id": "c", "params": {"radius": R, "height": R}}),
    );
    (dir, s)
}

fn add(s: &mut Session, mut f: Value) {
    f["part"] = json!("p");
    let r = must(s, "feature.add", f);
    assert!(!r.to_string().contains("no_effect"), "{r}");
}

/// The part's volume, mm³, less the whole cone's.
fn change(s: &mut Session) -> f64 {
    let m = must(s, "mass", json!({"of": "p"}));
    let v = m["volume"]["value"].as_str().unwrap().to_owned();
    let v: f64 = v.trim_end_matches(" mm^3").parse().unwrap();
    v - PI * R * R * R / 3.0
}

fn near(got: f64, want: f64) {
    assert!(
        (got - want).abs() < 2e-3 * want.abs(),
        "{got} against {want}"
    );
}

/// A 2 mm square sketched `at` on the plane `z` = 10 mm.
fn square(s: &mut Session, at: [f64; 2]) {
    add(
        s,
        json!({"type": "plane", "id": "floor", "by": "offset", "from": "xy", "distance": "10 mm"}),
    );
    add(s, json!({"type": "sketch", "id": "sk", "plane": "p/floor"}));
    let corners = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
    let mut ops = Vec::new();
    for (i, c) in corners.iter().enumerate() {
        let id = format!("p{}", i + 1);
        ops.push(
            json!({"op": "add", "id": id, "type": "point", "at": [at[0] + c[0], at[1] + c[1]]}),
        );
        ops.push(json!({"op": "add", "type": "fix", "a": id}));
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
        json!({"part": "p", "sketch": "sk", "ops": ops}),
    );
}

/// What of the 2 mm square post on `z` = 10 mm is in the cone.
fn buried() -> f64 {
    4.0 * mean(&|x, y| top(x, y) - 10.0, [80.0, 82.0], [-1.0, 1.0])
}

/// The cut alone in a debug build.
#[test]
fn a_box_is_cut_into_a_cones_side_and_joined_to_it() {
    let both = [("cut", -buried()), ("join", 4.0 * 30.0 - buried())];
    let some = if cfg!(debug_assertions) { 1 } else { 2 };
    for (op, want) in both.into_iter().take(some) {
        let (_d, mut s) = coned();
        add(
            &mut s,
            json!({"type": "box", "id": "b", "params": {"x": 2, "y": 2, "z": 30},
                   "placement": {"origin": [80, -1, 10]}, "operation": op, "targets": ["c"]}),
        );
        near(change(&mut s), want);
    }
}

#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn an_extruded_square_is_cut_into_a_cones_side_and_joined_to_it() {
    for (op, want) in [("cut", -buried()), ("join", 4.0 * 30.0 - buried())] {
        let (_d, mut s) = coned();
        square(&mut s, [80.0, -1.0]);
        add(
            &mut s,
            json!({"type": "extrude", "id": "e", "sketch": "sk", "extent": {"length": "30 mm"},
                   "operation": op, "targets": ["c"]}),
        );
        near(change(&mut s), want);
    }
}

/// Holes along the radius from the plane `x` = 100 mm to a floor that the
/// cone's side cuts: the floor's plane and the ledge's meet the cone in
/// hyperbolas.
#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn a_hole_and_a_counterbore_reach_a_floor_in_a_cones_side() {
    // The material a bore of radius `r` at `z` = 10 mm takes, down to `x`.
    let bored = |r: f64, floor: f64| {
        let f = |y: f64, z: f64| {
            if math::hypot(y, z - 10.0) > r {
                return 0.0;
            }
            ((R - z) * (R - z) - y * y).sqrt().max(floor) - floor
        };
        4.0 * r * r * mean(&f, [-r, r], [10.0 - r, 10.0 + r])
    };
    for (hole, want) in [
        (
            json!({"diameter": 2, "depth": {"blind": 10.5}}),
            bored(1.0, 89.5),
        ),
        (
            json!({"form": "counterbore", "diameter": 2, "depth": {"blind": 15},
                   "counterbore": {"diameter": 4, "depth": 10.5}}),
            bored(2.0, 89.5) + bored(1.0, 85.0) - bored(1.0, 89.5),
        ),
    ] {
        let (_d, mut s) = coned();
        add(
            &mut s,
            json!({"type": "plane", "id": "wall", "by": "offset", "from": "yz", "distance": "100 mm"}),
        );
        add(
            &mut s,
            json!({"type": "sketch", "id": "sk", "plane": "p/wall"}),
        );
        must(
            &mut s,
            "sketch.edit",
            json!({"part": "p", "sketch": "sk", "ops": [
                {"op": "add", "type": "point", "at": [0, 10]},
                {"op": "add", "type": "fix", "a": "p1"}]}),
        );
        let mut f = hole;
        f["type"] = json!("hole");
        f["id"] = json!("h");
        f["sketch"] = json!("sk");
        f["points"] = json!(["p1"]);
        f["targets"] = json!(["c"]);
        add(&mut s, f);
        let got = change(&mut s);
        assert!((got + want).abs() < 1e-2 * want, "{got} against -{want}");
    }
}

/// A section view off the axis is a hyperbola's area, less the notch the
/// box cut, and nothing is refused.
#[test]
#[cfg_attr(debug_assertions, ignore = "tens of seconds in a debug build")]
fn a_section_view_through_the_cut_is_hatched_less_the_notch() {
    let area = |cut: bool| {
        let (_d, mut s) = coned();
        if cut {
            // As wide as a hatch line needs, thin across the view.
            add(
                &mut s,
                json!({"type": "box", "id": "b", "params": {"x": 5, "y": 2, "z": 30},
                       "placement": {"origin": [80, -1, 2]}, "operation": "cut", "targets": ["c"]}),
            );
        }
        must(
            &mut s,
            "drawing.create",
            json!({"part": "p", "drawing": "d", "name": "D"}),
        );
        must(
            &mut s,
            "drawing.edit",
            json!({"part": "p", "drawing": "d", "ops": [
                {"op": "set", "id": "s1", "fields": {"scale": "1:1"}},
                {"op": "add", "kind": "view", "id": "v1",
                 "value": {"type": "base", "sheet": "s1", "orient": "top"}},
                {"op": "add", "kind": "view", "id": "v2",
                 "value": {"type": "section", "sheet": "s1", "from": "v1",
                           "cut": {"plane": "zx", "offset": "0.5 mm"}}}]}),
        );
        let get = must(
            &mut s,
            "drawing.get",
            json!({"part": "p", "drawing": "d", "items": true}),
        );
        assert!(
            !get["findings"].to_string().contains("section"),
            "{}",
            get["findings"]
        );
        let hatch: f64 = get["sheets"][0]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|it| {
                let p = it.get("path")?;
                let [seg] = p["segments"].as_array()?.as_slice() else {
                    return None;
                };
                let (a, b) = (p["start"].as_array()?, seg["line"].as_array()?);
                let d = |k: usize| Some(b[k].as_f64()? - a[k].as_f64()?);
                let (dx, dy) = (d(0)?, d(1)?);
                let thin = it["stroke"]["width"].as_f64()? < 0.5;
                (thin && (dx.abs() - dy.abs()).abs() < 1e-9 && dx != 0.0)
                    .then(|| math::hypot(dx, dy))
            })
            .sum();
        hatch * 2.5
    };
    let (whole, cut) = (area(false), area(true));
    // Both views' hatches run on the same lines, so their difference is the
    // notch's, to a hatch line or two of its 5 x 15.5 mm.
    let notch = 5.0 * mean(&|x, _| top(x, 0.5) - 2.0, [80.0, 85.0], [0.0, 1.0]);
    assert!((whole - R * R).abs() < 0.03 * R * R, "{whole}");
    assert!(
        (whole - cut - notch).abs() < 0.4 * notch,
        "{whole} {cut} {notch}"
    );
}
