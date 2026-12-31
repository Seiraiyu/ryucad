//! Manufacturing packages (ryucad 50.C, design 1500 phases 5 and 6):
//! `manufacture.json` set and cleared, and packages for JLCCNC and JLC3DP
//! from a machined block, a sheet bracket with press-in nuts and a
//! printed housing, read back and checked against values worked by hand.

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

#[test]
fn set_writes_the_file_and_clearing_every_field_removes_it() {
    let (dir, mut s) = project();
    must(&mut s, "part.create", json!({"part": "p"}));
    let before = must(&mut s, "part.list", json!({}))["parts"][0]["revision"].clone();
    let v = must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "cnc", "material": "Aluminum 6061-T6"}),
    );
    assert_eq!(
        v["manufacture"],
        json!({"material": "Aluminum 6061-T6", "process": "cnc"})
    );
    assert_ne!(v["revision"], before);
    let at = dir.path().join("parts/p/manufacture.json");
    assert_eq!(
        std::fs::read_to_string(&at).unwrap(),
        "{\n  \"format\": 1,\n  \"kind\": \"ryucad.manufacture\",\n  \"material\": \"Aluminum 6061-T6\",\n  \"process\": \"cnc\"\n}\n"
    );
    // A stale --expect, an unknown process and nothing to set are refused.
    let e = call(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "note": "x", "expected_revision": before}),
    )
    .unwrap_err();
    assert_eq!(json!(e.code), json!("conflict"));
    let e = call(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": "laser"}),
    )
    .unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
    let e = call(&mut s, "manufacture.set", json!({"part": "p"})).unwrap_err();
    assert_eq!(json!(e.code), json!("usage"));
    // "" clears a field; clearing the last removes the file.
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "material": ""}),
    );
    let v = must(
        &mut s,
        "manufacture.set",
        json!({"part": "p", "process": ""}),
    );
    assert_eq!(v["manufacture"], json!({}));
    assert!(!at.exists());
    assert_eq!(v["revision"], before);
}

#[test]
fn a_method_fits_its_process_and_undoes() {
    let (dir, mut s) = project();
    must(&mut s, "part.create", json!({"part": "p"}));
    let set = |s: &mut Session, mut v: Value| {
        v["part"] = json!("p");
        call(s, "manufacture.set", v)
    };
    let at = dir.path().join("parts/p/manufacture.json");
    set(&mut s, json!({"process": "cnc"})).unwrap();
    let plain = std::fs::read_to_string(&at).unwrap();
    let hash = |s: &Session| {
        ryupdm::content::hash(
            &s.files(),
            &ryucad::doc::id::Id::parse("p", "part").unwrap(),
        )
        .unwrap()
    };
    let content = hash(&s);
    let v = set(&mut s, json!({"method": "milled"})).unwrap();
    assert_eq!(
        v["manufacture"],
        json!({"method": "milled", "process": "cnc"})
    );
    let milled = std::fs::read_to_string(&at).unwrap();
    assert!(milled.contains("\"format\": 2"));
    assert_ne!(hash(&s), content);
    // Each leaves a method without a process that takes it: refused,
    // the file as it was.
    for v in [
        json!({"process": "print"}),
        json!({"process": "sheet_metal"}),
        json!({"process": ""}),
        json!({"method": "powder"}),
    ] {
        let e = set(&mut s, v.clone()).unwrap_err();
        assert_eq!(
            (json!(e.code), &e.details["param"]),
            (json!("invalid_param"), &json!("method")),
            "{v}"
        );
        assert!(e.message.contains("Clear the method"), "{}", e.message);
        assert_eq!(std::fs::read_to_string(&at).unwrap(), milled);
    }
    // Both at once are one change.
    set(&mut s, json!({"process": "print", "method": "powder"})).unwrap();
    set(&mut s, json!({"process": "cnc", "method": ""})).unwrap();
    assert_eq!(std::fs::read_to_string(&at).unwrap(), plain);
    assert_eq!(hash(&s), content);
}
/// Runs git in `dir`, isolated and at a fixed date.
/// Nothing builds from the file, so `doctor` and `check` are what say it
/// doesn't read.
#[test]
fn a_file_that_does_not_read_is_reported_and_repaired() {
    let (dir, mut s) = project();
    must(&mut s, "part.create", json!({"part": "p"}));
    let at = dir.path().join("parts/p/manufacture.json");
    let good = "{\n  \"format\": 2,\n  \"kind\": \"ryucad.manufacture\",\n  \"method\": \"milled\",\n  \"process\": \"cnc\"\n}\n";
    let loose =
        r#"{"kind": "ryucad.manufacture", "process": "cnc", "method": "milled", "format": 2}"#;
    // The last is what a merge leaves when one side set a method and the
    // other changed the process.
    for (text, code) in [
        (good, None),
        (loose, Some("non_canonical")),
        ("{\"format\": ", Some("invalid_json")),
        (
            r#"{"format": 3, "kind": "ryucad.manufacture"}"#,
            Some("format_too_new"),
        ),
        (
            r#"{"format": 1, "kind": "ryucad.manufacture", "process": "laser"}"#,
            Some("invalid_document"),
        ),
        (
            r#"{"format": 2, "kind": "ryucad.manufacture", "method": "milled", "process": "print"}"#,
            Some("invalid_document"),
        ),
    ] {
        std::fs::write(&at, text).unwrap();
        s.reload().unwrap();
        let found: Vec<String> = ryucad::doctor::diagnose(dir.path())
            .into_iter()
            .filter(|i| i.files == ["parts/p/manufacture.json"])
            .map(|i| i.code.to_string())
            .collect();
        assert_eq!(found, Vec::from_iter(code), "{text}");
        let report = match call(&mut s, "check", json!({})) {
            Ok(v) => v,
            Err(e) => json!(e.details),
        };
        let says = report.to_string().contains("parts/p/manufacture.json");
        assert_eq!(says, code.is_some(), "{text}: {report}");
    }
    std::fs::write(&at, loose).unwrap();
    let issues = must(&mut s, "doctor", json!({}))["issues"].clone();
    let id = issues[0]["repairs"][0]["id"].clone();
    must(&mut s, "doctor.repair", json!({"repairs": [id]}));
    assert_eq!(std::fs::read_to_string(&at).unwrap(), good);
}

