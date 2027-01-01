//! Every answer's lengths in the project's unit too (#1637, Q2213).
//! `answer_live` gives each answer its siblings, and in debug builds
//! `measure::check_units` judges it, so every test's request is a walk
//! over a millimetre project (`init`'s default). Here each method of
//! `Request` is walked over [`project`], or names the tests whose calls
//! of it are judged: a source scan keeps a new method from being missed.

use crate::session::Session;
use crate::testing::{call, fresh};
use serde_json::{Value, json};

/// The project the walks run over: millimetres, a plate with a tapped
/// hole, a cylinder and a sketch. Tasks 21-26 add what their answers
/// need.
pub(crate) fn project() -> (tempfile::TempDir, Session) {
    let (dir, mut s) = fresh();
    call(&mut s, "part.create", json!({"part": "p"})).unwrap();
    for mut f in [
        json!({"type": "box", "id": "pl", "params": {"x": 40, "y": 40, "z": 12}}),
        json!({"type": "cylinder", "id": "c", "params": {"radius": 3, "height": 4},
               "placement": {"origin": [60, 0, 0]}}),
        json!({"type": "sketch", "id": "t", "placement": {"origin": [0, 0, 12]}}),
        // A skin 1 µm thick, which check reports as faces too close.
        json!({"type": "box", "id": "thin", "params": {"x": 5, "y": 5, "z": 0.001},
               "placement": {"origin": [0, 60, 0]}}),
        // A datum point, whose rebuild report gives its origin in metres.
        json!({"type": "point", "id": "q", "by": "coordinates",
               "coordinates": ["1 mm", "2 mm", "3 mm"]}),
    ] {
        f["part"] = json!("p");
        call(&mut s, "feature.add", f).unwrap();
    }
    call(
        &mut s,
        "sketch.edit",
        json!({"part": "p", "sketch": "t", "ops": [
            {"op": "add", "type": "point", "at": [20, 20]},
            {"op": "add", "type": "fix", "a": "p1"}]}),
    )
    .unwrap();
    call(
        &mut s,
        "feature.add",
        json!({"part": "p", "type": "hole", "id": "m6", "sketch": "t",
               "spec": "M6x1.0-6H 15 DEEP, DRILL 18 DEEP", "targets": ["pl"]}),
    )
    .unwrap();
    // A sheet-metal tray, for its report and flat.
    crate::sheet_metal::tests::tray(&mut s, "sm");
    // An assembly of two plates, the second fastened onto the first so
    // they overlap, and an explode pulling it 30 mm along x.
    call(
        &mut s,
        "part.create",
        json!({"part": "a", "kind": "assembly"}),
    )
    .unwrap();
    for f in [
        json!({"type": "instance", "id": "i1", "of": "p", "fixed": true}),
        json!({"type": "instance", "id": "i2", "of": "p", "placement": {"origin": [20, 0, 0]}}),
        json!({"type": "mate", "id": "m", "form": "fastened", "a": "a/i1", "b": "a/i2"}),
    ] {
        let mut f = f;
        f["part"] = json!("a");
        call(&mut s, "feature.add", f).unwrap();
    }
    call(
        &mut s,
        "explode.save",
        json!({"part": "a", "explode": "x",
               "steps": [{"instances": ["i2"], "translate": [30, 0, 0]}]}),
    )
    .unwrap();
    (dir, s)
}

type Params = fn(&mut Session) -> Value;

/// Each method walked here, with its params over [`project`].
pub(crate) const WALKED: &[(&str, Params)] = &[
    ("inspect", |_| json!({"part": "p"})),
    ("holes.list", |_| json!({"part": "p"})),
    ("sketch.get", |_| json!({"part": "p", "sketch": "t"})),
    ("rebuild", |_| json!({"part": "p"})),
    ("measure", |_| json!({"entities": ["p/pl", "p/c"]})),
    ("check", |_| json!({"part": "p"})),
    ("holes.check", |_| json!({"part": "p", "solid": "pl"})),
    ("mfg.check", |_| json!({"part": "p", "process": "cnc"})),
    ("sheet.get", |_| json!({"part": "sm"})),
    ("flat.get", |_| json!({"part": "sm"})),
    ("interference", |_| json!({"part": "a"})),
    ("assembly.solve", |_| json!({"part": "a"})),
    ("assembly.tree", |_| json!({"part": "a"})),
    ("explode.list", |_| json!({"part": "a"})),
    ("explode.show", |_| json!({"part": "a", "explode": "x"})),
    ("mass", |_| json!({"of": "p"})),
];

