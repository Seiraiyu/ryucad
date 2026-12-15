//! The BitCrucible bake-off's gantry (bc-cad 0.A; #1459, #1460): one
//! batch from nothing, one carriage part placed three times, slid along
//! x with a mate's axis, mated to a subassembly's own frame and stood on
//! its side by a quarter turn about y. No face is named and nothing waits
//! for a second batch.

use ryucad::doc::assembly::Rev;
use ryucad::doc::id::Id;
use ryucad::proto::Request;
use ryucad::server::handle;
use ryucad::session::Session;
use serde_json::{Value, json};

fn call(s: &mut Session, method: &str, params: Value) -> ryucad::error::Result<Value> {
    handle(s, Request::from_rpc(method, Some(params)).unwrap())
}

fn op(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params})
}

/// The gantry, built in one batch on `threads` threads.
fn gantry(threads: usize) -> (tempfile::TempDir, Session, Value) {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    let up = |x: [i32; 3]| json!({"z": [0, 0, 1], "x": x});
    let ops = vec![
        op("part.create", json!({"part": "rail"})),
        op(
            "feature.add",
            json!({"part": "rail", "type": "box", "id": "bar",
                   "params": {"x": 200, "y": 20, "z": 10}}),
        ),
        op("part.create", json!({"part": "car"})),
        op(
            "feature.add",
            json!({"part": "car", "type": "box", "id": "block",
                   "params": {"x": 30, "y": 30, "z": 10},
                   "placement": {"origin": ["-15 mm", "-15 mm", "0 mm"]}}),
        ),
        op(
            "part.create",
            json!({"part": "stage", "kind": "assembly"}),
        ),
        op(
            "feature.add",
            json!({"part": "stage", "type": "instance", "id": "r", "of": "rail", "fixed": true}),
        ),
        op(
            "part.create",
            json!({"part": "machine", "kind": "assembly"}),
        ),
        op(
            "feature.add",
            json!({"part": "machine", "type": "instance", "id": "xl", "of": "rail",
                   "fixed": true}),
        ),
        op("feature.add", {
            let mut placement = up([0, 1, 0]);
            placement["origin"] = json!(["300 mm", "0 mm", "0 mm"]);
            json!({"part": "machine", "type": "instance", "id": "yl", "of": "stage",
                   "fixed": true, "placement": placement})
        }),
        op(
            "part.create",
            json!({"part": "gantry", "kind": "assembly"}),
        ),
        op(
            "feature.add",
            json!({"part": "gantry", "type": "instance", "id": "machine", "of": "machine",
                   "fixed": true}),
        ),
        op(
            "feature.add",
            json!({"part": "gantry", "type": "instance", "id": "cx", "of": "car"}),
        ),
        op(
            "feature.add",
            json!({"part": "gantry", "type": "instance", "id": "cy", "of": "car"}),
        ),
        op(
            "feature.add",
            json!({"part": "gantry", "type": "instance", "id": "cz", "of": "car"}),
        ),
        // Along the x rail's x: its origin frame, 10 mm in and up.
        op(
            "feature.add",
            json!({"part": "gantry", "type": "mate", "id": "sx", "form": "slider",
                   "a": "gantry/machine/xl",
                   "a_offset": {"origin": ["0 mm", "10 mm", "10 mm"]},
                   "b": "gantry/cx", "axis": "x", "distance": "50 mm"}),
        ),
        // Along the y stage: the subassembly's own frame (#1460).
        op(
            "feature.add",
            json!({"part": "gantry", "type": "mate", "id": "sy", "form": "slider",
                   "a": "gantry/machine/yl",
                   "a_offset": {"origin": ["0 mm", "10 mm", "10 mm"]},
                   "b": "gantry/cy", "axis": "x", "distance": "40 mm"}),
        ),
        // The same carriage on its side: a quarter turn about y.
        op(
            "feature.add",
            json!({"part": "gantry", "type": "mate", "id": "fz", "form": "fastened",
                   "a": "gantry/machine/xl",
                   "a_offset": {"origin": ["150 mm", "10 mm", "10 mm"],
                                "rotate": [{"about": "y", "angle": "90 deg"}]},
                   "b": "gantry/cz"}),
        ),
    ];
    let answer = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .build()
        .unwrap()
        .install(|| call(&mut s, "batch", json!({"ops": ops})))
        .unwrap();
    (dir, s, answer)
}

fn pose_of(s: &mut Session, path: &str) -> ryucad::doc::assembly::Pose {
    let g = Id::parse("gantry", "part").unwrap();
    let m = s.model(&g, &Rev::Working).unwrap();
    let o = m
        .occurrences
        .iter()
        .find(|o| ryucad::assembly::path_text(&o.path) == path)
        .unwrap_or_else(|| panic!("no {path}"));
    ryucad::assembly::rigid_pose(&o.pose)
}

fn near(a: [f64; 3], b: [f64; 3]) {
    for k in 0..3 {
        assert!((a[k] - b[k]).abs() < 1e-9, "{a:?} vs {b:?}");
    }
}

#[test]
fn the_gantry_mates_in_one_batch_with_one_carriage_part() {
    for threads in [1, 8] {
        let (_dir, mut s, answer) = gantry(threads);
        let g = Id::parse("gantry", "part").unwrap();
        let r = s.rebuilt(&g).unwrap().clone();
        assert_eq!(r.failed(), 0, "{answer}");
        let solve = r.solve.as_ref().unwrap();
        assert!(solve.report.converged);
        // cx 50 mm along the x rail.
        near(pose_of(&mut s, "cx").origin_m, [0.05, 0.01, 0.01]);
        // cy 40 mm along the stage, whose x is the world's y; 10 mm along
        // its y, the world's -x.
        near(pose_of(&mut s, "cy").origin_m, [0.29, 0.04, 0.01]);
        // cz on its side: its z the rail's x, its x the rail's -z.
        let cz = pose_of(&mut s, "cz");
        near(cz.origin_m, [0.15, 0.01, 0.01]);
        near(cz.z, [1.0, 0.0, 0.0]);
        near(cz.x, [0.0, 0.0, -1.0]);
        let v = solve.to_json();
        for m in ["sx", "sy", "fz"] {
            assert_eq!(v["mates"][m], "well", "{v}");
        }
    }
}

#[test]
fn a_slider_along_x_sweeps_along_x() {
    let (_dir, mut s, _) = gantry(4);
    let v = call(
        &mut s,
        "assembly.sweep",
        json!({"part": "gantry", "mate": "sx", "from": "0 mm", "to": "100 mm", "steps": 3,
               "poses": true}),
    )
    .unwrap();
    for (k, x) in [0.0, 0.05, 0.1].into_iter().enumerate() {
        let o = &v["steps"][k]["poses"]["cx"]["origin_m"];
        let got = [0, 1, 2].map(|i| o[i].as_f64().unwrap());
        near(got, [x, 0.01, 0.01]);
    }
}