fn git(dir: &std::path::Path, args: &[&str]) {
    let out = ryupdm::git_env::isolated()
        .args(["-c", "user.name=Test", "-c", "user.email=t@example.com"])
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_AUTHOR_DATE", "2026-11-10T12:00:00Z")
        .env("GIT_COMMITTER_DATE", "2026-11-10T12:00:00Z")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn a_package_is_built_from_the_working_files_or_an_official_release() {
    let (dir, mut s) = project();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    must(&mut s, "part.create", json!({"part": "p"}));
    must(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "box", "id": "b", "params": {"x": 10, "y": 10, "z": 10}}),
    );
    must(
        &mut s,
        "props.set",
        json!({"part": "p", "properties": {"number": "P-1"}}),
    );
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "start"]);
    let id = ryucad::doc::id::Id::parse("p", "part").unwrap();
    let w = ryucad::manufacture::revision(&mut s, &id, None).unwrap();
    assert_eq!((w.label.as_deref(), w.released), (None, false));
    assert_eq!(
        w.commit,
        ryucad::git::repo(dir.path()).unwrap().head_commit()
    );
    assert_eq!(w.content, ryupdm::content::hash(&s.files(), &id).unwrap());
    assert_eq!(w.name(), "working");
    let e = ryucad::manufacture::revision(&mut s, &id, Some("A")).unwrap_err();
    assert_eq!(json!(e.code), json!("label_not_found"));
    must(&mut s, "release.propose", json!({"part": "p"}));
    git(dir.path(), &["add", "."]);
    git(dir.path(), &["commit", "-q", "-m", "p A"]);
    for rev in ["A", "label:A"] {
        let r = ryucad::manufacture::revision(&mut s, &id, Some(rev)).unwrap();
        assert_eq!(
            (r.label.as_deref(), r.released, r.name()),
            (Some("A"), true, "A")
        );
        assert!(r.commit.is_some());
        assert_eq!(r.rev(), r.commit.as_deref());
        assert_eq!(r.to_json()["released"], true);
    }
    let e = ryucad::manufacture::revision(&mut s, &id, Some("HEAD~1")).unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
}

fn add(s: &mut Session, part: &str, mut f: Value) -> Value {
    f["part"] = json!(part);
    must(s, "feature.add", f)
}

/// Part `block`: 40 × 30 × 10 mm from the origin; a sketch `s` on its top
/// with fixed points p1 (10, 15), p2 (30, 15) and p3 (20, 24); M6 tapped
/// through at p1 and p2, ⌀6 H7 through at p3; drawing `d` with a top and
/// a front view; number 100-0001, name Block, material 6061-T6 at
/// 2700 kg/m³.
fn block(s: &mut Session) {
    must(s, "part.create", json!({"part": "block"}));
    add(
        s,
        "block",
        json!({"type": "box", "id": "b", "params": {"x": 40, "y": 30, "z": 10}}),
    );
    add(
        s,
        "block",
        json!({"type": "sketch", "id": "s", "placement": {"origin": [0, 0, 10]}}),
    );
    let mut ops = Vec::new();
    for (i, at) in [[10.0, 15.0], [30.0, 15.0], [20.0, 24.0]]
        .iter()
        .enumerate()
    {
        ops.push(json!({"op": "add", "type": "point", "at": at}));
        ops.push(json!({"op": "add", "type": "fix", "a": format!("p{}", i + 1)}));
    }
    must(
        s,
        "sketch.edit",
        json!({"part": "block", "sketch": "s", "ops": ops}),
    );
    add(
        s,
        "block",
        json!({"type": "hole", "id": "t", "sketch": "s", "points": ["p1", "p2"],
                           "spec": "M6x1.0-6H THRU"}),
    );
    add(
        s,
        "block",
        json!({"type": "hole", "id": "f", "sketch": "s", "points": ["p3"],
                           "spec": "DIA 6 H7 THRU"}),
    );
    must(
        s,
        "drawing.create",
        json!({"part": "block", "drawing": "d", "name": "Block"}),
    );
    must(
        s,
        "drawing.edit",
        json!({"part": "block", "drawing": "d", "ops": [
        {"op": "set", "id": "s1", "fields": {"scale": "1:1"}},
        {"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "top"}},
        {"op": "add", "kind": "view", "value": {"type": "base", "sheet": "s1", "orient": "front",
            "at": ["120 mm", "60 mm"], "hidden": "dashed"}}]}),
    );
    must(
        s,
        "materials.set",
        json!({"name": "6061-T6", "density": "2700 kg/m^3"}),
    );
    must(
        s,
        "props.set",
        json!({"part": "block", "properties":
        {"number": "100-0001", "name": "Block", "material": "6061-T6"}}),
    );
}

fn close(got: &Value, want: f64, tol: f64) {
    let g = got
        .as_f64()
        .unwrap_or_else(|| panic!("a number, not {got}"));
    assert!((g - want).abs() <= tol, "{g} is not {want} within {tol}");
}

#[test]
fn the_summary_says_what_is_ordered_and_what_it_is() {
    let (_dir, mut s) = project();
    block(&mut s);
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "block", "material": "Aluminum 6061-T6", "finish": "anodized black"}),
    );
    let id = ryucad::doc::id::Id::parse("block", "part").unwrap();
    let rev = ryucad::manufacture::revision(&mut s, &id, None).unwrap();
    let v = ryucad::manufacture::what(&mut s, &id, &rev).unwrap();
    assert_eq!(
        (&v["number"], &v["name"]),
        (&json!("100-0001"), &json!("Block"))
    );
    // The file's words, not the PDM material.
    assert_eq!(v["material"], "Aluminum 6061-T6");
    assert_eq!(
        (&v["finish"], &v["colour"]),
        (&json!("anodized black"), &Value::Null)
    );
    assert_eq!(v["box"]["min_mm"], json!([0.0, 0.0, 0.0]));
    assert_eq!(v["box"]["size_mm"], json!([40.0, 30.0, 10.0]));
    // 40 × 30 × 10, less two ⌀5 tap drills and one ⌀6 bore through 10.
    let pi = core::f64::consts::PI;
    let mm3 = 12000.0 - 2.0 * pi * 2.5 * 2.5 * 10.0 - pi * 3.0 * 3.0 * 10.0;
    close(&v["volume"]["m3"], mm3 * 1e-9, 1e-9);
    // The PDM material's density: 2700 kg/m³.
    close(&v["mass"]["kg"], mm3 * 1e-9 * 2700.0, 3e-6);
    // No file and no PDM material: none.
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "block", "material": ""}),
    );
    must(
        &mut s,
        "props.set",
        json!({"part": "block", "properties": {"material": null}}),
    );
    let v = ryucad::manufacture::what(&mut s, &id, &rev).unwrap();
    assert_eq!(v["material"], Value::Null);
}

