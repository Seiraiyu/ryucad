//! The skill built into the binary (#1643): its worked example, the
//! flanged bearing housing, builds to the volumes the skill states, and
//! its edge names are the ones the skill's filter finds, stage by stage;
//! `ryucad skill` prints the files and `ryucad --help` points to it.

mod common;

use assert_cmd::Command;
use common::must;
use ryucad::session::Session;
use serde_json::{Value, json};

const MM: f64 = 1e-3;

/// What the skill's Python filter keeps (reference.md's `edges`): edges
/// of type `curve`, of `radius` (mm), with both ends at height `z` (mm),
/// or straight `along` an axis.
#[derive(Default)]
struct Filter {
    curve: Option<&'static str>,
    radius: Option<f64>,
    z: Option<f64>,
    along: Option<usize>,
}

/// The edges of an `inspect` answer that `f` keeps, as references.
fn edges(model: &Value, f: &Filter) -> Vec<String> {
    let mut found = Vec::new();
    for body in model["bodies"].as_array().unwrap() {
        let point = |name: &Value| {
            body["vertices"]
                .as_array()
                .unwrap()
                .iter()
                .find(|v| v["name"] == *name)
                .unwrap()["point"]
                .clone()
        };
        for e in body["edges"].as_array().unwrap() {
            let c = &e["curve"];
            if f.curve.is_some_and(|t| c["type"] != t) {
                continue;
            }
            if f.radius
                .is_some_and(|r| (c["radius"].as_f64().unwrap_or(-1.0) - r * MM).abs() > 1e-9)
            {
                continue;
            }
            if f.along.is_some_and(|i| {
                c["type"] != "line" || (c["dir"][i].as_f64().unwrap().abs() - 1.0).abs() > 1e-9
            }) {
                continue;
            }
            if f.z.is_some_and(|z| {
                [&e["start"], &e["end"]]
                    .iter()
                    .any(|v| (point(v)[2].as_f64().unwrap() - z * MM).abs() > 1e-9)
            }) {
                continue;
            }
            found.push(format!(
                "{}/{}/{}",
                model["part"].as_str().unwrap(),
                body["solid"].as_str().unwrap(),
                e["name"].as_str().unwrap()
            ));
        }
    }
    found.sort();
    found
}

fn example() -> Value {
    serde_json::from_str(ryucad::skill::file(None, Some("housing.json")).unwrap()).unwrap()
}

/// `spec` ensured with its features before `id`'s.
fn ensure_before(s: &mut Session, spec: &Value, id: &str) {
    let features = spec["features"].as_array().unwrap();
    let at = features.iter().position(|f| f["id"] == id).unwrap();
    let mut before = spec.clone();
    before["features"] = json!(features[..at]);
    must(s, "part.ensure", before);
}

fn edges_of(spec: &Value, id: &str) -> Vec<String> {
    let f = spec["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == id)
        .unwrap();
    let mut e: Vec<String> = f["edges"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e.as_str().unwrap().to_owned())
        .collect();
    e.sort();
    e
}

fn volume_mm3(s: &mut Session) -> f64 {
    must(s, "mass", json!({"of": "housing"}))["volume"]["m3"]
        .as_f64()
        .unwrap()
        * 1e9
}

#[test]
fn the_worked_example_builds_to_the_skills_numbers() {
    let dir = tempfile::tempdir().unwrap();
    ryucad::server::init(dir.path(), None).unwrap();
    let mut s = Session::open(dir.path()).unwrap();
    let spec = example();
    // The stages SKILL.md describes: each fillet's and chamfer's edges are
    // what the filter finds once the features before it are built.
    let stages = [
        (
            "corners",
            Filter {
                along: Some(2),
                ..Filter::default()
            },
        ),
        (
            "junction",
            Filter {
                curve: Some("circle"),
                radius: Some(30.0),
                z: Some(12.0),
                ..Filter::default()
            },
        ),
        (
            "top_ch",
            Filter {
                curve: Some("circle"),
                z: Some(52.0),
                ..Filter::default()
            },
        ),
    ];
    for (id, filter) in stages {
        ensure_before(&mut s, &spec, id);
        let model = must(&mut s, "inspect", json!({"part": "housing"}));
        assert_eq!(edges(&model, &filter), edges_of(&spec, id), "{id}");
    }
    let a = must(&mut s, "part.ensure", spec.clone());
    assert_eq!(a["rebuild"]["failed"], 0, "{a}");
    let v = volume_mm3(&mut s);
    assert!((v - 170752.7767).abs() < 1e-3, "{v}");
    assert_eq!(must(&mut s, "check", json!({}))["passed"], true);
    // Again: nothing written.
    assert_eq!(
        must(&mut s, "part.ensure", spec.clone())["status"],
        "unchanged"
    );
    // The edit the skill makes.
    must(
        &mut s,
        "param.set",
        json!({"part": "housing", "parameters": {"t": "15 mm"}}),
    );
    let v = volume_mm3(&mut s);
    assert!((v - 197611.2725).abs() < 1e-3, "{v}");
    assert_eq!(must(&mut s, "check", json!({}))["passed"], true);
    // The skill names five holes with their specs.
    let holes = must(&mut s, "holes.list", json!({"part": "housing"}));
    assert_eq!(holes["holes"].as_array().unwrap().len(), 5, "{holes}");
}

#[test]
fn the_cli_prints_the_skill_and_help_points_to_it() {
    let run = |args: &[&str]| {
        Command::cargo_bin("ryucad")
            .unwrap()
            .env("GIT_CEILING_DIRECTORIES", std::env::temp_dir())
            .args(args)
            .output()
            .unwrap()
    };
    let out = run(&["skill"]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        ryucad::skill::file(None, None).unwrap()
    );
    let out = run(&["skill", "ryucad-modeling", "housing.json"]);
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&out.stdout).unwrap(),
        example()
    );
    // An unknown file is a usage error in JSON, naming the files there are.
    let out = run(&["skill", "ryucad-modeling", "nope.md"]);
    assert_eq!(out.status.code(), Some(2));
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["error"]["code"], "usage");
    assert!(
        v["error"]["message"]
            .as_str()
            .unwrap()
            .contains("reference.md")
    );
    // The first line of `ryucad --help` is for agents.
    let out = run(&["--help"]);
    let help = String::from_utf8(out.stdout).unwrap();
    assert!(help.starts_with("Agents: `ryucad skill`"), "{help}");
}