/// Each other method, and a file whose tests call it: `answer_live`'s
/// debug check judges every answer they get, in their millimetre
/// projects.
pub(crate) const COVERED: &[(&str, &str)] = &[
    ("project.init", "src/server/tests.rs"),
    ("project.info", "src/server/tests.rs"),
    ("part.create", "src/sweep_view/tests.rs"),
    ("part.delete", "src/pdm.rs"),
    ("part.ensure", "src/client.rs"),
    ("part.list", "src/sweep_view/tests.rs"),
    ("part.uses", "src/uses.rs"),
    ("feature.add", "src/feature/field.rs"),
    ("feature.edit", "src/feature/thread.rs"),
    ("feature.delete", "src/graph.rs"),
    ("feature.move", "src/graph.rs"),
    ("feature.list", "src/graph.rs"),
    ("feature.show", "src/feature/field.rs"),
    ("feature.types", "src/feature/mod.rs"),
    ("param.list", "src/annotation/propose.rs"),
    ("param.set", "src/equations.rs"),
    ("param.delete", "src/annotation/propose.rs"),
    ("param.rename", "src/client.rs"),
    ("pdm.init", "src/pdm.rs"),
    ("pdm.new_id", "src/pdm.rs"),
    ("pdm.config", "src/pdm.rs"),
    ("pdm.configure", "src/pdm.rs"),
    ("props.get", "src/pdm.rs"),
    ("props.set", "src/materials.rs"),
    ("release.propose", "src/insert.rs"),
    ("bom.get", "src/explode.rs"),
    ("bom.diff", "src/bom.rs"),
    ("bom.where_used", "src/client.rs"),
    ("bom.renumber", "src/annotation/propose.rs"),
    ("release.list", "src/package.rs"),
    ("release.check", "src/package.rs"),
    ("release.package", "src/client.rs"),
    ("release.package.verify", "src/client.rs"),
    ("release.sync", "src/release.rs"),
    ("release.obsolete", "src/package.rs"),
    ("manufacture.set", "tests/manufacture.rs"),
    ("manufacture.package", "tests/manufacture.rs"),
    ("mfg.profiles", "tests/mfg.rs"),
    ("sketch.edit", "src/sweep_view/tests.rs"),
    ("sketch.solve", "src/sketch.rs"),
    ("path.get", "src/path/tests.rs"),
    ("sweep.get", "src/sweep_view/tests.rs"),
    ("assembly.move", "src/places.rs"),
    ("assembly.sweep", "src/motion.rs"),
    ("forms.list", "tests/form_drawings.rs"),
    ("fasteners.list", "src/fasteners.rs"),
    ("fasteners.check", "src/fasteners/check.rs"),
    ("fasteners.place", "src/fasteners/place.rs"),
    ("components.place", "src/server/tests.rs"),
    ("components.update", "src/check.rs"),
    ("components.families", "src/server/tests.rs"),
    ("components.sync", "src/server/tests.rs"),
    ("components.sources", "tests/cli.rs"),
    ("components.search", "tests/cli.rs"),
    ("components.show", "tests/cli.rs"),
    ("standards.list", "tests/cli.rs"),
    ("hole.derive", "src/hole.rs"),
    ("measure.hide", "src/server/tests.rs"),
    ("measure.save", "src/annotation.rs"),
    ("measure.list", "src/server/tests.rs"),
    ("measure.get", "src/server/tests.rs"),
    ("measure.edit", "tests/cli.rs"),
    ("measure.delete", "src/annotation.rs"),
    ("clearance", "src/clearance.rs"),
    ("envelope", "src/client.rs"),
    ("feature_faces.get", "tests/direct_edits.rs"),
    ("blends.get", "src/session.rs"),
    ("deps.add", "src/deps.rs"),
    ("deps.fetch", "src/deps.rs"),
    ("deps.list", "src/deps.rs"),
    ("deps.update", "src/deps.rs"),
    ("insert.update", "src/insert.rs"),
    ("deps.parts", "src/deps.rs"),
    ("deps.outdated", "src/deps.rs"),
    ("deps.uses", "src/deps.rs"),
    ("deps.remove", "src/deps.rs"),
    ("equations.list", "tests/cli.rs"),
    ("materials.list", "src/materials.rs"),
    ("materials.set", "src/materials.rs"),
    ("appearance.get", "src/file_styles.rs"),
    ("appearance.set", "src/file_styles.rs"),
    ("appearance.clear", "src/annotation/propose.rs"),
    ("materials.delete", "src/materials.rs"),
    ("import", "src/import/convert.rs"),
    ("import.convert", "src/import/convert.rs"),
    ("import.report", "src/file_styles.rs"),
    ("export", "src/stdio.rs"),
    ("check_format", "src/server/tests.rs"),
    ("diff", "src/annotation/propose.rs"),
    ("merge.status", "src/validate.rs"),
    ("merge.preview", "tests/cli.rs"),
    ("worktree.list", "tests/cli.rs"),
    ("branch.list", "src/branch.rs"),
    ("branch.switch", "src/branch.rs"),
    ("merge.resolve", "src/batch.rs"),
    ("batch", "src/client.rs"),
    ("daemon.status", "src/server/tests.rs"),
    ("request.cancel", "tests/cli.rs"),
    ("session.hello", "src/stdio.rs"),
    ("participant.list", "src/explode.rs"),
    ("subscribe", "tests/cli.rs"),
    ("selection.get", "src/server/tests.rs"),
    ("selection.set", "src/entity.rs"),
    ("camera.get", "src/server/tests.rs"),
    ("camera.set", "src/views.rs"),
    ("view.list", "src/views.rs"),
    ("view.save", "src/views.rs"),
    ("view.delete", "src/views.rs"),
    ("view.rename", "src/views.rs"),
    ("compare.get", "src/server/tests.rs"),
    ("compare.set", "src/server/tests.rs"),
    ("view.focus", "src/assembly.rs"),
    ("view.follow", "src/server/tests.rs"),
    ("participant.mode", "src/release.rs"),
    ("visibility.set", "src/visibility.rs"),
    ("xray.set", "src/visibility.rs"),
    ("explode.save", "src/annotation/propose.rs"),
    ("explode.delete", "src/annotation/propose.rs"),
    ("motion.list", "src/motion.rs"),
    ("motion.save", "src/annotation/propose.rs"),
    ("motion.delete", "src/annotation/propose.rs"),
    ("motion.frames", "src/playback.rs"),
    ("drawing.list", "tests/corpus.rs"),
    ("drawing.create", "src/annotation/propose.rs"),
    ("drawing.edit", "src/measures.rs"),
    ("drawing.delete", "src/annotation/propose.rs"),
    ("drawing.rename", "src/annotation/propose.rs"),
    ("drawing.get", "src/package.rs"),
    ("drawing.describe", "tests/cli.rs"),
    ("drawing.render", "tests/drawing_annotations.rs"),
    ("drawing.export", "src/client.rs"),
    ("drawing.layout", "src/annotation/propose.rs"),
    ("drawing.lint", "tests/drawing_annotations.rs"),
    ("drawing.lint.configure", "tests/drawing_annotations.rs"),
    ("annotation.propose", "src/annotation/propose.rs"),
    ("annotation.apply", "src/annotation/propose.rs"),
    ("annotation.create", "src/annotation.rs"),
    ("annotation.list", "src/annotation.rs"),
    ("annotation.show", "src/annotation.rs"),
    ("annotation.reply", "src/annotation.rs"),
    ("annotation.claim", "src/annotation.rs"),
    ("annotation.resolve", "src/annotation.rs"),
    ("annotation.reject", "src/annotation.rs"),
    ("annotation.reopen", "src/annotation.rs"),
    ("annotation.edit", "src/annotation.rs"),
    ("annotation.delete", "src/annotation.rs"),
    ("motion.show", "src/playback.rs"),
    ("section.get", "src/section.rs"),
    ("section.set", "src/views.rs"),
    ("highlight.set", "src/server/tests.rs"),
    ("highlight.clear", "src/server/tests.rs"),
    ("activity.log", "src/server/ensure.rs"),
    ("undo", "src/import/convert.rs"),
    ("redo", "src/server/tests.rs"),
    ("config.get", "tests/cli.rs"),
    ("config.set", "src/check.rs"),
    ("cache.stats", "tests/cli.rs"),
    ("cache.clear", "tests/cli.rs"),
    ("cache.login", "tests/cli.rs"),
    ("cache.logout", "tests/cli.rs"),
    ("cache.warm", "tests/cli.rs"),
    ("history.log", "tests/cli.rs"),
    ("mesh.get", "src/stdio.rs"),
    ("render", "src/testing.rs"),
    ("doctor", "src/check.rs"),
    ("doctor.repair", "src/import/update.rs"),
    ("activity.set", "src/server/tests.rs"),
    ("app.open", "src/server/tests.rs"),
    ("daemon.shutdown", "tests/daemon.rs"),
];