/// The name of the vertex of `body` at `p` (mm).
fn vertex(body: &Value, p: [f64; 3]) -> String {
    body["vertices"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| (0..3).all(|k| (v["point"][k].as_f64().unwrap() - p[k] * 1e-3).abs() < 1e-9))
        .map(|v| v["name"].as_str().unwrap().to_owned())
        .unwrap_or_else(|| panic!("no vertex at {p:?}"))
}

/// Part `bracket`: a 60 × 40 × 1.5 mm base flange `plate` (1 mm inside
/// radius, K 0.44) with a 20 mm edge flange `f` up from its x = 60 edge,
/// and ⌀4.2 holes through the plate at (15, 20) and (35, 20); number
/// 200-0001.
fn bracket(s: &mut Session) {
    must(s, "part.create", json!({"part": "bracket"}));
    add(
        s,
        "bracket",
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
    let pts = [[0.0, 0.0], [60.0, 0.0], [60.0, 40.0], [0.0, 40.0]];
    let mut ops = Vec::new();
    for (i, at) in pts.iter().enumerate() {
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
        json!({"part": "bracket", "sketch": "s", "ops": ops}),
    );
    add(
        s,
        "bracket",
        json!({"type": "base_flange", "id": "plate", "sketch": "s",
                             "thickness": "1.5 mm", "radius": "1 mm",
                             "allowance": {"k_factor": "0.44"}}),
    );
    let b = must(s, "inspect", json!({"part": "bracket", "feature": "plate"}))["bodies"][0].clone();
    let (a, z) = (vertex(&b, [60.0, 0.0, 1.5]), vertex(&b, [60.0, 40.0, 1.5]));
    let rim = b["edges"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| (e["start"] == a && e["end"] == z) || (e["start"] == z && e["end"] == a))
        .map(|e| format!("bracket/plate/{}", e["name"].as_str().unwrap()))
        .expect("the rim");
    add(
        s,
        "bracket",
        json!({"type": "flange", "id": "f", "edges": [rim],
                             "angle": "90 deg", "length": "20 mm"}),
    );
    for (i, x) in [15.0, 35.0].into_iter().enumerate() {
        add(
            s,
            "bracket",
            json!({"type": "point", "id": format!("c{}", i + 1), "by": "coordinates",
                                 "coordinates": [x, 20.0, 1.5]}),
        );
        add(
            s,
            "bracket",
            json!({"type": "hole", "id": format!("h{}", i + 1), "spec": "DIA 4.2 THRU",
                                 "targets": ["plate"],
                                 "places": {"a": {"at": format!("bracket/c{}", i + 1)}}}),
        );
    }
    must(
        s,
        "props.set",
        json!({"part": "bracket", "properties": {"number": "200-0001"}}),
    );
}

#[test]
fn a_sheets_summary_gives_its_thickness_bends_and_flat() {
    let (_dir, mut s) = project();
    bracket(&mut s);
    block(&mut s);
    let id = ryucad::doc::id::Id::parse("bracket", "part").unwrap();
    let rev = ryucad::manufacture::revision(&mut s, &id, None).unwrap();
    let v = ryucad::manufacture::sheet(&mut s, &id, &rev)
        .unwrap()
        .expect("a sheet");
    close(&v["thickness_mm"], 1.5, 1e-9);
    assert_eq!(v["bend_count"], 1);
    close(&v["bends"][0]["radius_mm"], 1.0, 1e-9);
    close(&v["bends"][0]["angle_deg"], 90.0, 1e-9);
    let flat = must(&mut s, "flat.get", json!({"part": "bracket"}));
    assert_eq!(v["flat_box_mm"], flat["box_mm"]);
    // The recognizer reads the block as a flat 10 mm sheet: a summary
    // with no bends.
    let b = ryucad::doc::id::Id::parse("block", "part").unwrap();
    let r = ryucad::manufacture::revision(&mut s, &b, None).unwrap();
    let flat = ryucad::manufacture::sheet(&mut s, &b, &r)
        .unwrap()
        .expect("a flat sheet");
    assert_eq!(flat["bend_count"], 0);
    // Plan D10's default on a service that takes both: the bent bracket is
    // sheet metal, the plain block (a flat sheet to the recognizer) CNC.
    let jlccnc = ryucad::manufacture::service("jlccnc").unwrap();
    let none = ryucad::doc::manufacture::ManufactureFile::default();
    let pick = |s: &mut Session, part: &ryucad::doc::id::Id, rev| {
        let read = ryucad::manufacture::sheet_read(s, part, rev)
            .unwrap()
            .map(|v| ryucad::manufacture::bent(&v));
        ryucad::manufacture::choose(jlccnc, part.as_str(), None, &none, &read)
            .unwrap()
            .name
    };
    assert_eq!(pick(&mut s, &id, &rev), "sheet_metal");
    assert_eq!(pick(&mut s, &b, &r), "cnc");
}

#[test]
fn threads_and_fits_are_counted_by_spec() {
    let (_dir, mut s) = project();
    block(&mut s);
    let id = ryucad::doc::id::Id::parse("block", "part").unwrap();
    let rev = ryucad::manufacture::revision(&mut s, &id, None).unwrap();
    let (threads, fits) = ryucad::manufacture::threads_and_fits(&mut s, &id, &rev).unwrap();
    assert_eq!(threads, json!([{"spec": "M6x1.0-6H THRU", "count": 2}]));
    assert_eq!(fits, json!([{"spec": "DIA 6 H7 THRU", "count": 1}]));
    // A pattern's instances count each.
    add(
        &mut s,
        "block",
        json!({"type": "pattern", "id": "row", "features": ["t"],
                                "direction": "y", "spacing": 8, "count": 2}),
    );
    let (threads, _) = ryucad::manufacture::threads_and_fits(&mut s, &id, &rev).unwrap();
    assert_eq!(threads, json!([{"spec": "M6x1.0-6H THRU", "count": 4}]));
}

/// An M3 press-in nut component `id` for a 1.5 mm sheet, MPN `mpn`.
fn nut(s: &mut Session, id: &str, mpn: &str) {
    must(s, "part.create", json!({"part": id}));
    add(
        s,
        id,
        json!({"type": "component", "id": "component", "family": "press_in_nut",
                      "thread": "iso_metric:M3",
                      "supplier": {"name": "JLCMC", "mpn": mpn},
                      "dimensions": {"body_diameter": "6.4 mm", "body_height": "1.5 mm",
                                     "shank_diameter": "4.2 mm", "shank_height": "1.5 mm"}}),
    );
}

/// Instance `id` of `of` in `frame` at `origin` (mm).
fn place(s: &mut Session, id: &str, of: &str, origin: [f64; 3], fixed: bool) {
    must(
        s,
        "feature.add",
        json!({"part": "frame", "type": "instance", "id": id, "of": of,
                                  "fixed": fixed, "placement": {"origin": origin}}),
    );
}

/// Assembly `frame`: bracket `b1` at the origin with a nut in each hole
/// and lid `l1` on them, and bracket `b2` 100 mm along x with a nut in
/// its first hole only and lid `l2` on it. The lid is 50 × 40 × 3 mm
/// with ⌀3.4 holes over the bracket's.
fn frame(s: &mut Session) {
    bracket(s);
    nut(s, "nut", "EMJM-S1-M3-1.5");
    must(s, "part.create", json!({"part": "lid"}));
    add(
        s,
        "lid",
        json!({"type": "box", "id": "b", "params": {"x": 50, "y": 40, "z": 3}}),
    );
    for (i, x) in [15.0, 35.0].into_iter().enumerate() {
        add(
            s,
            "lid",
            json!({"type": "point", "id": format!("c{}", i + 1), "by": "coordinates",
                             "coordinates": [x, 20.0, 3.0]}),
        );
        add(
            s,
            "lid",
            json!({"type": "hole", "id": format!("h{}", i + 1), "spec": "DIA 3.4 THRU",
                             "targets": ["b"], "places": {"a": {"at": format!("lid/c{}", i + 1)}}}),
        );
    }
    must(
        s,
        "part.create",
        json!({"part": "frame", "kind": "assembly"}),
    );
    place(s, "b1", "bracket", [0.0, 0.0, 0.0], true);
    place(s, "n1", "nut", [15.0, 20.0, 1.5], false);
    place(s, "n2", "nut", [35.0, 20.0, 1.5], false);
    place(s, "l1", "lid", [0.0, 0.0, 3.0], false);
    place(s, "b2", "bracket", [100.0, 0.0, 0.0], true);
    place(s, "n3", "nut", [115.0, 20.0, 1.5], false);
    place(s, "l2", "lid", [100.0, 0.0, 3.0], false);
}

#[test]
fn inserts_are_the_nuts_seated_in_the_parts_holes() {
    let (_dir, mut s) = project();
    frame(&mut s);
    let id = ryucad::doc::id::Id::parse("bracket", "part").unwrap();
    let rev = ryucad::manufacture::revision(&mut s, &id, None).unwrap();
    let mut warnings = Vec::new();
    let v = ryucad::manufacture::inserts(&mut s, &id, "frame", &rev, &mut warnings).unwrap();
    // b1's, the first: two nuts by MPN.
    assert_eq!(
        v,
        json!([{"mpn": "EMJM-S1-M3-1.5", "part": "nut", "count": 2}])
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    let w = &warnings[0];
    assert_eq!(w["code"], "manufacture_inserts_differ");
    assert_eq!(
        w["occurrences"],
        json!([
            {"occurrence": "frame/b1", "inserts": [{"mpn": "EMJM-S1-M3-1.5", "part": "nut", "count": 2}]},
            {"occurrence": "frame/b2", "inserts": [{"mpn": "EMJM-S1-M3-1.5", "part": "nut", "count": 1}]},
        ])
    );
    // The lid only touches the nuts: none of them is its insert.
    let lid = ryucad::doc::id::Id::parse("lid", "part").unwrap();
    let r = ryucad::manufacture::revision(&mut s, &lid, None).unwrap();
    let mut w = Vec::new();
    assert_eq!(
        ryucad::manufacture::inserts(&mut s, &lid, "frame", &r, &mut w).unwrap(),
        json!([])
    );
    assert!(w.is_empty(), "{w:?}");
    // --in naming a part that isn't an assembly is refused.
    let e = ryucad::manufacture::inserts(&mut s, &lid, "bracket", &r, &mut w).unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
}

/// Part `housing`: a 30 × 30 × 20 mm box, number 300-0001.
fn housing(s: &mut Session) {
    must(s, "part.create", json!({"part": "housing"}));
    add(
        s,
        "housing",
        json!({"type": "box", "id": "b", "params": {"x": 30, "y": 30, "z": 20}}),
    );
    must(
        s,
        "props.set",
        json!({"part": "housing", "properties": {"number": "300-0001"}}),
    );
}

fn ask(part: &str, service: &str) -> ryucad::manufacture::Ask {
    ryucad::manufacture::Ask {
        part: part.into(),
        service: service.into(),
        ..Default::default()
    }
}

/// The zip's entries, by name in order.
fn entries(zip: &[u8]) -> Vec<(String, Vec<u8>)> {
    ryupdm::package::zip::read(zip, 1 << 30, &[]).unwrap()
}

fn names(e: &[(String, Vec<u8>)]) -> Vec<&str> {
    e.iter().map(|(n, _)| n.as_str()).collect()
}

/// The bytes `export` answers for `params`.
fn exported(s: &mut Session, params: Value) -> Vec<u8> {
    let req = ryucad::proto::Request::from_rpc("export", Some(params)).unwrap();
    ryucad::server::answer_live(s, None, None, req)
        .unwrap()
        .binary
        .unwrap()
}

#[test]
fn a_cnc_package_holds_the_step_the_drawings_and_the_summary() {
    let (_dir, mut s) = project();
    block(&mut s);
    let b = ryucad::manufacture::build(&mut s, &ask("block", "jlccnc"), "0.0.0").unwrap();
    assert_eq!(b.file_name, "100-0001-working-jlccnc.zip");
    let e = entries(&b.zip().unwrap());
    assert_eq!(
        names(&e),
        [
            "summary.json",
            "summary.txt",
            "100-0001.step",
            "drawings/d.pdf"
        ]
    );
    // summary.json first, canonical, the answer's summary.
    let summary: Value = serde_json::from_slice(&e[0].1).unwrap();
    assert_eq!(summary, b.summary);
    assert_eq!(
        e[0].1,
        ryucad::doc::canonical::to_string(&b.summary).into_bytes()
    );
    assert_eq!(
        (&summary["kind"], &summary["format"]),
        (&json!("ryucad.manufacture_summary"), &json!(1))
    );
    assert_eq!(
        (
            &summary["service"],
            &summary["process"],
            &summary["quantity"]
        ),
        (&json!("jlccnc"), &json!("cnc"), &json!(1))
    );
    assert_eq!(
        summary["threads"],
        json!([{"spec": "M6x1.0-6H THRU", "count": 2}])
    );
    // The STEP is export's, AP214 in mm, stamped with the epoch (working
    // files with no commit), and ryustep reads one body back.
    assert_eq!(
        e[2].1,
        exported(
            &mut s,
            json!({"part": "block", "format": "step", "schema": "ap214", "unit": "mm",
                   "time_stamp": "1970-01-01T00:00:00"})
        )
    );
    let opts = ryustep::ReadOptions {
        key: ryukei::name::OpKey(1),
        heal: Default::default(),
    };
    let read = ryustep::read(&e[2].1, &opts).unwrap();
    assert_eq!(read.bodies.len(), 1);
    assert!(read.bodies[0].result.is_ok());
    assert!(e[3].1.starts_with(b"%PDF-"));
}

#[test]
fn a_sheet_package_adds_the_flat_dxf_and_the_inserts() {
    let (_dir, mut s) = project();
    frame(&mut s);
    let a = ryucad::manufacture::Ask {
        within: Some("frame".into()),
        ..ask("bracket", "jlccnc")
    };
    let b = ryucad::manufacture::build(&mut s, &a, "0.0.0").unwrap();
    let e = entries(&b.zip().unwrap());
    assert_eq!(
        names(&e),
        [
            "summary.json",
            "summary.txt",
            "200-0001-flat.dxf",
            "200-0001.step"
        ]
    );
    assert_eq!(
        b.summary["process"], "sheet_metal",
        "a sheet, so sheet metal"
    );
    assert_eq!(b.summary["sheet"]["bend_count"], 1);
    assert_eq!(
        b.summary["inserts"],
        json!([{"mpn": "EMJM-S1-M3-1.5", "part": "nut", "count": 2}])
    );
    assert_eq!(
        e[2].1,
        exported(
            &mut s,
            json!({"part": "bracket", "format": "dxf", "unit": "mm"})
        )
    );
    assert!(String::from_utf8_lossy(&e[2].1).contains("BEND_UP"));
}

#[test]
fn a_print_package_holds_the_step_and_a_binary_stl() {
    let (_dir, mut s) = project();
    housing(&mut s);
    let a = ryucad::manufacture::Ask {
        quantity: Some(5),
        ..ask("housing", "jlc3dp")
    };
    let b = ryucad::manufacture::build(&mut s, &a, "0.0.0").unwrap();
    assert_eq!(b.file_name, "300-0001-working-jlc3dp.zip");
    let e = entries(&b.zip().unwrap());
    assert_eq!(
        names(&e),
        [
            "summary.json",
            "summary.txt",
            "300-0001.step",
            "300-0001.stl"
        ]
    );
    assert_eq!(
        (&b.summary["process"], &b.summary["quantity"]),
        (&json!("print"), &json!(5))
    );
    let stl = &e[3].1;
    let n = u32::from_le_bytes(stl[80..84].try_into().unwrap()) as usize;
    assert_eq!(stl.len(), 84 + 50 * n, "binary STL");
    assert_eq!(n, 12, "a box is twelve triangles");
    assert!(
        stl.starts_with(b"ryucad 0.0.0 housing mm"),
        "the stamped version"
    );
}

/// Part `plate`: a flat 50 × 30 × 2 mm base flange with no bends, number
/// 400-0001: a laser-cut plate.
fn plate(s: &mut Session) {
    must(s, "part.create", json!({"part": "plate"}));
    add(
        s,
        "plate",
        json!({"type": "sketch", "id": "s", "plane": "xy"}),
    );
    let pts = [[0.0, 0.0], [50.0, 0.0], [50.0, 30.0], [0.0, 30.0]];
    let mut ops = Vec::new();
    for (i, at) in pts.iter().enumerate() {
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
        json!({"part": "plate", "sketch": "s", "ops": ops}),
    );
    add(
        s,
        "plate",
        json!({"type": "base_flange", "id": "f", "sketch": "s",
                           "thickness": "2 mm", "radius": "1 mm",
                           "allowance": {"k_factor": "0.44"}}),
    );
    must(
        s,
        "props.set",
        json!({"part": "plate", "properties": {"number": "400-0001"}}),
    );
}

#[test]
fn a_flat_plate_asked_as_sheet_metal_packages_with_its_flat_dxf() {
    let (_dir, mut s) = project();
    plate(&mut s);
    // No bends: the default is the service's first, cnc.
    let b = ryucad::manufacture::build(&mut s, &ask("plate", "jlccnc"), "0.0.0").unwrap();
    assert_eq!(b.summary["process"], "cnc");
    assert_eq!(
        names(&entries(&b.zip().unwrap())),
        ["summary.json", "summary.txt", "400-0001.step"]
    );
    // Asked as sheet metal, a laser-cut plate: taken, with its flat.
    let a = ryucad::manufacture::Ask {
        process: Some("sheet_metal".into()),
        ..ask("plate", "jlccnc")
    };
    let b = ryucad::manufacture::build(&mut s, &a, "0.0.0").unwrap();
    assert_eq!(b.summary["process"], "sheet_metal");
    assert_eq!(b.summary["sheet"]["bend_count"], 0);
    let e = entries(&b.zip().unwrap());
    assert_eq!(
        names(&e),
        [
            "summary.json",
            "summary.txt",
            "400-0001-flat.dxf",
            "400-0001.step"
        ]
    );
    assert_eq!(
        e[2].1,
        exported(
            &mut s,
            json!({"part": "plate", "format": "dxf", "unit": "mm"})
        )
    );
    // Filed as sheet metal: the same.
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "plate", "process": "sheet_metal"}),
    );
    let b = ryucad::manufacture::build(&mut s, &ask("plate", "jlccnc"), "0.0.0").unwrap();
    assert_eq!(b.summary["process"], "sheet_metal");
}

