//! Design 1320's forms bar (ryucad 42.D): a 400 × 300 × 2 mm plate with
//! 200 dimples (⌀8 mm, 2.5 mm deep, down, a seed patterned 20 × 10 at
//! 15 mm) and 100 lanced bridges (12 × 4 × 4 mm with 45° ramps, a seed
//! patterned 10 × 10 at 25 × 12 mm). On one thread, in release: the part
//! rebuilt cold within 1.5 times the kernel's own `form` calls on the same
//! specs, and a warm `flat.get` within 0.5 s. With `RYUCAD_BARS=1` the
//! bars are asserted as they are, else ten times looser. Release only.

use ryucad::doc::id::Id;
use ryucad::proto::Request;
use ryucad::server::handle;
use ryucad::session::Session;
use ryukei::geom::{Frame, Point3, Vector3};
use ryukei::name::{Event, Name, OpKey};
use ryukei::sheet_metal::{Form, FormShape, FormSpec, SheetOptions, form};
use serde_json::{Value, json};
use std::time::Instant;

fn bar(secs: f64) -> f64 {
    if std::env::var_os("RYUCAD_BARS").is_some() {
        secs
    } else {
        10.0 * secs
    }
}

fn must(s: &mut Session, method: &str, mut params: Value) -> Value {
    params["part"] = json!("p");
    handle(s, Request::from_rpc(method, Some(params)).unwrap())
        .unwrap_or_else(|e| panic!("{method}: {e}"))
}

fn one_thread<R: Send>(f: impl FnOnce() -> R + Send) -> R {
    rayon::ThreadPoolBuilder::new()
        .num_threads(1)
        .build()
        .unwrap()
        .install(f)
}

/// The grid of `nx` × `ny` places from `at`, `dx` and `dy` apart (mm).
fn grid(at: [f64; 2], d: [f64; 2], n: [usize; 2]) -> Vec<[f64; 2]> {
    let mut out = Vec::new();
    for i in 0..n[0] {
        for j in 0..n[1] {
            out.push([at[0] + i as f64 * d[0], at[1] + j as f64 * d[1]]);
        }
    }
    out
}

/// The kernel's specs at `places` (mm), keyed from `base`.
fn specs(places: &[[f64; 2]], shape: FormShape, up: bool, base: u128) -> Vec<FormSpec> {
    places
        .iter()
        .enumerate()
        .map(|(k, p)| FormSpec {
            key: Name::from_u128(base + k as u128),
            frame: Frame::new(
                Point3::new(p[0] * 1e-3, p[1] * 1e-3, 0.002),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            up,
            shape,
            radius: 0.001,
            chain: Vec::new(),
            open: Vec::new(),
        })
        .collect()
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_forms_bar() {
    const DIMPLES: ([f64; 2], [f64; 2], [usize; 2]) = ([20.0, 15.0], [15.0, 15.0], [20, 10]);
    const BRIDGES: ([f64; 2], [f64; 2], [usize; 2]) = ([40.0, 170.0], [25.0, 12.0], [10, 10]);
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), Some(ryucad::units::Unit::Mm)).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    handle(
        &mut s,
        Request::from_rpc("part.create", Some(json!({"part": "p"}))).unwrap(),
    )
    .unwrap();
    must(
        &mut s,
        "feature.add",
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[0.0, 0.0], [400.0, 0.0], [400.0, 300.0], [0.0, 300.0]]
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
    must(&mut s, "sketch.edit", json!({"sketch": "s", "ops": ops}));
    must(
        &mut s,
        "feature.add",
        json!({"type": "base_flange", "id": "plate", "sketch": "s", "thickness": "2 mm",
               "radius": "1 mm", "allowance": {"k_factor": "0.44"}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 2]}}),
    );
    must(
        &mut s,
        "sketch.edit",
        json!({"sketch": "t", "ops": [
            {"op": "add", "id": "p1", "type": "point", "at": DIMPLES.0},
            {"op": "add", "type": "fix", "a": "p1"},
            {"op": "add", "id": "p2", "type": "point", "at": BRIDGES.0},
            {"op": "add", "type": "fix", "a": "p2"}]}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"type": "form", "id": "d", "sketch": "t", "points": ["p1"], "shape": "dimple",
               "diameter": "8 mm", "depth": "2.5 mm", "direction": "down"}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"type": "pattern", "id": "dp", "form": "linear", "features": ["d"],
               "direction": "x", "spacing": "15 mm", "count": 20,
               "direction2": "y", "spacing2": "15 mm", "count2": 10}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"type": "form", "id": "b", "sketch": "t", "points": ["p2"],
               "shape": "lanced_bridge", "length": "12 mm", "width": "4 mm", "height": "4 mm",
               "ramp": {"angle": "45 deg"}}),
    );
    must(
        &mut s,
        "feature.add",
        json!({"type": "pattern", "id": "bp", "form": "linear", "features": ["b"],
               "direction": "x", "spacing": "25 mm", "count": 10,
               "direction2": "y", "spacing2": "12 mm", "count2": 10}),
    );
    // ryucad, cold: a session of its own, one thread. A session opened
    // in-process has no disk cache (only the daemon attaches one), so this
    // rebuilds every feature.
    let pid = Id::parse("p", "part").unwrap();
    let mut cold = Session::open(dir.path()).unwrap();
    let t = Instant::now();
    let r = one_thread(|| cold.rebuilt(&pid).cloned()).unwrap();
    let ryucad_s = t.elapsed().as_secs_f64();
    for (id, out) in &r.features {
        assert!(out.is_ok(), "{id} failed: {:?}", out.as_ref().err());
    }
    let v = must(&mut cold, "sheet.get", json!({"solid": "plate"}));
    assert_eq!(v["forms"].as_array().unwrap().len(), 300, "300 forms");
    // The kernel's own calls on the same specs, one thread: the dimples,
    // then the bridges with the dimples in force.
    let plate = r
        .output(&Id::parse("plate", "feature").unwrap())
        .unwrap()
        .solid(&Id::parse("plate", "feature").unwrap())
        .unwrap()
        .clone();
    let dimple = FormShape::Dimple {
        diameter: 0.008,
        depth: 0.0025,
        angle: core::f64::consts::FRAC_PI_2,
        hole: None,
    };
    let bridge = FormShape::LancedBridge {
        length: 0.012,
        width: 0.004,
        height: 0.004,
        run: 0.004,
        kerf: 0.0001,
        open: None,
    };
    let (d, b) = (
        specs(&grid(DIMPLES.0, DIMPLES.1, DIMPLES.2), dimple, false, 1_000),
        specs(&grid(BRIDGES.0, BRIDGES.1, BRIDGES.2), bridge, true, 2_000),
    );
    let opts = SheetOptions::default();
    let t = Instant::now();
    let kernel = one_thread(|| {
        let (dimpled, j) = form(OpKey(7), &plate.body, &d, &opts, &[]).unwrap();
        let forms: Vec<Form> = d
            .iter()
            .map(|sp| {
                let mut faces: Vec<Name> = j
                    .events()
                    .iter()
                    .filter_map(|e| match e {
                        Event::Placed { tool, to, .. } if tool.0 == sp.key.to_u128() => Some(*to),
                        _ => None,
                    })
                    .collect();
                faces.sort();
                faces.dedup();
                Form {
                    name: sp.key,
                    faces,
                    open: Vec::new(),
                }
            })
            .collect();
        form(OpKey(8), &dimpled, &b, &opts, &forms).unwrap()
    });
    let kernel_s = t.elapsed().as_secs_f64();
    drop(kernel);
    // A warm flat.get: the second of two.
    must(&mut cold, "flat.get", json!({"solid": "plate"}));
    let t = Instant::now();
    let f = one_thread(|| must(&mut cold, "flat.get", json!({"solid": "plate"})));
    let flat_s = t.elapsed().as_secs_f64();
    assert_eq!(f["forms"].as_array().unwrap().len(), 300);
    eprintln!(
        "forms bar: ryucad cold {ryucad_s:.3} s, the kernel's own {kernel_s:.3} s \
         (ratio {:.2}, bar 1.5), warm flat.get {flat_s:.3} s (bar 0.5 s)",
        ryucad_s / kernel_s
    );
    assert!(
        ryucad_s <= bar(1.5) * kernel_s,
        "ryucad {ryucad_s:.2} s against the kernel's {kernel_s:.2} s"
    );
    assert!(flat_s <= bar(0.5), "flat.get {flat_s:.3} s");
}

