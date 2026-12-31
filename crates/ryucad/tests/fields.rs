//! Field bodies through the CLI (ryufield 1.B): an agent writes a gyroid
//! block, sees it and weighs it; and the field feature's rebuild bar.

use assert_cmd::Command;
use serde_json::{Value, json};
use std::path::Path;

/// `ryucad <args>` in `dir`, kept to the test's own folders: its exit
/// code and its answer.
fn run(dir: &Path, args: &[&str]) -> (i32, Value) {
    let out = Command::cargo_bin("ryucad")
        .unwrap()
        .current_dir(dir)
        // No repository above the test's folder is found (#1004).
        .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
        .env("RYUCAD_RUNTIME_DIR", dir.join(".run"))
        .env("RYUCAD_CONFIG_DIR", dir.join(".config"))
        .env("CLAUDE_CONFIG_DIR", dir.join(".claude"))
        .env("RYUCAD_CACHE_DIR", dir.join(".cache"))
        .args(args)
        .output()
        .unwrap();
    let v: Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|_| {
        json!({"stdout": String::from_utf8_lossy(&out.stdout),
               "stderr": String::from_utf8_lossy(&out.stderr)})
    });
    (out.status.code().unwrap_or(-1), v)
}

/// The answer of a command that must succeed.
fn ok(dir: &Path, args: &[&str]) -> Value {
    let (code, v) = run(dir, args);
    assert_eq!(code, 0, "{args:?}: {v}");
    v
}

/// A command that must be refused with `error`.
fn refused(dir: &Path, args: &[&str], error: &str) {
    let (code, v) = run(dir, args);
    assert_ne!(code, 0, "{args:?}: {v}");
    assert_eq!(v["error"]["code"], json!(error), "{args:?}: {v}");
}

/// A project with part `p` holding field `infill`, `tree` at
/// `resolution`, the tree written to a file and read back by `@`.
fn project(tree: Value, resolution: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    ok(dir, &["init"]);
    ok(dir, &["part", "create", "p"]);
    std::fs::write(dir.join("tree.json"), tree.to_string()).unwrap();
    ok(
        dir,
        &[
            "feature",
            "add",
            "p",
            "field",
            "--id",
            "infill",
            "--node",
            "@tree.json",
            "--resolution",
            resolution,
        ],
    );
    d
}

fn gyroid_block(cell: &str, thickness: &str, size: &str) -> Value {
    json!({"node": "intersect", "of": [
        {"node": "sheet", "thickness": thickness,
         "of": {"node": "tpms", "kind": "gyroid", "cell": cell}},
        {"node": "box", "size": [size, size, size]}]})
}