fn codes(w: &[Value]) -> Vec<&str> {
    w.iter().map(|w| w["code"].as_str().unwrap()).collect()
}

#[test]
fn packages_warn_and_refuse_in_the_agents_terms() {
    let (dir, mut s) = project();
    block(&mut s);
    housing(&mut s);
    frame(&mut s);
    // Working files are always marked; the block has a material and a
    // drawing, so nothing else is said.
    let b = ryucad::manufacture::build(&mut s, &ask("block", "jlccnc"), "0.0.0").unwrap();
    assert_eq!(codes(&b.warnings), ["manufacture_unreleased"]);
    assert_eq!(b.warnings[0]["state"], "in_work");
    // The housing names no material.
    let b = ryucad::manufacture::build(&mut s, &ask("housing", "jlc3dp"), "0.0.0").unwrap();
    assert_eq!(
        codes(&b.warnings),
        ["manufacture_unreleased", "manufacture_no_material"]
    );
    // A tapped part with no drawing, made by CNC.
    must(&mut s, "part.create", json!({"part": "tapped"}));
    add(
        &mut s,
        "tapped",
        json!({"type": "box", "id": "b", "params": {"x": 20, "y": 20, "z": 10}}),
    );
    add(
        &mut s,
        "tapped",
        json!({"type": "point", "id": "c", "by": "coordinates", "coordinates": [10, 10, 10]}),
    );
    add(
        &mut s,
        "tapped",
        json!({"type": "hole", "id": "h", "spec": "M4x0.7-6H THRU", "targets": ["b"],
                                 "places": {"a": {"at": "tapped/c"}}}),
    );
    must(
        &mut s,
        "manufacture.set",
        json!({"part": "tapped", "material": "Steel"}),
    );
    let b = ryucad::manufacture::build(&mut s, &ask("tapped", "jlccnc"), "0.0.0").unwrap();
    assert_eq!(
        codes(&b.warnings),
        ["manufacture_unreleased", "manufacture_needs_drawing"]
    );
    assert_eq!(
        (&b.warnings[1]["threads"], &b.warnings[1]["fits"]),
        (&json!(1), &json!(0))
    );
    // Refusals.
    let refused = |s: &mut Session, a: ryucad::manufacture::Ask| {
        json!(ryucad::manufacture::build(s, &a, "0.0.0").unwrap_err().code)
    };
    // A plate with a boss is no sheet at all: sheet_metal is refused. (The
    // block, a flat sheet to the recognizer, is taken as one: Task 14's
    // flat plate test.)
    must(&mut s, "part.create", json!({"part": "bossed"}));
    add(
        &mut s,
        "bossed",
        json!({"type": "box", "id": "blk", "params": {"x": 40, "y": 30, "z": 2}}),
    );
    add(
        &mut s,
        "bossed",
        json!({"type": "cylinder", "id": "boss", "params": {"radius": 3, "height": 10},
                                 "placement": {"origin": [20, 15, 0]}, "operation": "join",
                                 "targets": ["blk"]}),
    );
    let sheet = ryucad::manufacture::Ask {
        process: Some("sheet_metal".into()),
        ..ask("bossed", "jlccnc")
    };
    assert_eq!(refused(&mut s, sheet), json!("manufacture_not_sheet"));
    let print = ryucad::manufacture::Ask {
        process: Some("cnc".into()),
        ..ask("housing", "jlc3dp")
    };
    assert_eq!(refused(&mut s, print), json!("invalid_param"));
    assert_eq!(
        refused(&mut s, ask("frame", "jlccnc")),
        json!("invalid_param")
    );
    assert_eq!(
        refused(&mut s, ask("block", "pcbway")),
        json!("invalid_param")
    );
    let none = ryucad::manufacture::Ask {
        quantity: Some(0),
        ..ask("block", "jlccnc")
    };
    assert_eq!(refused(&mut s, none), json!("invalid_param"));
    // A drawing that doesn't read fails the whole package, naming it.
    std::fs::write(dir.path().join("parts/block/drawings/d.json"), "{ nope").unwrap();
    s.reload().unwrap();
    let e = ryucad::manufacture::build(&mut s, &ask("block", "jlccnc"), "0.0.0").unwrap_err();
    assert_eq!(json!(e.code), json!("package_failed"));
    assert_eq!(e.details["failures"][0]["file"], "drawings/d.pdf");
}