/// `Request`'s methods, read from its variants' `#[serde(rename)]`s.
fn methods() -> Vec<&'static str> {
    let src = include_str!("../proto.rs");
    let body = &src[src.find("pub enum Request {").unwrap()..];
    let body = &body[..body.find("\n}\n").unwrap()];
    body.split("\n    #[serde(rename = \"")
        .skip(1)
        .map(|t| &t[..t.find('"').unwrap()])
        .collect()
}

#[test]
fn every_walked_answer_has_its_lengths_in_the_unit() {
    let (_dir, mut s) = project();
    // The daemon's live session, so its methods (explode.show) answer too.
    let mut live = crate::live::Live::new();
    let mut call = |s: &mut Session, method: &str, params: Value| {
        crate::testing::call_live(s, &mut live, None, method, params)
    };
    for (method, params) in WALKED {
        let p = params(&mut s);
        let v = call(&mut s, method, p.clone()).unwrap_or_else(|e| panic!("{method} {p}: {e:?}"));
        if let Err(k) = crate::measure::check_units(&v) {
            panic!("{method}: {k} has no sibling in the unit: {v}");
        }
    }
    // Lengths the walk can see by name, one per answer.
    // rebuild answers raw text, so its report gets its siblings itself:
    // the datum point's origin.
    let rebuilt = call(&mut s, "rebuild", json!({"part": "p"})).unwrap();
    let q = rebuilt["parts"][0]["features"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == "q")
        .unwrap_or_else(|| panic!("{rebuilt}"));
    assert_eq!(q["datum"]["origin"], "(1 mm, 2 mm, 3 mm)", "{q}");
    let m = call(&mut s, "measure", json!({"entities": ["p/pl", "p/c"]})).unwrap();
    assert!(m.to_string().contains(" mm\""), "{m}");
    // check: a thin wall's distance and its two points.
    let c = call(&mut s, "check", json!({"part": "p"})).unwrap();
    let thin = c["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "faces_too_close")
        .unwrap_or_else(|| panic!("{c}"));
    assert!(
        thin["distance"]
            .as_str()
            .is_some_and(|t| t.ends_with(" mm")),
        "{thin}"
    );
    assert!(
        thin["at_value"][0]
            .as_str()
            .is_some_and(|t| t.ends_with(" mm)")),
        "{thin}"
    );
    // holes.check: the M6's thread runs past the 12 mm plate.
    let h = call(&mut s, "holes.check", json!({"part": "p", "solid": "pl"})).unwrap();
    let past = h["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["code"] == "hole_thread_past_material")
        .unwrap_or_else(|| panic!("{h}"));
    assert_eq!(past["details"]["material"], "12 mm", "{past}");
    assert_eq!(past["details"]["thread"], "15 mm", "{past}");
    // The sheet-metal report and its flat.
    let r = call(&mut s, "sheet.get", json!({"part": "sm"})).unwrap();
    assert!(
        r["thickness"].as_str().is_some_and(|t| t.ends_with(" mm")),
        "{r}"
    );
    assert!(
        r["bends"][0]["radius"]
            .as_str()
            .is_some_and(|t| t.ends_with(" mm")),
        "{r}"
    );
    let f = call(&mut s, "flat.get", json!({"part": "sm"})).unwrap();
    assert!(f.to_string().contains(" mm\""), "{f}");
    // The assembly: the plates' overlap and the explode. The solve's
    // lengths are poses alone, which an agent writes back into instance
    // files, so they keep no sibling (see the next test).
    let i = call(&mut s, "interference", json!({"part": "a"})).unwrap();
    assert!(i.to_string().contains(" mm"), "{i}");
    let e = call(&mut s, "explode.show", json!({"part": "a", "explode": "x"})).unwrap();
    assert!(e.to_string().contains(" mm"), "{e}");
    // mass: its centre's bound and its volume.
    let m = call(&mut s, "mass", json!({"of": "p"})).unwrap();
    assert!(
        m["centre_bound"]
            .as_str()
            .is_some_and(|t| t.ends_with(" mm")),
        "{m}"
    );
    assert!(
        m["volume"]["value"]
            .as_str()
            .is_some_and(|t| t.ends_with("mm^3")),
        "{m}"
    );
}

#[test]
fn every_method_is_walked_or_covered() {
    let methods = methods();
    assert!(methods.len() > 150, "{methods:?}");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut left = Vec::new();
    for m in &methods {
        if WALKED.iter().any(|(w, _)| w == m) {
            continue;
        }
        match COVERED.iter().find(|(c, _)| c == m) {
            Some((_, file)) => {
                let text = std::fs::read_to_string(root.join(file)).unwrap();
                assert!(
                    text.contains(&format!("\"{m}\"")),
                    "{file} doesn't call {m}"
                );
            }
            None => left.push(*m),
        }
    }
    assert!(
        left.is_empty(),
        "walk these here, or name the tests that call them: {left:?}"
    );
    for (c, _) in COVERED {
        assert!(methods.contains(c), "{c} is no method");
    }
}

#[test]
fn files_in_answers_are_left_as_stored() {
    // A view file is written back as read; a sibling there would be an
    // unknown field.
    let mut v = json!({"view": {"kind": "ryucad.view", "format": 1, "eye_m": [0.1, 0.0, 0.0]},
                       "eye_m": [0.1, 0.0, 0.0]});
    crate::measure::with_units(&mut v, crate::units::Unit::Mm, &[]);
    assert!(v["view"].get("eye").is_none(), "{v}");
    assert_eq!(v["eye"], "(100 mm, 0 mm, 0 mm)");
    assert!(crate::measure::check_units(&v).is_ok());
}

#[test]
fn a_solved_pose_writes_back_into_its_instance_file() {
    // An agent copies a solve's pose into the instance's file, as the
    // assembly bar's project does: the file's reader refuses a field it
    // doesn't know, so a pose keeps no sibling.
    let (dir, mut s) = project();
    let solved = call(&mut s, "assembly.solve", json!({"part": "a"})).unwrap();
    let pose = solved["instances"]["i2"]["pose"].clone();
    assert!(pose.get("origin_m").is_some(), "{solved}");
    assert!(pose.get("origin").is_none(), "{pose}");
    let rel = dir.path().join("parts/a/features/i2.json");
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(&rel).unwrap()).unwrap();
    v["pose"] = pose;
    // no session: the agent writes the file itself, as the bar does.
    std::fs::write(&rel, serde_json::to_string(&v).unwrap()).unwrap();
    s.refresh().unwrap();
    let rebuilt = call(&mut s, "rebuild", json!({"part": "a"})).unwrap();
    assert!(rebuilt["parts"][0]["failed"] == 0, "{rebuilt}");
}

#[test]
fn strict_readers_take_back_what_answers_give() {
    // Each piece of a file an answer carries bare is read back by a
    // reader that refuses any other field, so it keeps no sibling: an
    // annotation's marks and view, as a listing gives them (the app reads
    // both), here with a mark on a face and one in the view.
    let (_dir, mut s) = project();
    call(
        &mut s,
        "annotation.create",
        json!({"pins": [], "comment": "here",
               "camera": {"eye": [100, -100, 100], "target": [0, 0, 0], "up": [0, 0, 1],
                          "projection": {"orthographic": {"height": 50}}},
               "marks": {"part": "p", "list": [
                   {"kind": "line", "in": "view", "xy_m": [[0, 0], [0.01, 0]]},
                   {"kind": "stroke", "in": "face", "on": "p/pl",
                    "points_m": [[0.01, 0.01, 0.012], [0.02, 0.01, 0.012]]}]}}),
    )
    .unwrap();
    let listed = call(&mut s, "annotation.list", json!({})).unwrap();
    let a = &listed["annotations"][0];
    let marks = json!({"part": a["marks"]["part"], "list": a["marks"]["list"]});
    let read = crate::redline::Marks::from_json(&marks, "/marks", true)
        .unwrap_or_else(|e| panic!("{e:?}: {marks}"));
    assert_eq!(read.list.len(), 2);
    let mut view = a["view"].as_object().unwrap().clone();
    view.insert("kind".into(), crate::doc::views::KIND.into());
    view.insert("format".into(), 1.into());
    crate::doc::views::ViewFile::from_json(&Value::Object(view.clone()))
        .unwrap_or_else(|e| panic!("{e:?}: {view:?}"));
    // The rest of the answer still has its siblings.
    assert!(crate::measure::check_units(&listed).is_ok());
}