/// A 300 mm bead's bar (ryukei 37, design 1739, #1541): `forms.rs`'
/// acceptance 2 bead, 6 × 2 mm and round at both ends, along a 200 mm
/// line, a 30 mm-radius half turn and a line, on a 400 × 100 × 2 mm
/// plate, rebuilt cold on one thread within 3 s. A bead took about 25 s
/// in release before its caps were glued (#1541's profile).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_300_mm_bead_bar() {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), Some(ryucad::units::Unit::Mm)).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    handle(
        &mut s,
        Request::from_rpc("part.create", Some(json!({"part": "p"}))).unwrap(),
    )
    .unwrap();
    must(
        &mut s,
        "feature.add",
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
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
    must(&mut s, "sketch.edit", json!({"sketch": "s", "ops": ops}));
    must(
        &mut s,
        "feature.add",
        json!({"type": "base_flange", "id": "plate", "sketch": "s", "thickness": "2 mm",
               "radius": "1 mm", "allowance": {"k_factor": "0.44"}}),
    );
    must(
        &mut s,
        "feature.add",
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
    must(&mut s, "sketch.edit", json!({"sketch": "t", "ops": ops}));
    must(
        &mut s,
        "feature.add",
        json!({"type": "form", "id": "bead", "sketch": "t", "path": "b1,b2,b3",
               "shape": "bead", "width": "6 mm", "depth": "2 mm"}),
    );
    let pid = Id::parse("p", "part").unwrap();
    drop(s);
    let mut cold = Session::open(dir.path()).unwrap();
    let t = Instant::now();
    let r = one_thread(|| cold.rebuilt(&pid).cloned()).unwrap();
    let secs = t.elapsed().as_secs_f64();
    for (id, out) in &r.features {
        assert!(out.is_ok(), "{id} failed: {:?}", out.as_ref().err());
    }
    let list = must(&mut cold, "forms.list", json!({}));
    assert_eq!(list["forms"].as_array().unwrap().len(), 1, "{list}");
    eprintln!("the 300 mm bead rebuilt cold on one thread in {secs:.3} s");
    assert!(secs < bar(3.0), "{secs} s");
}