#[test]
fn the_request_writes_the_zip_out_into_or_as_a_folder() {
    let (dir, mut s) = project();
    housing(&mut s);
    let away = tempfile::tempdir().unwrap();
    let into = away.path().to_string_lossy().into_owned();
    let call_bytes = |s: &mut Session, p: Value| {
        let req = ryucad::proto::Request::from_rpc("manufacture.package", Some(p)).unwrap();
        ryucad::server::answer_live(s, None, None, req)
    };
    let a = call_bytes(
        &mut s,
        json!({"part": "housing", "for": "jlc3dp", "into": into}),
    )
    .unwrap();
    let zip = std::fs::read(away.path().join("300-0001-working-jlc3dp.zip")).unwrap();
    assert_eq!(a.result["file_name"], "300-0001-working-jlc3dp.zip");
    assert_eq!(a.result["files"][0]["path"], "summary.json");
    assert_eq!(
        codes(a.result["warnings"].as_array().unwrap()),
        ["manufacture_unreleased", "manufacture_no_material"]
    );
    // No target: the bytes follow the answer, the same zip.
    let b = call_bytes(&mut s, json!({"part": "housing", "for": "jlc3dp"})).unwrap();
    assert_eq!(b.binary.unwrap(), zip);
    // A folder: the files themselves.
    let folder = format!("{}/pkg/", away.path().display());
    call_bytes(
        &mut s,
        json!({"part": "housing", "for": "jlc3dp", "out": folder}),
    )
    .unwrap();
    assert!(away.path().join("pkg/summary.txt").is_file());
    assert!(away.path().join("pkg/300-0001.stl").is_file());
    // Never a folder inside the project.
    let inside = format!("{}/pkg/", dir.path().display());
    let e = call_bytes(
        &mut s,
        json!({"part": "housing", "for": "jlc3dp", "out": inside}),
    )
    .unwrap_err();
    assert_eq!(json!(e.code), json!("invalid_param"));
    assert!(ryucad::daemon::LONG.contains(&"manufacture.package"));
}