#[test]
fn an_agent_writes_a_gyroid_block_sees_it_and_weighs_it() {
    let tree = json!({"node": "intersect", "of": [
        {"node": "sheet", "thickness": "1 mm",
         "of": {"node": "tpms", "kind": "gyroid", "cell": "8 mm"}},
        {"node": "box", "size": ["16 mm", "16 mm", "8 mm"]}]});
    let d = project(tree, "0.5mm");
    let dir = d.path();
    let r = ok(dir, &["rebuild", "p"]);
    assert!(r.to_string().contains(r#""kind":"field""#), "{r}");
    let m = ok(dir, &["mesh", "p"]);
    assert!(m.to_string().contains(r#""kind":"field""#), "{m}");
    ok(dir, &["render", "p", "--out", "p.png"]);
    assert!(std::fs::metadata(dir.join("p.png")).unwrap().len() > 1000);
    let w = ok(dir, &["mass", "p/infill"]);
    let volume = |w: &Value| {
        w["result"]["volume"]["m3"]
            .as_f64()
            .or_else(|| w["volume"]["m3"].as_f64())
    };
    let v = volume(&w).unwrap_or_else(|| panic!("{w}"));
    let bound = w["result"]["volume"]["bound_m3"].as_f64().unwrap();
    // At 0.5 mm no cell of a 1 mm wall is proved full, so the certified
    // interval is wide; it holds the sheet's fraction of its box, about
    // a fifth to two fifths.
    let boxed = 16e-3 * 16e-3 * 8e-3;
    assert!(v > 0.0 && bound <= v, "{w}");
    assert!(v - bound < 0.4 * boxed && v + bound > 0.1 * boxed, "{w}");
    let me = ok(dir, &["measure", "p/infill"]);
    assert!(me.to_string().contains(r#""kind":"field""#), "{me}");
    refused(
        dir,
        &["export", "p", "--out", "p.step"],
        "export_field_unsupported",
    );
    assert!(!dir.join("p.step").exists());
    refused(
        dir,
        &[
            "feature",
            "add",
            "p",
            "box",
            "--id",
            "c",
            "--param",
            "x=1",
            "--param",
            "y=1",
            "--param",
            "z=1",
            "--operation",
            "cut",
            "--target",
            "infill",
        ],
        "wrong_body_kind",
    );
}

/// The files under `from`, copied to `to`.
fn copy(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().map(Result::unwrap) {
        let to = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &to);
        } else {
            std::fs::copy(e.path(), to).unwrap();
        }
    }
}

/// Whether `w` carries `mass`'s warning that a number says nothing (#2424).
fn unsure(w: &Value) -> bool {
    w["warnings"].to_string().contains("don't use its")
}

/// #2453: thin infill as it is printed is weighed with no warning, though
/// the bounds of its centre and inertia are far wider than their errors
/// (#2456). A wall of a
/// cell and a half, a third off, has its volume warned of.
#[test]
fn printed_infill_is_weighed_without_a_warning() {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/infill-bracket");
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    copy(&corpus, dir);
    let mass = |dir: &Path, of: &str| {
        let bare = ok(dir, &["mass", of]);
        assert!(!unsure(&bare), "{of}: {bare}");
        let steel = ["materials", "set", "s", "--density", "7850 kg/m^3"];
        ok(dir, &[&steel[..], &["--default"]].concat());
        ok(dir, &["mass", of])
    };
    // Minutes in a debug build; full.yml runs it in release.
    let bracket = ["bracket", "bracket/infill"].into_iter();
    for of in bracket.take(if cfg!(debug_assertions) { 0 } else { 2 }) {
        let w = mass(dir, of);
        assert!(!unsure(&w), "{of}: {w}");
    }
    for thickness in ["0.4 mm", "0.8 mm"] {
        let d = project(gyroid_block("8 mm", thickness, "16 mm"), "0.2mm");
        let w = mass(d.path(), "p");
        assert!(!unsure(&w), "{thickness}: {w}");
    }
    let wall = json!({"node": "box", "size": ["16 mm", "16 mm", "0.3 mm"]});
    let d = project(wall, "0.2mm");
    let w = ok(d.path(), &["mass", "p"]);
    assert!(unsure(&w), "{w}");
    assert!(
        w["warnings"].to_string().contains("finer resolution"),
        "{w}"
    );
}

/// #2456: a field body's centre and inertia come with bounds that hold
/// their errors and stay near the body, even where no cell is proved full
/// and the centre's bound was once about `1e300`.
#[test]
fn a_field_bodys_centre_and_inertia_have_real_bounds() {
    let weighed = |tree: Value, resolution: &str| {
        let d = project(tree, resolution);
        let steel = ["materials", "set", "s", "--density", "7850 kg/m^3"];
        ok(d.path(), &[&steel[..], &["--default"]].concat());
        ok(d.path(), &["mass", "p"])["result"].clone()
    };
    // A wall two cells thick, 16 x 16 x 1 mm.
    let wall = json!({"node": "box", "size": ["16 mm", "16 mm", "1 mm"]});
    let diagonal = |s: [f64; 3]| s.iter().map(|x| x * x).sum::<f64>().sqrt();
    let w = weighed(wall, "0.5mm");
    let bound = w["centre_bound_m"].as_f64().unwrap();
    assert!(bound < diagonal([0.017, 0.017, 0.002]) / 2.0, "{w}");
    // A block, whose centre is the origin and whose inertia is known.
    let block = json!({"node": "box", "size": ["16 mm", "16 mm", "8 mm"]});
    let w = weighed(block, "0.5mm");
    let bound = w["centre_bound_m"].as_f64().unwrap();
    let centre: Vec<f64> = serde_json::from_value(w["centre"]["m"].clone()).unwrap();
    let off = diagonal([centre[0], centre[1], centre[2]]);
    assert!(off <= bound && bound < 0.012, "{off} against {bound}: {w}");
    let mass = 7850.0 * 16e-3 * 16e-3 * 8e-3;
    let about = |a: f64, b: f64| mass * (a * a + b * b) / 12.0;
    let known = [about(16e-3, 8e-3), about(16e-3, 8e-3), about(16e-3, 16e-3)];
    let bound = w["inertia"]["bound_kg_m2"].as_f64().unwrap();
    for (k, i) in known.iter().enumerate() {
        let off = (w["inertia"]["kg_m2"][k][k].as_f64().unwrap() - i).abs();
        assert!(off <= bound, "{off} against {bound}: {w}");
    }
    // Before, 4 v_b r²: a millimetre of skin at the box's corner.
    assert!(bound < 20.0 * known[2], "{bound}: {w}");
}

#[test]
fn a_body_finer_than_the_octree_reaches_is_field_too_large() {
    // A 1.5 m box at 1 µm needs 21 octree levels, one more than 20: the
    // feature's check refuses it as it is added.
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    ok(dir, &["init"]);
    ok(dir, &["part", "create", "p"]);
    let tree = gyroid_block("8 mm", "1 mm", "1500 mm").to_string();
    let add = |resolution: &str| {
        run(
            dir,
            &[
                "feature",
                "add",
                "p",
                "field",
                "--id",
                "infill",
                "--node",
                &tree,
                "--resolution",
                resolution,
            ],
        )
    };
    let (code, v) = add("0.001mm");
    assert_ne!(code, 0, "{v}");
    assert_eq!(v["error"]["code"], json!("field_too_large"), "{v}");
    assert_eq!(v["error"]["details"]["max_depth"], json!(20), "{v}");
    // Coarser, it builds.
    let (code, v) = add("1mm");
    assert_eq!(code, 0, "{v}");
}

#[test]
fn the_field_rebuild_bar() {
    // Design 1480: the field feature's rebuild (compile and bounds, no
    // mesh) under 50 ms on the gate's tree; ten times looser without
    // RYUFIELD_BARS.
    let bars = std::env::var("RYUFIELD_BARS").is_ok();
    let bar = if bars { 0.050 } else { 0.500 };
    let d = project(gyroid_block("8 mm", "0.6 mm", "40 mm"), "0.2mm");
    let project = ryucad::doc::project::Project::load(d.path()).unwrap();
    let part = project
        .part(&ryucad::doc::id::Id::parse("p", "part").unwrap())
        .unwrap()
        .clone();
    let mut times: Vec<f64> = (0..5)
        .map(|_| {
            let t = std::time::Instant::now();
            let r = ryucad::rebuild::rebuild_part(&part);
            assert_eq!(r.failed(), 0, "{:?}", r.features);
            t.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    eprintln!("field rebuild: median {:.2} ms", times[2] * 1e3);
    assert!(
        times[2] < bar,
        "median {:.1} ms, bar {:.0} ms",
        times[2] * 1e3,
        bar * 1e3
    );
}