/// Part `two`: two separate 20 mm boxes, 40 mm apart, number 500-0001;
/// neither founded by a base flange, so `sheet.get` asks for a solid.
fn two(s: &mut Session) {
    must(s, "part.create", json!({"part": "two"}));
    add(
        s,
        "two",
        json!({"type": "box", "id": "a", "params": {"x": 20, "y": 20, "z": 20}}),
    );
    add(
        s,
        "two",
        json!({"type": "box", "id": "b", "params": {"x": 20, "y": 20, "z": 20},
               "placement": {"origin": [40, 0, 0]}, "operation": "new"}),
    );
    must(
        s,
        "props.set",
        json!({"part": "two", "properties": {"number": "500-0001"}}),
    );
}

#[test]
fn a_part_of_two_solids_packages_for_print_and_machining() {
    let (_dir, mut s) = project();
    two(&mut s);
    let e = call(&mut s, "sheet.get", json!({"part": "two"})).unwrap_err();
    assert_eq!(e.details["solids"], json!(["a", "b"]), "two solids: {e:?}");
    let p = ryucad::manufacture::build(&mut s, &ask("two", "jlc3dp"), "0.0.0").unwrap();
    assert_eq!(p.summary["process"], json!("print"));
    let c = ryucad::manufacture::build(&mut s, &ask("two", "jlccnc"), "0.0.0").unwrap();
    assert_eq!(c.summary["process"], json!("cnc"), "no sheet: the default");
    let asked = ryucad::manufacture::Ask {
        process: Some("cnc".into()),
        ..ask("two", "jlccnc")
    };
    ryucad::manufacture::build(&mut s, &asked, "0.0.0").unwrap();
    let sheet = ryucad::manufacture::Ask {
        process: Some("sheet_metal".into()),
        ..ask("two", "jlccnc")
    };
    let e = ryucad::manufacture::build(&mut s, &sheet, "0.0.0").unwrap_err();
    assert_eq!(json!(e.code), json!("manufacture_not_sheet"), "{e:?}");
    assert_eq!(e.details["reason"], json!("several_solids"));
}

/// #2246: a flange that no longer builds fails the package's DXF as it
/// always failed its STEP, each naming it, under the code it had.
#[test]
fn a_sheet_package_refuses_a_failing_flange_in_every_file() {
    let (_dir, mut s) = project();
    bracket(&mut s);
    must(
        &mut s,
        "feature.edit",
        json!({"part": "bracket", "id": "f", "setback": "5 mm"}),
    );
    let sheet = ryucad::manufacture::Ask {
        process: Some("sheet_metal".into()),
        ..ask("bracket", "jlccnc")
    };
    let e = ryucad::manufacture::build(&mut s, &sheet, "0.0.0").unwrap_err();
    assert_eq!(json!(e.code), json!("package_failed"), "{e:?}");
    let failed: Vec<(&Value, &Value)> = e.details["failures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (&f["file"], &f["code"]))
        .collect();
    let refused = json!("export_failed");
    assert_eq!(
        failed,
        [
            (&json!("200-0001.step"), &refused),
            (&json!("200-0001-flat.dxf"), &refused)
        ]
    );
}

/// A tube 200 mm across and long, 5 µm thick: its volume is right, but
/// its bound, a hundred-thousandth of its size over its whole skin, is
/// larger than it is.
fn foil(s: &mut Session) {
    must(s, "part.create", json!({"part": "foil"}));
    for (id, r, op) in [("tube", "100 mm", "new"), ("bore", "99.995 mm", "cut")] {
        let mut f = json!({"type": "cylinder", "id": id, "params": {"radius": r, "height": 200},
                           "operation": op});
        if op == "cut" {
            f["targets"] = json!(["tube"]);
        }
        add(s, "foil", f);
    }
}

/// #2424: a volume whose bound is as large as it is isn't given out
/// unsaid. `mass` and `measure` warn, and a shop gets no package.
#[test]
fn a_volume_that_says_nothing_is_warned_of_and_never_packaged() {
    let (_dir, mut s) = project();
    must(
        &mut s,
        "materials.set",
        json!({"name": "al", "density": "2700 kg/m^3", "default": true}),
    );
    foil(&mut s);
    let m = must(&mut s, "mass", json!({"of": "foil"}));
    let v = &m["volume"];
    assert!(v["bound_m3"].as_f64() >= v["m3"].as_f64(), "{m}");
    assert_eq!(codes(m["warnings"].as_array().unwrap()), ["mass_uncertain"]);
    let w = &m["warnings"][0];
    assert_eq!(w["of"], "foil/tube");
    assert_eq!(
        w["uncertain"],
        json!(["volume", "mass", "centre", "inertia"])
    );
    assert!(
        w["message"]
            .as_str()
            .unwrap()
            .starts_with("foil/tube: don't use its volume, mass, centre and inertia"),
        "{w}"
    );
    let m = must(&mut s, "measure", json!({"entities": ["foil/tube"]}));
    assert_eq!(codes(m["warnings"].as_array().unwrap()), ["mass_uncertain"]);
    assert_eq!(m["warnings"][0]["uncertain"], json!(["volume"]));
    let e = ryucad::manufacture::build(&mut s, &ask("foil", "jlc3dp"), "0.0.0").unwrap_err();
    assert_eq!(json!(e.code), "mass_uncertain", "{e:?}");
    assert_eq!(e.details["solids"], json!(["foil/tube"]));
    // A block says nothing of the kind.
    block(&mut s);
    for (method, ask) in [
        ("mass", json!({"of": "block"})),
        ("measure", json!({"entities": ["block/b"]})),
    ] {
        let m = must(&mut s, method, ask);
        assert!(m.get("warnings").is_none(), "{m}");
    }
}

/// #2424's own body: a cone united with a block whose face is 1e-7 rad
/// off the cone's side. Its volume, once minus a litre, is 70.2003 cm³ to
/// every digit given, so nothing is warned of and it is packaged.
#[test]
fn a_cut_near_a_parabola_is_weighed_and_packaged() {
    let (_dir, mut s) = project();
    must(&mut s, "part.create", json!({"part": "p"}));
    add(
        &mut s,
        "p",
        json!({"type": "cone", "id": "cone", "params": {"radius": 10, "height": 9.5}}),
    );
    add(
        &mut s,
        "p",
        json!({"type": "box", "id": "box", "params": {"x": 30, "y": 30, "z": 78},
               "placement": {"origin": [-28.257073112180112, -15, -17.38007617423931],
                             "z": [0.7249995024693563, 0, 0.6887493894147463],
                             "x": [0.6887493894147463, 0, -0.7249995024693563]}}),
    );
    add(
        &mut s,
        "p",
        json!({"type": "boolean", "id": "both", "op": "unite", "target": "cone", "tools": ["box"]}),
    );
    let m = must(&mut s, "mass", json!({"of": "p"}));
    assert_eq!(m["warnings"][0]["code"], "material_missing", "{m}");
    assert_eq!(m["warnings"].as_array().unwrap().len(), 1, "{m}");
    let v = m["volume"]["m3"].as_f64().unwrap();
    assert!((v - 70.200276e-6).abs() < 1e-12, "{m}");
    ryucad::manufacture::build(&mut s, &ask("p", "jlccnc"), "0.0.0").unwrap();
}
